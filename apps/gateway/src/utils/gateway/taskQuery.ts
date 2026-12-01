import { createSafeOutboundFetch, readResponseTextLimited } from "@coda/identity/oidc";
import type { OidcAccessTokenClaims } from "@coda/identity/oidc";
import { isValidDurationSeconds } from "@coda/billing";
import { assertHttpsOrLoopbackOrigin } from "@coda/server-kit/net";
import { mapMusicArtifactKey, musicTaskUpstreamResultSchema, type SealedGatewayTask } from "./schemas";
import type { GatewayContext } from "./context";
import type { GatewayUpstream } from "./upstream";
import { createSiteAuth } from "./siteAuth";

export const musicFailReasonByCode: Record<string, string> = {
  audio_match_detected: "来源音频匹配到已有发行或版权录音，上游服务拒绝处理，请更换原创或未发行音频",
  sensitive_words_detected: "内容未通过上游安全审核，请调整歌词或风格描述",
  content_policy: "内容未通过上游安全审核，请调整歌词或风格描述",
  upstream_rejected: "上游音乐服务拒绝了本次请求参数",
  upstream_busy: "上游音乐服务繁忙，请稍后重试",
  rate_limited: "上游音乐服务请求过频，请稍后重试",
  upstream_unavailable: "上游音乐服务暂时不可用，请稍后重试",
  generation_failed: "上游音乐生成失败",
  invalid_source_url: "来源音频地址无效或无法访问",
  invalid_request: "音乐请求参数无效",
  origin_not_ready: "引用的原音乐任务尚未完成",
  feature_unavailable: "当前操作暂不可用",
  unsupported_action: "当前模型不支持此音乐操作",
  model_unavailable: "当前音乐模型暂时不可用",
  unsupported_version: "当前模型版本不受支持",
  insufficient_quota: "上游账号额度不足",
};

export function extractMusicTextResult(rawResult: unknown): { lyrics?: { title?: string; text: string }[]; text?: string } | null {
  const parsed = musicTaskUpstreamResultSchema.safeParse(rawResult ?? {});
  if (!parsed.success) return null;
  const upResult = parsed.data;
  const cleanLyrics = (upResult.lyrics ?? [])
    .filter(item => typeof item.text === "string" && item.text.trim().length > 0)
    .map(item => ({
      ...(typeof item.title === "string" && item.title.trim() ? { title: item.title.trim() } : {}),
      text: item.text!.trim(),
    }));
  const cleanText = typeof upResult.text === "string" && upResult.text.trim() ? upResult.text.trim() : undefined;
  if (cleanLyrics.length === 0 && !cleanText) return null;
  return {
    ...(cleanLyrics.length > 0 ? { lyrics: cleanLyrics } : {}),
    ...(cleanText ? { text: cleanText } : {}),
  };
}

function resolveMusicFailure(
  parsed: Record<string, unknown>,
  dataObj: Record<string, unknown>,
  canonicalStatus: "failed" | "cancelled",
): { code?: string; message: string } {
  const errorObj = [parsed.error, dataObj.error].find(
    (item): item is Record<string, unknown> => Boolean(item && typeof item === "object" && !Array.isArray(item)),
  );
  let code = typeof errorObj?.code === "string" ? errorObj.code.trim().toLowerCase() : "";
  if (!code) {
    const rawReason = typeof parsed.fail_reason === "string"
      ? parsed.fail_reason
      : typeof dataObj.fail_reason === "string"
        ? dataObj.fail_reason
        : "";
    const match = /^([a-z_]+)\s*:/i.exec(rawReason.trim());
    if (match?.[1]) code = match[1].toLowerCase();
  }
  if (code && Object.hasOwn(musicFailReasonByCode, code)) {
    return { code, message: musicFailReasonByCode[code]! };
  }
  return { message: canonicalStatus === "cancelled" ? "音乐任务已取消" : "音乐任务未完成" };
}

