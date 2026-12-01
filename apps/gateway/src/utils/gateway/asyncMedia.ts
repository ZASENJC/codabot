import type { Request, Response as ExpressResponse } from "express";
import { readResponseTextLimited } from "@coda/identity/oidc";
import { assertCompatVideoRequest, findVideoChannelAdapter, modelCatalogEntrySchema, resolveUpstreamCompatModel } from "@coda/providers/compat";
import { formatSafeErrorSummary } from "@coda/server-kit/response";
import { parseCodaModelRef } from "@coda/billing";
import { asyncMediaBodySchema, requestedMediaOf, type SealedGatewayTask } from "./schemas";
import { computeRequestHash, normalizeRequestId, parseBodyOrThrow, readUpstreamRejection, upstreamResponseError } from "./helpers";
import type { GatewayContext } from "./context";
import type { GatewayAuth } from "./auth";
import type { GatewayUpstream } from "./upstream";
import type { GatewayTaskQuery } from "./taskQuery";

// 异步媒体任务（视频、音频生成）：提交、预扣与状态查询。
export function createAsyncMedia(ctx: GatewayContext, { authenticateRequest, resolveSiteTarget, dispatchUpstream, precheckEndpoint, resolveTaskCredential, readBoundTask }: GatewayAuth & GatewayUpstream & GatewayTaskQuery) {
  const { database, billing } = ctx;

  async function submitAsyncMediaTask(
    req: Request,
    res: ExpressResponse,
    mediaType: "video" | "audio",
    upstreamSubmitPath: string,
  ) {
    const claims = await authenticateRequest(req);
    const body = parseBodyOrThrow(asyncMediaBodySchema, req.body, "缺少或无效的媒体任务请求参数");
    const modelId = (body.model ?? body.modelId ?? "").trim();
    const rawDuration = body.duration ?? body.seconds;
    const durationSeconds = rawDuration !== undefined ? Math.ceil(rawDuration) : undefined;
    const requestId = normalizeRequestId(req, body.request_id ?? body.requestId);
    res.locals.gatewayRequestId = requestId;
    let resolvedSiteTarget: Awaited<ReturnType<typeof resolveSiteTarget>> | undefined;
    if (mediaType === "video") {
      // 站点分组条目（ID 含 @）先取实时权益，按真实模型查视频渠道适配器；其他模型保持原流程。
      // Coda 分组条目（`<模型 ID>@<分组 UUID>`）同样按真实模型查适配器与兼容目录。
      if (claims.tenant !== "coda" && modelId.includes("@")) resolvedSiteTarget = await resolveSiteTarget(claims, modelId);
      const upstreamModelId = resolvedSiteTarget?.upstreamModelId ?? (claims.tenant === "coda" ? parseCodaModelRef(modelId).modelId : modelId);
      const adapter = findVideoChannelAdapter(upstreamModelId);
      if (adapter) {
        const request = adapter.assertUpstreamBody({ ...body, model: upstreamModelId });
        let declared: unknown;
        if (claims.tenant === "coda") {
          const price = await billing.getModelPrice(modelId);
          if (!price || price.mediaType !== "video") throw Object.assign(new Error("当前视频模型未开放或未配置价格"), { status: 403 });
          const {
            specPricing: _pricing,
            supportedProtocols: _protocols,
            supportedEndpoints: _endpoints,
            preferredProtocol: _prefProto,
            preferredEndpoint: _prefEp,
            ...specs
          } = price.specs;
          declared = { ...resolveUpstreamCompatModel(upstreamModelId), ...specs, id: modelId, type: "video", protocol: "newApiVideoAsync" };
        } else {
          resolvedSiteTarget ??= await resolveSiteTarget(claims, modelId);
          declared = resolvedSiteTarget.modelMetadata?.modelSpec;
        }
        const parsed = modelCatalogEntrySchema.safeParse(declared);
        if (!parsed.success || parsed.data.type !== "video" || parsed.data.id !== modelId) throw Object.assign(new Error("视频模型能力声明无效"), { status: 502 });
        assertCompatVideoRequest({ ...parsed.data, modelId: upstreamModelId, mode: parsed.data.modes }, request);
      }
    }

    const isObjectMetadata = Boolean(body.metadata && typeof body.metadata === "object" && !Array.isArray(body.metadata));
    const metaObj = isObjectMetadata ? { ...(body.metadata as Record<string, unknown>) } : undefined;
    const metaResolution = typeof metaObj?.resolution === "string" ? metaObj.resolution.trim() : undefined;
    const normalizedResolution = body.resolution ?? metaResolution;
    if (metaObj && normalizedResolution !== undefined) {
      metaObj.resolution = normalizedResolution;
    }

    const hashInputBody: Record<string, unknown> = {
      ...body,
      ...(normalizedResolution !== undefined ? { resolution: normalizedResolution } : {}),
      ...(metaObj !== undefined ? { metadata: metaObj } : {}),
    };
    delete hashInputBody.seconds;
    if (durationSeconds !== undefined) {
      hashInputBody.duration = durationSeconds;
    }
    const requestHash = computeRequestHash(req, modelId, hashInputBody);

    const endpoint = upstreamSubmitPath === "/v1/videos" ? "openai-video" : mediaType === "video" ? "video-generation" : "audio-generation";
    resolvedSiteTarget = await precheckEndpoint(claims, modelId, endpoint, resolvedSiteTarget);
    const hold = await billing.holdForRequest({
      userId: claims.sub,
      tenant: claims.tenant,
      requestId,
      requestHash,
      modelId,
      mediaType,
      allowedBillingModes: ["perSecond", "perCall"],
      ...(durationSeconds !== undefined ? { durationSeconds } : {}),
      count: 1,
      ...(mediaType === "video" && normalizedResolution !== undefined
        ? { specification: { resolution: normalizedResolution } }
        : {}),
      ...(mediaType === "video" ? { requested: requestedMediaOf(body, normalizedResolution) } : {}),
      telemetry: { stream: false, requestPath: upstreamSubmitPath },
    });
    if (hold.duplicate) {
      const view = billing.viewUsage(hold.usage);
      if (hold.usage.state === "succeeded") {
        res.json({ id: hold.usage.id, task_id: hold.usage.id, status: "queued" });
        return;
      }
      if (view.receipt && typeof view.receipt === "object" && !Array.isArray(view.receipt)) {
        res.json(view.receipt);
        return;
      }
      let hasBoundTaskId = false;
      if (hold.usage.sealedTask) {
        try {
          const unsealed = database.unseal<SealedGatewayTask>(hold.usage.sealedTask, `usageTask:${hold.usage.id}:${claims.sub}`);
          hasBoundTaskId = Boolean(unsealed.upstreamTaskId);
        } catch {
          hasBoundTaskId = false;
        }
      }
      if (hasBoundTaskId || hold.usage.state === "failed" || hold.usage.state === "cancelled") {
        res.json({ id: hold.usage.id, task_id: hold.usage.id, status: hold.usage.state });
        return;
      }
      res.status(202).json({ object: "request", ...view, task_id: hold.usage.id });
      return;
    }

    const upstreamBody: Record<string, unknown> = {
      ...body,
      model: modelId,
      ...(body.n !== undefined ? { n: 1 } : {}),
      ...(durationSeconds !== undefined ? { duration: durationSeconds } : {}),
      ...(durationSeconds !== undefined ? { seconds: String(durationSeconds) } : {}),
      ...(normalizedResolution !== undefined ? { resolution: normalizedResolution } : {}),
      ...(metaObj !== undefined ? { metadata: metaObj } : {}),
    };
    delete upstreamBody.modelId;
    delete upstreamBody.request_id;
    delete upstreamBody.requestId;

    let dispatched: Awaited<ReturnType<typeof dispatchUpstream>>;
    try {
      dispatched = await dispatchUpstream({
        claims,
        modelId,
        endpoint: upstreamSubmitPath === "/v1/videos" ? "openai-video" : mediaType === "video" ? "video-generation" : "audio-generation",
        path: upstreamSubmitPath,
        method: "POST",
        body: upstreamBody,
        timeoutMs: 120000,
        requestId,
        usageId: hold.usageId,
        mediaType,
        priceSnapshot: hold.priceSnapshot,
        resolvedSiteTarget,
      });
    } catch (error) {
      const notAccepted = (error as { upstreamNotAccepted?: boolean })?.upstreamNotAccepted === true;
      // 超时或连接中断无法证明上游未受理：保持预扣，等待凭上游可信证据人工释放或绑定任务，绝不重发。
      if (!notAccepted) console.error("异步媒体提交结果未知", { usageId: hold.usageId, requestId, modelId, mediaType, ...formatSafeErrorSummary(error) });
      await billing.settleRequest({
        userId: claims.sub,
        requestId,
        state: notAccepted ? "failed" : "unknown",
        ...(notAccepted ? {} : { reconcileReason: "submit_transport_error", nextCheckAt: null }),
      });
      throw error;
    }

    const { response, channelId, upstreamOrigin, downloadOrigins, siteTarget, channelApiKey } = dispatched;
    if (!response.ok) {
      const rejection = await readUpstreamRejection(response);
      const rejected = rejection.noCharge === true && response.status !== 409 && rejection.code !== "idempotency_key_reused";
      const evidence = { usageId: hold.usageId, requestId, channelId, modelId, mediaType, ...rejection };
      if (rejected) console.warn("异步媒体提交被上游拒绝", evidence);
      else console.error("异步媒体提交结果未知", evidence);
      await billing.settleRequest({
        userId: claims.sub,
        requestId,
        state: rejected ? "failed" : "unknown",
        channelId,
        ...(rejected
          ? { receipt: { id: hold.usageId, task_id: hold.usageId, status: "failed", error: { code: rejection.code ?? "upstream_rejected", ...(rejection.message ? { message: rejection.message } : {}) }, upstreamStatus: rejection.upstreamStatus, ...(rejection.upstreamRequestId ? { upstreamRequestId: rejection.upstreamRequestId } : {}) } }
          : { reconcileReason: response.status === 409 ? "submit_upstream_conflict" : "submit_upstream_5xx", nextCheckAt: null }),
      });
      throw upstreamResponseError(rejected ? response.status : 502, rejection.message ? `上游拒绝了生成任务请求：${rejection.message}` : "上游拒绝了生成任务请求", response.headers.get("retry-after"));
    }

    let parsed: Record<string, unknown>;
    try {
      const text = await readResponseTextLimited(response);
      parsed = JSON.parse(text) as Record<string, unknown>;
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
        throw new Error("invalid_json");
      }
    } catch {
      await billing.settleRequest({
        userId: claims.sub,
        requestId,
        state: "unknown",
        channelId,
        reconcileReason: "invalid_submit_response",
        nextCheckAt: null,
      });
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502 });
    }

    const dataObj = (parsed.data && typeof parsed.data === "object" && !Array.isArray(parsed.data) ? parsed.data : parsed) as Record<string, unknown>;
    const rawTaskId = dataObj.id ?? dataObj.task_id ?? dataObj.taskId;
    const upstreamTaskId = typeof rawTaskId === "string" ? rawTaskId.trim() : "";
    if (!upstreamTaskId || upstreamTaskId.length > 256) {
      await billing.settleRequest({
        userId: claims.sub,
        requestId,
        state: "unknown",
        channelId,
        reconcileReason: "missing_task_id",
        nextCheckAt: null,
      });
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502 });
    }

    const taskMeta: SealedGatewayTask = {
      channelId,
      upstreamTaskId,
      upstreamOrigin,
      upstreamSubmitPath,
      tenant: claims.tenant,
      modelId,
      mediaType,
      downloadOrigins,
      submitRequestId: requestId,
      ...(channelApiKey ? { channelApiKey } : {}),
      ...(siteTarget ? { upstreamSubject: siteTarget.subject, queryCredentials: siteTarget.credentials } : {}),
    };
    const sealedTask = database.seal(taskMeta, `usageTask:${hold.usageId}:${claims.sub}`);
    const bound = await billing.bindTaskUpstream({
      userId: claims.sub,
      usageId: hold.usageId,
      channelId,
      sealedTask,
      nextCheckAt: new Date(Date.now() + 30_000),
      reconcileReason: null,
      telemetry: dispatched.telemetry,
    });
    if (!bound) {
      console.error("上游已受理但用量已结束，未绑定任务", { usageId: hold.usageId, requestId, channelId, modelId, upstreamTaskId });
      throw Object.assign(new Error("任务状态已变化，请查询原请求"), { status: 409, code: "task_changed" });
    }

    res.json({
      id: hold.usageId,
      task_id: hold.usageId,
      status: "queued",
    });
  }

  async function queryAsyncMediaTask(
    req: Request,
    res: ExpressResponse,
    mediaType: "video" | "audio" | "music",
    suffix: "" | "/artifacts" | "/cancel",
    taskIdOverride?: string,
  ) {
    const claims = await authenticateRequest(req);
    const taskId = typeof taskIdOverride === "string"
      ? taskIdOverride.trim()
      : typeof req.params.taskId === "string"
        ? req.params.taskId.trim()
        : "";
    const usage = await billing.getUsageById(claims.sub, taskId);
    const matchesMediaType = usage && (
      usage.mediaType === mediaType ||
      (mediaType === "music" && usage.mediaType === "audio") ||
      (mediaType === "audio" && usage.mediaType === "music")
    );
    if (!usage || usage.tenant !== claims.tenant || !matchesMediaType) {
      throw Object.assign(new Error("任务不存在"), { status: 404, code: "task_not_found" });
    }
    const view = billing.viewUsage(usage);
    const savedReceipt = view.receipt && typeof view.receipt === "object" && !Array.isArray(view.receipt)
      ? (view.receipt as Record<string, unknown>)
      : undefined;
    let unsealedMeta: SealedGatewayTask | undefined;
    if (usage.sealedTask) {
      try {
        unsealedMeta = database.unseal<SealedGatewayTask>(usage.sealedTask, `usageTask:${usage.id}:${claims.sub}`);
      } catch {
        unsealedMeta = undefined;
      }
    }
    if (!unsealedMeta && usage.sealedTask && usage.state === "succeeded" && mediaType === "audio") {
      throw Object.assign(new Error("任务来源不可用"), { status: 409, code: "invalid_task_metadata" });
    }
    if (unsealedMeta) {
      if (unsealedMeta.tenant !== claims.tenant) {
        throw Object.assign(new Error("任务不存在"), { status: 404, code: "task_not_found" });
      }
      const compatibleTaskType =
        unsealedMeta.mediaType === mediaType ||
        (mediaType === "audio" && unsealedMeta.mediaType === "music");
      if (!compatibleTaskType) {
        throw Object.assign(new Error("任务不存在"), { status: 404, code: "task_not_found" });
      }
    } else if (usage.mediaType !== mediaType) {
      throw Object.assign(new Error("任务不存在"), { status: 404, code: "task_not_found" });
    }
    const terminal = usage.state === "succeeded" || usage.state === "failed" || usage.state === "cancelled";
    if (terminal && suffix === "/cancel") {
      res.json({ id: usage.id, task_id: usage.id, status: usage.state });
      return;
    }
    if (usage.state === "failed" || usage.state === "cancelled") {
      if (suffix === "/artifacts") throw Object.assign(new Error("任务没有可用产物"), { status: 409 });
      res.json({
        ...(savedReceipt ?? { id: usage.id, task_id: usage.id, status: usage.state }),
        ...(taskIdOverride !== undefined ? { taskICode: usage.id } : {}),
      });
      return;
    }
    if (usage.state === "succeeded" && (mediaType === "video" || unsealedMeta?.mediaType === "music" || mediaType === "music")) {
      if (
        suffix === ""
        && (unsealedMeta?.mediaType === "music" || mediaType === "music")
        && savedReceipt?.status === "succeeded"
        && (savedReceipt.action === "boost_style" || savedReceipt.action === "lyrics")
        && savedReceipt.result && typeof savedReceipt.result === "object"
      ) {
        res.json(savedReceipt);
        return;
      }
      if (!unsealedMeta || typeof unsealedMeta.upstreamTaskId !== "string" || !unsealedMeta.upstreamTaskId.trim()
        || unsealedMeta.upstreamTaskId !== unsealedMeta.upstreamTaskId.trim() || unsealedMeta.upstreamTaskId.length > 256
        || unsealedMeta.modelId !== usage.modelId || unsealedMeta.channelId !== usage.channelId
        || !Array.isArray(unsealedMeta.downloadOrigins) || !unsealedMeta.downloadOrigins.every(origin => typeof origin === "string")
        || (unsealedMeta.submitRequestId !== undefined && unsealedMeta.submitRequestId !== usage.requestId)) {
        throw Object.assign(new Error("任务来源不可用"), { status: 409, code: "invalid_task_metadata" });
      }
      const apiKey = await resolveTaskCredential(usage, unsealedMeta, claims);
      if (!apiKey) throw Object.assign(new Error("任务查询凭据不可用"), { status: 409, code: "query_auth_required" });
      if (suffix === "/artifacts" && unsealedMeta.mediaType === "music") {
        try {
          const result = await readBoundTask(usage, unsealedMeta, apiKey, "/artifacts");
          res.json(result);
          return;
        } catch (error) {
          if (![404, 405].includes((error as { upstreamStatus?: number }).upstreamStatus ?? 0)) throw error;
        }
      }
      const result = await readBoundTask(usage, unsealedMeta, apiKey, "") as Record<string, unknown>;
      if (result.status !== "succeeded") {
        throw Object.assign(new Error("上游暂未返回已完成的任务结果"), { status: 502, code: "invalid_query_response" });
      }
      if (suffix === "/artifacts") {
        const artifacts = Array.isArray(result.artifacts) ? result.artifacts : [];
        if (unsealedMeta.mediaType === "video" && !artifacts.some(item => item.type === "video") && typeof result.video_url === "string") {
          artifacts.push({ type: "video", content_url: result.video_url });
        }
        if (artifacts.length === 0) throw Object.assign(new Error("任务没有可用产物"), { status: 409 });
        res.json({ id: usage.id, task_id: usage.id, artifacts });
        return;
      }
      res.json({ ...result, ...(taskIdOverride !== undefined ? { taskICode: usage.id } : {}) });
      return;
    }
    if (suffix === "" && usage.state === "succeeded" && savedReceipt?.artifactDelivery !== "upstream") {
      res.json({
        ...(savedReceipt ?? { id: usage.id, task_id: usage.id, status: usage.state }),
        ...(taskIdOverride !== undefined ? { taskICode: usage.id } : {}),
      });
      return;
    }
    if (suffix === "/artifacts" && usage.state === "succeeded" && savedReceipt && Array.isArray(savedReceipt.artifacts) && savedReceipt.artifacts.length > 0) {
      res.json({ id: usage.id, task_id: usage.id, artifacts: savedReceipt.artifacts });
      return;
    }
    if (!usage.sealedTask) {
      res.status(202).json({ object: "request", ...view, task_id: usage.id });
      return;
    }
    if (!unsealedMeta) {
      await billing.settleRequest({
        userId: usage.userId,
        requestId: usage.requestId,
        reconcileVersion: usage.reconcileVersion,
        state: "unknown",
        reconcileReason: "corrupted_task_metadata",
        nextCheckAt: null,
      });
      const refreshed = await billing.getUsageById(claims.sub, taskId);
      res.status(202).json({ object: "request", ...(refreshed ? billing.viewUsage(refreshed) : view), task_id: usage.id });
      return;
    }
    const meta = unsealedMeta;
    if (!meta.upstreamTaskId) {
      res.status(202).json({ object: "request", ...view, task_id: usage.id });
      return;
    }
    const apiKey = await resolveTaskCredential(usage, meta, claims);
    if (!apiKey) {
      if (usage.state === "succeeded" && savedReceipt?.artifactDelivery === "upstream") {
        throw Object.assign(new Error("内联语音任务查询凭据已失效，无法向原上游拉取音频产物"), { status: 409, code: "query_auth_required" });
      }
      const refreshed = await billing.getUsageById(claims.sub, taskId);
      res.status(202).json({ object: "request", ...(refreshed ? billing.viewUsage(refreshed) : view), task_id: usage.id });
      return;
    }
    const result = await readBoundTask(usage, meta, apiKey, suffix);
    res.json(result);
  }

  return {
    submitAsyncMediaTask,
    queryAsyncMediaTask,
  };
}

export type GatewayAsyncMedia = ReturnType<typeof createAsyncMedia>;