// 任务查询：解封任务凭据、读取上游任务状态与产物并校验下载来源。
export function createTaskQuery(ctx: GatewayContext, { validateDownloadUrl, validateMediaUrlsInPayload }: GatewayUpstream) {
  const { database, sites, identity, billing } = ctx;
  const { siteRequestHeaders, assertSiteResponse } = createSiteAuth(sites);

  async function resolveTaskCredential(
    usage: Awaited<ReturnType<typeof billing.getUsageById>> & {},
    meta: SealedGatewayTask,
    claims?: OidcAccessTokenClaims,
  ): Promise<string | undefined> {
    if (usage.tenant !== meta.tenant || (claims && (claims.sub !== usage.userId || claims.tenant !== usage.tenant))) {
      throw Object.assign(new Error("任务不存在"), { status: 404, code: "task_not_found" });
    }
    const canMutateSettlement = usage.state !== "succeeded" && usage.state !== "failed" && usage.state !== "cancelled";
    if (meta.tenant === "coda") {
      if (!meta.channelId) {
        if (canMutateSettlement) {
          await billing.settleRequest({
            userId: usage.userId,
            requestId: usage.requestId,
            reconcileVersion: usage.reconcileVersion,
            state: "unknown",
            reconcileReason: "missing_channel",
            nextCheckAt: null,
          });
        }
        return undefined;
      }
      if (meta.channelApiKey) return meta.channelApiKey;
      // 仅用于兼容未写入 channelApiKey 的更早期历史任务：继续读取原绑定渠道的旧密封 Key，绝不按当前分组换绑路由到新上游。
      const rows = await database.sql`
        SELECT "sealedApiKey" FROM "channels" WHERE "id" = ${meta.channelId}::uuid
      ` as { sealedApiKey: string | null }[];
      if (!rows[0] || !rows[0].sealedApiKey) {
        if (canMutateSettlement) {
          await billing.settleRequest({
            userId: usage.userId,
            requestId: usage.requestId,
            reconcileVersion: usage.reconcileVersion,
            state: "unknown",
            reconcileReason: "channel_not_found",
            nextCheckAt: null,
          });
        }
        return undefined;
      }
      try {
        return database.unseal<string>(rows[0].sealedApiKey, `channel:${meta.channelId}`);
      } catch {
        if (canMutateSettlement) {
          await billing.settleRequest({
            userId: usage.userId,
            requestId: usage.requestId,
            reconcileVersion: usage.reconcileVersion,
            state: "unknown",
            reconcileReason: "channel_not_found",
            nextCheckAt: null,
          });
        }
        return undefined;
      }
    }

    const site = sites.sites.find(s => s.id === meta.tenant);
    if (claims) {
      if (!site || site.origin !== meta.upstreamOrigin || !meta.upstreamSubject) {
        throw Object.assign(new Error("任务不存在"), { status: 404, code: "task_not_found" });
      }
      const session = await identity.authenticateAccessSession(claims);
      if (session.userId !== usage.userId || session.profile.issuer !== meta.upstreamOrigin || session.profile.subject !== meta.upstreamSubject || session.tenant !== meta.tenant) {
        throw Object.assign(new Error("任务不存在"), { status: 404, code: "task_not_found" });
      }
      const queryKey = meta.queryCredentials?.accessToken?.startsWith("sk-")
        ? meta.queryCredentials.accessToken
        : identity.resolveSiteApiKey
          ? await identity.resolveSiteApiKey(session, { modelId: meta.modelId })
          : (session.credentials.apiKey ?? session.credentials.accessToken);
      if (canMutateSettlement && usage.sealedTask) {
        const sealedTask = database.seal({
          ...meta,
          queryCredentials: {
            accessToken: queryKey,
            ...(session.credentials.expiresAt ? { expiresAt: session.credentials.expiresAt } : {}),
          },
        }, `usageTask:${usage.id}:${usage.userId}`);
        const renewedVersion = await billing.renewTaskCredential({
          userId: usage.userId,
          usageId: usage.id,
          tenant: usage.tenant,
          sealedTask,
          previousSealedTask: usage.sealedTask,
          reconcileVersion: usage.reconcileVersion!,
        });
        if (!renewedVersion) {
          throw Object.assign(new Error("任务状态已变化，请重新查询"), { status: 409, code: "task_changed" });
        }
        usage.reconcileVersion = renewedVersion;
      }
      return queryKey;
    }
    if (
      !site ||
      site.origin !== meta.upstreamOrigin ||
      !meta.queryCredentials?.accessToken ||
      (typeof meta.queryCredentials.expiresAt === "number" && meta.queryCredentials.expiresAt <= Date.now())
    ) {
      if (canMutateSettlement) {
        await billing.settleRequest({
          userId: usage.userId,
          requestId: usage.requestId,
          reconcileVersion: usage.reconcileVersion,
          state: "unknown",
          reconcileReason: "query_auth_required",
          nextCheckAt: null,
        });
      }
      return undefined;
    }
    return meta.queryCredentials.accessToken;
  }

  const allowedTaskSubmitPaths = new Set(["/v1/video/generations", "/v1/videos", "/v1/audio/generations", "/v1/tts/create", "/music/v1/tasks"]);

  async function fetchUpstreamArtifactsList(
    usage: Awaited<ReturnType<typeof billing.getUsageById>> & {},
    meta: SealedGatewayTask,
    originUrl: URL,
    basePath: string,
    apiKey: string,
    timeoutMs: number,
    signal?: AbortSignal,
  ): Promise<{ type: string; content_url: string; mime_type?: string; key?: string }[]> {
    const upstreamPath = meta.mediaType === "video" && (basePath === "/v1/videos" || basePath === "/v1/video/generations")
      ? `/v1/tasks/${encodeURIComponent(meta.upstreamTaskId!)}/artifacts`
      : `${basePath}/${encodeURIComponent(meta.upstreamTaskId!)}/artifacts`;
    const safeFetch = createSafeOutboundFetch([originUrl.origin], 2 * 1024 * 1024, { timeoutMs });
    const effectiveSignal = signal ? AbortSignal.any([signal, AbortSignal.timeout(timeoutMs)]) : AbortSignal.timeout(timeoutMs);
    const authHeaders = siteRequestHeaders(originUrl.origin, apiKey, "GET", upstreamPath);
    let response: Response;
    try {
      response = await safeFetch(`${originUrl.origin}${upstreamPath}`, {
        method: "GET",
        headers: {
          ...authHeaders,
          Accept: "application/json",
        },
        signal: effectiveSignal,
      });
    } catch (error) {
      if ((error as { status?: number })?.status === 502) throw error;
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, transient: true });
    }
    await assertSiteResponse(originUrl.origin, apiKey, response);
    if (!response.ok) {
      await response.body?.cancel().catch(() => {});
      throw Object.assign(new Error("上游任务产物查询失败"), {
        status: response.status >= 500 ? 503 : response.status,
        upstreamStatus: response.status,
        transient: response.status >= 500 || response.status === 429,
      });
    }
    const text = await readResponseTextLimited(response);
    let parsed: Record<string, unknown>;
    try {
      const rawParsed = text ? JSON.parse(text) : {};
      if (!rawParsed || typeof rawParsed !== "object" || Array.isArray(rawParsed)) {
        throw new Error("invalid_object");
      }
      parsed = rawParsed as Record<string, unknown>;
    } catch {
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502, reconcileReason: "invalid_artifacts" });
    }
    const dataObj = parsed.data && typeof parsed.data === "object" && !Array.isArray(parsed.data)
      ? (parsed.data as Record<string, unknown>)
      : parsed;
    for (const candidateId of [parsed.task_id, parsed.taskId, dataObj.task_id, dataObj.taskId]) {
      if (candidateId !== undefined && candidateId !== null && candidateId !== meta.upstreamTaskId) {
        throw Object.assign(new Error("上游返回的任务标识与当前绑定任务不匹配"), { status: 502, reconcileReason: "task_id_mismatch" });
      }
    }
    const rawArtifacts = Array.isArray(parsed.artifacts)
      ? parsed.artifacts
      : Array.isArray(dataObj.artifacts)
        ? dataObj.artifacts
        : undefined;
    if (!rawArtifacts || rawArtifacts.length === 0) {
      throw Object.assign(new Error("上游未返回有效的任务产物列表"), { status: 502, reconcileReason: "invalid_artifacts" });
    }
    return sanitizeTaskArtifacts(usage, meta, rawArtifacts);
  }

  function sanitizeTaskArtifacts(
    usage: Awaited<ReturnType<typeof billing.getUsageById>> & {},
    meta: SealedGatewayTask,
    rawArtifacts: unknown[],
  ): { type: string; content_url: string; mime_type?: string; key?: string }[] {
    const sanitized: { type: string; content_url: string; mime_type?: string; key?: string }[] = [];
    const seenKeys = new Set<string>();
    for (const item of rawArtifacts) {
      if (!item || typeof item !== "object" || Array.isArray(item)) {
        throw Object.assign(new Error("上游任务产物项格式无效"), { status: 502, reconcileReason: "invalid_artifacts" });
      }
      const rec = item as Record<string, unknown>;
      const type = typeof rec.type === "string" ? rec.type.trim() : "";
      const contentUrl = typeof rec.content_url === "string" ? rec.content_url.trim() : "";
      if (!type || !contentUrl || (meta.mediaType === "music" && !["audio", "image", "video"].includes(type))) {
        throw Object.assign(new Error("上游任务产物缺少有效类型或下载地址"), { status: 502, reconcileReason: "invalid_artifacts" });
      }
      validateDownloadUrl(contentUrl, meta.downloadOrigins);
      const rawKey = typeof rec.key === "string" && rec.key.trim() ? rec.key.trim() : undefined;
      if (meta.mediaType === "music" && !rawKey) {
        throw Object.assign(new Error("上游音乐产物缺少有效标识"), { status: 502, reconcileReason: "invalid_artifacts" });
      }
      const mappedKey = rawKey
        ? (meta.mediaType === "music" ? mapMusicArtifactKey(usage.id, rawKey) : rawKey)
        : undefined;
      if (mappedKey) {
        if (seenKeys.has(mappedKey)) {
          throw Object.assign(new Error("上游任务产物标识重复"), { status: 502, reconcileReason: "invalid_artifacts" });
        }
        seenKeys.add(mappedKey);
      }
      sanitized.push({
        type,
        content_url: contentUrl,
        ...(typeof rec.mime_type === "string" && rec.mime_type.trim() ? { mime_type: rec.mime_type.trim() } : {}),
        ...(mappedKey ? { key: mappedKey } : {}),
      });
    }
    return sanitized;
  }

  async function readBoundTask(
    usage: Awaited<ReturnType<typeof billing.getUsageById>> & {},
    meta: SealedGatewayTask,
    apiKey: string,
    suffix: "" | "/artifacts" | "/cancel",
    timeoutMs = 30000,
    signal?: AbortSignal,
  ) {
    if (!meta.upstreamTaskId) {
      throw Object.assign(new Error("任务缺少上游标识"), { status: 502, reconcileReason: "missing_task_id" });
    }
    const originUrl = assertHttpsOrLoopbackOrigin(meta.upstreamOrigin, "任务上游 Origin");
    const defaultBasePath = meta.mediaType === "video"
      ? "/v1/video/generations"
      : meta.mediaType === "music"
        ? "/music/v1/tasks"
        : "/v1/audio/generations";
    const rawBasePath = meta.upstreamSubmitPath ?? defaultBasePath;
    const basePath = allowedTaskSubmitPaths.has(rawBasePath) ? rawBasePath : defaultBasePath;
    const isSeedAudioTask = basePath === "/v1/tts/create";
    if (isSeedAudioTask && suffix !== "") {
      throw Object.assign(new Error("当前任务不支持此操作"), { status: 400 });
    }
    if (suffix === "/artifacts" && meta.mediaType === "video" && usage.state !== "succeeded") {
      const settled = await readBoundTask(usage, meta, apiKey, "", timeoutMs, signal) as Record<string, unknown>;
      if (settled.status !== "succeeded") throw Object.assign(new Error("视频任务尚未生成可用产物"), { status: 409 });
      const artifacts = Array.isArray(settled.artifacts) ? settled.artifacts : [];
      if (!artifacts.some(item => item.type === "video") && typeof settled.video_url === "string") {
        artifacts.push({ type: "video", content_url: settled.video_url });
      }
      if (!artifacts.some(item => item.type === "video")) throw Object.assign(new Error("视频任务尚未生成可用产物"), { status: 409 });
      return { id: usage.id, task_id: usage.id, artifacts };
    }
    if (suffix === "/artifacts" && meta.mediaType === "music") {
      if (usage.state !== "succeeded") {
        const settled = await readBoundTask(usage, meta, apiKey, "", timeoutMs, signal) as Record<string, unknown>;
        if (settled.status !== "succeeded" || !Array.isArray(settled.artifacts) || settled.artifacts.length === 0) {
          throw Object.assign(new Error("音乐任务尚未生成可用产物"), { status: 409 });
        }
        return {
          id: usage.id,
          task_id: usage.id,
          artifacts: settled.artifacts,
        };
      }
      const artifacts = await fetchUpstreamArtifactsList(usage, meta, originUrl, basePath, apiKey, timeoutMs, signal);
      return {
        id: usage.id,
        task_id: usage.id,
        artifacts,
      };
    }
    const upstreamPath = isSeedAudioTask
      ? "/v1/tts/getAudioStatus"
      : meta.mediaType === "video" && (basePath === "/v1/videos" || basePath === "/v1/video/generations") && suffix === "/artifacts"
        ? `/v1/tasks/${encodeURIComponent(meta.upstreamTaskId)}/artifacts`
        : `${basePath}/${encodeURIComponent(meta.upstreamTaskId)}${suffix}`;
    const safeFetch = createSafeOutboundFetch([originUrl.origin], 2 * 1024 * 1024, { timeoutMs });
    const method = isSeedAudioTask || suffix === "/cancel" ? "POST" : "GET";
    // 请求体定为字节后再签名，发送同一个 Buffer。
    const requestBody = isSeedAudioTask ? Buffer.from(JSON.stringify({ taskICode: meta.upstreamTaskId })) : undefined;
    const effectiveSignal = signal ? AbortSignal.any([signal, AbortSignal.timeout(timeoutMs)]) : AbortSignal.timeout(timeoutMs);
    const authHeaders = siteRequestHeaders(originUrl.origin, apiKey, method, upstreamPath, requestBody);

    let response: Response;
    try {
      response = await safeFetch(`${originUrl.origin}${upstreamPath}`, {
        method,
        headers: {
          ...authHeaders,
          Accept: "application/json",
          ...(requestBody !== undefined ? { "Content-Type": "application/json" } : {}),
        },
        ...(requestBody !== undefined ? { body: requestBody } : {}),
        signal: effectiveSignal,
      });
    } catch (error) {
      if ((error as { status?: number })?.status === 502) throw error;
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, transient: true });
    }

    await assertSiteResponse(originUrl.origin, apiKey, response);
    if (!response.ok) {
      await response.body?.cancel().catch(() => {});
      throw Object.assign(new Error("上游任务查询失败"), {
        status: response.status >= 500 ? 503 : response.status,
        upstreamStatus: response.status,
        transient: response.status >= 500 || response.status === 429,
      });
    }

    const text = await readResponseTextLimited(response);
    let parsed: Record<string, unknown>;
    try {
      const rawParsed = text ? JSON.parse(text) : {};
      if (!rawParsed || typeof rawParsed !== "object" || Array.isArray(rawParsed)) {
        throw new Error("invalid_object");
      }
      parsed = rawParsed as Record<string, unknown>;
    } catch {
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502, reconcileReason: "invalid_query_response" });
    }

    const dataObj = parsed.data && typeof parsed.data === "object" && !Array.isArray(parsed.data)
      ? (parsed.data as Record<string, unknown>)
      : parsed;

    for (const candidateId of [
      ...(suffix === "/artifacts" ? [] : [parsed.id, dataObj.id]),
      parsed.task_id,
      parsed.taskId,
      parsed.taskICode,
      dataObj.task_id,
      dataObj.taskId,
      dataObj.taskICode,
    ]) {
      if (candidateId !== undefined && candidateId !== null) {
        if (typeof candidateId !== "string" || candidateId.trim() !== meta.upstreamTaskId) {
          throw Object.assign(new Error("上游返回的任务标识与当前绑定任务不匹配"), { status: 502, reconcileReason: "task_id_mismatch" });
        }
      }
    }

    const rawArtifacts = Array.isArray(parsed.artifacts)
      ? parsed.artifacts
      : Array.isArray(dataObj.artifacts)
        ? dataObj.artifacts
        : undefined;
    let sanitizedArtifacts: { type: string; content_url: string; mime_type?: string; key?: string }[] | undefined;
    if (rawArtifacts !== undefined) {
      sanitizedArtifacts = sanitizeTaskArtifacts(usage, meta, rawArtifacts);
    }

    if (suffix === "/artifacts") {
      if (!sanitizedArtifacts || sanitizedArtifacts.length === 0) {
        throw Object.assign(new Error("上游未返回有效的任务产物列表"), { status: 502 });
      }
      return {
        id: usage.id,
        task_id: usage.id,
        artifacts: sanitizedArtifacts,
      };
    }

    const rawStatus = typeof parsed.status === "string"
      ? parsed.status.trim().toLowerCase()
      : typeof dataObj.status === "string"
        ? dataObj.status.trim().toLowerCase()
        : "";

    let canonicalStatus: "queued" | "running" | "succeeded" | "failed" | "cancelled";
    if (["succeeded", "completed", "success", "done"].includes(rawStatus)) {
      canonicalStatus = "succeeded";
    } else if (rawStatus === "cancelled" || rawStatus === "canceled") {
      canonicalStatus = "cancelled";
    } else if (["failed", "fail", "failure", "error", "rejected", "expired", "blocked"].includes(rawStatus)) {
      canonicalStatus = "failed";
    } else if (["queued", "pending", "waiting", "submitted", "not_start", "queueing", "queuing", "preparing"].includes(rawStatus)) {
      canonicalStatus = "queued";
    } else if (["running", "processing", "in_progress", "generating", "text_success", "first_success"].includes(rawStatus)) {
      canonicalStatus = "running";
    } else if (suffix === "/cancel") {
      canonicalStatus = usage.state === "cancelled" ? "cancelled" : "running";
    } else {
      throw Object.assign(new Error("上游任务返回了未知状态"), { status: 502, reconcileReason: "unknown_upstream_status" });
    }

    const alreadyTerminal = usage.state === "succeeded" || usage.state === "failed" || usage.state === "cancelled";

    if (meta.mediaType === "music") {
      const rawAction = typeof parsed.action === "string" && parsed.action.trim()
        ? parsed.action.trim()
        : typeof dataObj.action === "string" && dataObj.action.trim()
          ? dataObj.action.trim()
          : meta.musicAction;
      if (canonicalStatus === "queued" || canonicalStatus === "running") {
        if (!alreadyTerminal) {
          await billing.setReconciliation({
            userId: usage.userId,
            usageId: usage.id,
            reconcileVersion: usage.reconcileVersion,
            reason: null,
            nextCheckAt: new Date(Date.now() + 30_000),
          });
        }
        return {
          id: usage.id,
          task_id: usage.id,
          status: canonicalStatus,
          ...(rawAction ? { action: rawAction } : {}),
        };
      }
      if (canonicalStatus === "failed" || canonicalStatus === "cancelled") {
        const failure = resolveMusicFailure(parsed, dataObj, canonicalStatus);
        const failReceipt = {
          id: usage.id,
          task_id: usage.id,
          status: canonicalStatus,
          ...(rawAction ? { action: rawAction } : {}),
          fail_reason: failure.message,
          ...(failure.code ? { error: { code: failure.code, message: failure.message } } : {}),
        };
        if (!alreadyTerminal) {
          await billing.settleRequest({
            userId: usage.userId,
            requestId: usage.requestId,
            reconcileVersion: usage.reconcileVersion,
            state: canonicalStatus,
            receipt: failReceipt,
          });
        }
        return failReceipt;
      }

      const rawResultCandidate = parsed.result !== undefined ? parsed.result : dataObj.result;
      const parsedMusicResult = musicTaskUpstreamResultSchema.safeParse(rawResultCandidate ?? {});
      if (!parsedMusicResult.success) {
        if (!alreadyTerminal) {
          await billing.settleRequest({
            userId: usage.userId,
            requestId: usage.requestId,
            reconcileVersion: usage.reconcileVersion,
            state: "unknown",
            reconcileReason: "invalid_music_result",
            nextCheckAt: null,
          });
        }
        throw Object.assign(new Error("上游音乐任务结果格式无效"), { status: 502, reconcileReason: "invalid_music_result" });
      }
      const upResult = parsedMusicResult.data;
      const isTextAction = rawAction === "lyrics" || rawAction === "boost_style";
      if (isTextAction) {
        const cleanLyrics = (upResult.lyrics ?? [])
          .filter(item => typeof item.text === "string" && item.text.trim().length > 0)
          .map(item => ({
            ...(typeof item.title === "string" && item.title.trim() ? { title: item.title.trim() } : {}),
            text: item.text!.trim(),
          }));
        const cleanText = typeof upResult.text === "string" && upResult.text.trim() ? upResult.text.trim() : undefined;
        if (cleanLyrics.length === 0 && !cleanText) {
          if (!alreadyTerminal) {
            await billing.settleRequest({
              userId: usage.userId,
              requestId: usage.requestId,
              reconcileVersion: usage.reconcileVersion,
              state: "unknown",
              reconcileReason: "missing_music_text_result",
              nextCheckAt: null,
            });
          }
          throw Object.assign(new Error("上游音乐文本任务缺少有效结果"), { status: 502, reconcileReason: "missing_music_text_result" });
        }
        const musicReceipt = {
          id: usage.id,
          task_id: usage.id,
          status: "succeeded" as const,
          action: rawAction,
          result: {
            ...(cleanLyrics.length > 0 ? { lyrics: cleanLyrics } : {}),
            ...(cleanText ? { text: cleanText } : {}),
          },
        };
        if (!alreadyTerminal) {
          const settled = await billing.settleRequest({
            userId: usage.userId,
            requestId: usage.requestId,
            reconcileVersion: usage.reconcileVersion,
            state: "succeeded",
            count: 1,
            receipt: musicReceipt,
          });
          if (settled?.state !== "succeeded") throw Object.assign(new Error("任务结算尚未完成"), { status: 409, code: "task_changed" });
        }
        return musicReceipt;
      }

      let musicArtifacts: { type: string; content_url: string; mime_type?: string; key?: string }[];
      try {
        musicArtifacts = sanitizedArtifacts && sanitizedArtifacts.length > 0
          ? sanitizedArtifacts
          : await fetchUpstreamArtifactsList(usage, meta, originUrl, basePath, apiKey, timeoutMs, signal);
      } catch (error) {
        const err = error as { transient?: boolean; status?: number; reconcileReason?: string };
        if (!alreadyTerminal && !err.transient && err.status !== 503) {
          await billing.settleRequest({
            userId: usage.userId,
            requestId: usage.requestId,
            reconcileVersion: usage.reconcileVersion,
            state: "unknown",
            reconcileReason: err.reconcileReason ?? "invalid_artifacts",
            nextCheckAt: null,
          });
        }
        throw error;
      }

      const mappedClips = upResult.clips?.map(clip => ({
        index: clip.index,
        ...(clip.audio_artifact && clip.audio_artifact.trim() ? { audio_artifact: mapMusicArtifactKey(usage.id, clip.audio_artifact.trim()) } : {}),
        ...(clip.image_artifact && clip.image_artifact.trim() ? { image_artifact: mapMusicArtifactKey(usage.id, clip.image_artifact.trim()) } : {}),
        ...(typeof clip.title === "string" ? { title: clip.title } : {}),
        ...(typeof clip.lyrics === "string" ? { lyrics: clip.lyrics } : {}),
        ...(typeof clip.tags === "string" ? { tags: clip.tags } : {}),
        ...(typeof clip.duration === "number" && Number.isFinite(clip.duration) && clip.duration >= 0 ? { duration: clip.duration } : {}),
      }));
      const mappedFiles = upResult.files?.map(file => ({
        artifact: mapMusicArtifactKey(usage.id, file.artifact.trim()),
        ...(typeof file.type === "string" ? { type: file.type } : {}),
        ...(typeof file.label === "string" ? { label: file.label } : {}),
      }));

      const artifactByKey = new Map(musicArtifacts.filter(a => a.key).map(a => [a.key!, a]));
      const hasAudioArtifact = musicArtifacts.some(a => a.type === "audio" && Boolean(a.content_url));
      const invalidClipRef = (mappedClips ?? []).some(clip =>
        !clip.audio_artifact ||
        artifactByKey.get(clip.audio_artifact)?.type !== "audio" ||
        (clip.image_artifact !== undefined && artifactByKey.get(clip.image_artifact)?.type !== "image"),
      );
      const invalidFileRef = (mappedFiles ?? []).some(file => {
        const found = artifactByKey.get(file.artifact);
        return !found || (file.type && found.type !== file.type);
      });
      if (!hasAudioArtifact || invalidClipRef || invalidFileRef) {
        if (!alreadyTerminal) {
          await billing.settleRequest({
            userId: usage.userId,
            requestId: usage.requestId,
            reconcileVersion: usage.reconcileVersion,
            state: "unknown",
            reconcileReason: "invalid_artifacts",
            nextCheckAt: null,
          });
        }
        throw Object.assign(new Error("上游音乐产物与曲目引用不匹配"), { status: 502, reconcileReason: "invalid_artifacts" });
      }

      const sanitizedResult: Record<string, unknown> = {
        ...(mappedClips !== undefined ? { clips: mappedClips } : {}),
        ...(mappedFiles !== undefined ? { files: mappedFiles } : {}),
        ...(upResult.metadata && typeof upResult.metadata.title === "string"
          ? { metadata: { title: upResult.metadata.title } }
          : {}),
      };
      const musicReceipt = {
        id: usage.id,
        task_id: usage.id,
        status: "succeeded" as const,
        ...(rawAction ? { action: rawAction } : {}),
        result: sanitizedResult,
        artifacts: musicArtifacts,
      };
      if (!alreadyTerminal) {
        const settled = await billing.settleRequest({
          userId: usage.userId,
          requestId: usage.requestId,
          reconcileVersion: usage.reconcileVersion,
          state: "succeeded",
          count: 1,
          receipt: musicReceipt,
        });
        if (settled?.state !== "succeeded") throw Object.assign(new Error("任务结算尚未完成"), { status: 409, code: "task_changed" });
      }
      return musicReceipt;
    }

    const rawDuration = parsed.duration !== undefined ? parsed.duration : dataObj.duration;
    if (rawDuration !== undefined && rawDuration !== null && !isValidDurationSeconds(rawDuration)) {
      if (!alreadyTerminal && canonicalStatus === "succeeded") {
        await billing.settleRequest({
          userId: usage.userId,
          requestId: usage.requestId,
          reconcileVersion: usage.reconcileVersion,
          state: "unknown",
          reconcileReason: "invalid_duration",
          nextCheckAt: null,
        });
      }
      throw Object.assign(new Error("上游返回的媒体时长无效"), { status: 502, reconcileReason: "invalid_duration" });
    }
    const normalizedDuration = isValidDurationSeconds(rawDuration) ? Math.ceil(rawDuration) : undefined;

    let validatedVideoUrl: string | undefined;
    let validatedAudioUrl: string | undefined;
    try {
      validateMediaUrlsInPayload(parsed, meta.downloadOrigins);
      if (meta.mediaType === "video") {
        const contentObj = parsed.content && typeof parsed.content === "object" ? (parsed.content as Record<string, unknown>) : undefined;
        const dataContentObj = dataObj.content && typeof dataObj.content === "object" ? (dataObj.content as Record<string, unknown>) : undefined;
        const outputObj = parsed.output && typeof parsed.output === "object" ? (parsed.output as Record<string, unknown>) : undefined;
        const dataOutputObj = dataObj.output && typeof dataObj.output === "object" ? (dataObj.output as Record<string, unknown>) : undefined;
        const fileObj = parsed.file && typeof parsed.file === "object" ? (parsed.file as Record<string, unknown>) : undefined;
        const dataFileObj = dataObj.file && typeof dataObj.file === "object" ? (dataObj.file as Record<string, unknown>) : undefined;
        const rawVideoUrl = parsed.video_url ?? dataObj.video_url ?? contentObj?.video_url ?? dataContentObj?.video_url ?? outputObj?.video_url ?? dataOutputObj?.video_url ?? parsed.download_url ?? dataObj.download_url ?? fileObj?.download_url ?? dataFileObj?.download_url;
        if (rawVideoUrl !== undefined && rawVideoUrl !== null) {
          if (typeof rawVideoUrl !== "string" || !rawVideoUrl.trim()) {
            throw Object.assign(new Error("上游返回的视频地址格式无效"), { status: 502, reconcileReason: "invalid_media_url" });
          }
          validateDownloadUrl(rawVideoUrl.trim(), meta.downloadOrigins);
          validatedVideoUrl = rawVideoUrl.trim();
        }
      } else {
        const rawAudioUrl = parsed.audio_url ?? dataObj.audio_url ?? parsed.url ?? dataObj.url ?? (typeof dataObj.data === "string" ? dataObj.data : undefined);
        if (rawAudioUrl !== undefined && rawAudioUrl !== null) {
          if (typeof rawAudioUrl !== "string" || !rawAudioUrl.trim()) {
            throw Object.assign(new Error("上游返回的音频地址格式无效"), { status: 502, reconcileReason: "invalid_media_url" });
          }
          const trimmedAudio = rawAudioUrl.trim();
          if (/^data:audio\/[a-z0-9.+-]+;base64,[a-z0-9+/]+={0,2}$/i.test(trimmedAudio)) {
            validatedAudioUrl = trimmedAudio;
          } else {
            validateDownloadUrl(trimmedAudio, meta.downloadOrigins);
            validatedAudioUrl = trimmedAudio;
          }
        }
      }
    } catch (error) {
      if (!alreadyTerminal && canonicalStatus === "succeeded") {
        await billing.settleRequest({
          userId: usage.userId,
          requestId: usage.requestId,
          reconcileVersion: usage.reconcileVersion,
          state: "unknown",
          reconcileReason: "invalid_media_url",
          nextCheckAt: null,
        });
      }
      throw error;
    }

    if (meta.mediaType === "video" && canonicalStatus === "succeeded" && !validatedVideoUrl && !sanitizedArtifacts?.some(item => item.type === "video")) {
      try {
        sanitizedArtifacts = await fetchUpstreamArtifactsList(usage, meta, originUrl, basePath, apiKey, timeoutMs, signal);
        if (!sanitizedArtifacts.some(item => item.type === "video")) {
          throw Object.assign(new Error("上游任务缺少视频产物"), { status: 502, reconcileReason: "invalid_artifacts" });
        }
      } catch (error) {
        const err = error as { transient?: boolean; status?: number; reconcileReason?: string };
        if (!alreadyTerminal && !err.transient && err.status !== 503) {
          await billing.settleRequest({
            userId: usage.userId,
            requestId: usage.requestId,
            reconcileVersion: usage.reconcileVersion,
            state: "unknown",
            reconcileReason: err.reconcileReason ?? "invalid_artifacts",
            nextCheckAt: null,
          });
        }
        throw error;
      }
    }

    if (meta.mediaType === "audio") validatedAudioUrl ??= sanitizedArtifacts?.find(item => item.type === "audio")?.content_url;
    if (meta.mediaType === "audio" && canonicalStatus === "succeeded" && !validatedAudioUrl) {
      if (!alreadyTerminal) {
        await billing.settleRequest({
          userId: usage.userId,
          requestId: usage.requestId,
          reconcileVersion: usage.reconcileVersion,
          state: "unknown",
          reconcileReason: "missing_audio_result",
          nextCheckAt: new Date(Date.now() + 60_000),
        });
      }
      throw Object.assign(new Error("上游语音任务尚未返回有效音频产物"), { status: 503, transient: true });
    }

    const remoteAudioReceiptUrl = validatedAudioUrl && (validatedAudioUrl.startsWith("https://") || validatedAudioUrl.startsWith("http://"))
      ? validatedAudioUrl
      : undefined;
    const hasDurableRemoteArtifact = Boolean(
      validatedVideoUrl ||
      remoteAudioReceiptUrl ||
      (sanitizedArtifacts && sanitizedArtifacts.length > 0),
    );
    const isInlineOnly = canonicalStatus === "succeeded" && !hasDurableRemoteArtifact && Boolean(validatedAudioUrl);
    const receiptPayload = {
      id: usage.id,
      task_id: usage.id,
      status: canonicalStatus,
      ...(normalizedDuration !== undefined ? { duration: normalizedDuration } : {}),
      ...(validatedVideoUrl !== undefined ? { video_url: validatedVideoUrl } : {}),
      ...(remoteAudioReceiptUrl !== undefined ? { audio_url: remoteAudioReceiptUrl, url: remoteAudioReceiptUrl } : {}),
      ...(sanitizedArtifacts !== undefined ? { artifacts: sanitizedArtifacts } : {}),
      ...(isInlineOnly ? { artifactDelivery: "upstream" as const } : {}),
    };

    if (!alreadyTerminal) {
      if (canonicalStatus === "succeeded") {
        const settled = await billing.settleRequest({
          userId: usage.userId,
          requestId: usage.requestId,
          reconcileVersion: usage.reconcileVersion,
          state: "succeeded",
          ...(normalizedDuration !== undefined ? { durationSeconds: normalizedDuration } : {}),
          count: 1,
          receipt: receiptPayload,
        });
        if (settled?.state !== "succeeded") throw Object.assign(new Error("任务结算尚未完成"), { status: 409, code: "task_changed" });
      } else if (canonicalStatus === "cancelled") {
        await billing.settleRequest({
          userId: usage.userId,
          requestId: usage.requestId,
          reconcileVersion: usage.reconcileVersion,
          state: "cancelled",
          receipt: { id: usage.id, task_id: usage.id, status: "cancelled" },
        });
      } else if (canonicalStatus === "failed") {
        await billing.settleRequest({
          userId: usage.userId,
          requestId: usage.requestId,
          reconcileVersion: usage.reconcileVersion,
          state: "failed",
          receipt: { id: usage.id, task_id: usage.id, status: "failed" },
        });
      } else {
        await billing.setReconciliation({
          userId: usage.userId,
          usageId: usage.id,
          reconcileVersion: usage.reconcileVersion,
          reason: null,
          nextCheckAt: new Date(Date.now() + 30_000),
        });
      }
    }

    const receiptWithSeedTask = {
      ...receiptPayload,
      ...(isSeedAudioTask ? { taskICode: usage.id } : {}),
    };
    return {
      id: usage.id,
      task_id: usage.id,
      ...(isSeedAudioTask ? { taskICode: usage.id } : {}),
      status: canonicalStatus,
      ...(normalizedDuration !== undefined ? { duration: normalizedDuration } : {}),
      ...(validatedVideoUrl !== undefined ? { video_url: validatedVideoUrl } : {}),
      ...(validatedAudioUrl !== undefined ? { audio_url: validatedAudioUrl, url: validatedAudioUrl } : {}),
      ...(sanitizedArtifacts !== undefined ? { artifacts: sanitizedArtifacts } : {}),
      ...(isInlineOnly ? { artifactDelivery: "upstream" as const } : {}),
      ...(receiptWithSeedTask.taskICode ? { taskICode: receiptWithSeedTask.taskICode } : {}),
    };
  }

  return {
    resolveTaskCredential,
    readBoundTask,
  };
}

export type GatewayTaskQuery = ReturnType<typeof createTaskQuery>;
