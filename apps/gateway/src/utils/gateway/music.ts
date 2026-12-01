import type { Request, Response as ExpressResponse } from "express";
import { readResponseTextLimited } from "@coda/identity/oidc";
import { getDirectMusicCapabilities } from "@coda/music";
import { parseCodaModelRef } from "@coda/billing";
import type { MusicOperation } from "@coda/music";
import { musicTaskBodySchema, validateMusicBodyAgainstCapabilities, type SealedGatewayTask } from "./schemas";
import { computeRequestHash, normalizeRequestId, parseBodyOrThrow, upstreamResponseError } from "./helpers";
import type { GatewayContext } from "./context";
import type { GatewayAuth } from "./auth";
import type { GatewayUpstream } from "./upstream";
import type { GatewayTaskQuery } from "./taskQuery";
import type { GatewayMusicSources } from "./musicSources";

// 音乐：音乐任务提交与请求状态查询。
export function createMusic(
  ctx: GatewayContext,
  {
    authenticateRequest,
    resolveSiteTarget,
    precheckEndpoint,
    dispatchUpstream,
    resolveTaskCredential,
    readBoundTask,
    musicSources,
  }: GatewayAuth & GatewayUpstream & GatewayTaskQuery & { musicSources: GatewayMusicSources },
) {
  const { database, billing } = ctx;

  async function submitMusicTask(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const body = parseBodyOrThrow(musicTaskBodySchema, req.body, "缺少或无效的音乐任务请求参数");
    const modelId = body.model;
    const requestId = normalizeRequestId(req, body.request_id ?? body.requestId);
    res.locals.gatewayRequestId = requestId;
    const requestHash = computeRequestHash(req, modelId, body as Record<string, unknown>);
    const respondMusicDuplicate = (usage: NonNullable<Awaited<ReturnType<typeof billing.getUsageByRequest>>>) => {
      const view = billing.viewUsage(usage);
      if (usage.state === "succeeded") {
        res.json({ id: usage.id, task_id: usage.id, status: "queued" });
        return;
      }
      if (view.receipt && typeof view.receipt === "object" && !Array.isArray(view.receipt)) {
        res.json(view.receipt);
        return;
      }
      let hasBoundTaskId = false;
      if (usage.sealedTask) {
        try {
          const unsealed = database.unseal<SealedGatewayTask>(usage.sealedTask, `usageTask:${usage.id}:${claims.sub}`);
          hasBoundTaskId = Boolean(unsealed.upstreamTaskId);
        } catch {
          hasBoundTaskId = false;
        }
      }
      if (hasBoundTaskId || usage.state === "failed" || usage.state === "cancelled") {
        res.json({ id: usage.id, task_id: usage.id, status: usage.state });
        return;
      }
      res.status(202).json({ object: "request", ...view, task_id: usage.id });
    };

    const rejectBeforeDispatch = async (cause: unknown): Promise<void> => {
      const status = (cause as { status?: number })?.status;
      if (![400, 401, 402, 403, 404, 409].includes(status ?? 0)) throw cause;
      const result = await billing.rejectUnstartedRequest({
        userId: claims.sub, tenant: claims.tenant, requestId, requestHash, modelId, mediaType: "music",
      });
      // 同 ID 的并发请求可能已经先预扣，必须返回其真实状态或摘要冲突，不能再宣称未扣费。
      if (result.duplicate) { respondMusicDuplicate(result.usage); return; }
      res.set({ "X-Partner-No-Charge": "true", "X-Coda-Request-Id": requestId });
      throw cause;
    };

    const existing = await billing.getUsageByRequest(claims.sub, requestId);
    if (existing) {
      if (existing.tenant !== claims.tenant || existing.requestHash !== requestHash || existing.modelId !== modelId) {
        throw Object.assign(new Error("请求标识已用于其他内容"), { status: 409, code: "request_id_conflict" });
      }
      respondMusicDuplicate(existing);
      return;
    }

    let resolvedSiteTarget: Awaited<ReturnType<typeof resolveSiteTarget>> | undefined;
    let effectiveAction: MusicOperation;
    let resolvedDirectUrls: string[] | undefined;
    const directSourceIds = body.direct_source
      ? [body.direct_source.source_id]
      : body.direct_sources
        ? body.direct_sources.map(item => item.source_id)
        : [];

    try {
      if (claims.tenant === "coda") {
        const price = await billing.getModelPrice(modelId);
        if (!price || price.mediaType !== "music") {
          throw Object.assign(new Error("当前音乐模型未开放或未配置价格"), { status: 403, code: "model_not_available" });
        }
        if (price.billingMode !== "perCall") {
          throw Object.assign(new Error("音乐网关当前仅支持按次计费模型"), { status: 400, code: "unsupported_billing_mode" });
        }
        const rawSpec = price.specs?.modelSpec && typeof price.specs.modelSpec === "object" ? (price.specs.modelSpec as Record<string, unknown>) : undefined;
        // 分组条目按真实模型核对能力（能力声明里的 modelId 是真实模型）；计费与路由仍用条目 ID。
        const upstreamModelId = parseCodaModelRef(modelId).modelId;
        const rawMusicCap = price.specs?.music ?? rawSpec?.music ?? getDirectMusicCapabilities(upstreamModelId, undefined, { directSourceEnabled: musicSources.enabled });
        effectiveAction = validateMusicBodyAgainstCapabilities(
          { ...body, model: upstreamModelId },
          rawMusicCap,
          { directSourceEnabled: musicSources.enabled, upstreamModelId },
        );
      } else {
        resolvedSiteTarget = await resolveSiteTarget(claims, modelId);
        const modelSpec = resolvedSiteTarget.modelMetadata?.modelSpec && typeof resolvedSiteTarget.modelMetadata.modelSpec === "object"
          ? (resolvedSiteTarget.modelMetadata.modelSpec as Record<string, unknown>)
          : undefined;
        const fallbackCap = getDirectMusicCapabilities(resolvedSiteTarget.upstreamModelId, undefined, { directSourceEnabled: musicSources.enabled });
        const rawMusicCap = modelSpec?.music
          ?? (resolvedSiteTarget.modelMetadata as Record<string, unknown> | undefined)?.music
          ?? (fallbackCap ? { ...fallbackCap, modelId } : undefined);
        effectiveAction = validateMusicBodyAgainstCapabilities(
          body,
          rawMusicCap,
          { directSourceEnabled: musicSources.enabled, upstreamModelId: resolvedSiteTarget.upstreamModelId },
        );
      }
    } catch (cause) {
      return rejectBeforeDispatch(cause);
    }

    // 端点不支持时按统一规则返回 400 endpoint_not_supported，不预扣、不占用 requestId。
    resolvedSiteTarget = await precheckEndpoint(claims, modelId, "music", resolvedSiteTarget);

    // 在预扣积分前完成全部直连来源校验、续租与 6 小时预签名地址生成，避免无效来源在预扣后锁住积分。
    if (directSourceIds.length > 0) {
      try {
        const resolved = await musicSources.resolveForTask({
          userId: claims.sub,
          tenant: claims.tenant,
          sourceIds: directSourceIds,
        });
        resolvedDirectUrls = resolved.urls;
      } catch (cause) {
        return rejectBeforeDispatch(cause);
      }
    }

    let hold: Awaited<ReturnType<typeof billing.holdForRequest>>;
    try {
      hold = await billing.holdForRequest({
        userId: claims.sub,
        tenant: claims.tenant,
        requestId,
        requestHash,
        modelId,
        mediaType: "music",
        allowedBillingModes: ["perCall"],
        count: 1,
        telemetry: { stream: false, requestPath: "/music/v1/tasks" },
      });
    } catch (cause) {
      return rejectBeforeDispatch(cause);
    }
    if (hold.duplicate) {
      respondMusicDuplicate(hold.usage);
      return;
    }

    const multiSourceAction = effectiveAction === "mashup" || effectiveAction === "inspire";
    const upstreamBody: Record<string, unknown> = {
      model: modelId,
      action: effectiveAction,
      ...(body.params !== undefined ? { params: body.params } : {}),
      ...(body.prompt !== undefined ? { prompt: body.prompt } : {}),
      ...(resolvedDirectUrls?.length && !multiSourceAction ? { audio_url: resolvedDirectUrls[0] } : {}),
      ...(resolvedDirectUrls?.length && multiSourceAction ? { audio_urls: resolvedDirectUrls } : {}),
    };

    let dispatched: Awaited<ReturnType<typeof dispatchUpstream>>;
    try {
      dispatched = await dispatchUpstream({
        claims,
        modelId,
        endpoint: "music",
        path: "/music/v1/tasks",
        method: "POST",
        body: upstreamBody,
        timeoutMs: 120000,
        requestId,
        usageId: hold.usageId,
        mediaType: "music",
        musicAction: effectiveAction,
        priceSnapshot: hold.priceSnapshot,
        resolvedSiteTarget,
      });
    } catch (error) {
      const notAccepted = (error as { upstreamNotAccepted?: boolean })?.upstreamNotAccepted === true;
      await billing.settleRequest({
        userId: claims.sub,
        requestId,
        state: notAccepted ? "failed" : "unknown",
        ...(notAccepted ? { reconcileReason: "preflight_rejected" } : { reconcileReason: "submit_transport_error", nextCheckAt: null }),
      });
      throw error;
    }

    const { response, channelId, upstreamOrigin, downloadOrigins, siteTarget, channelApiKey } = dispatched;
    if (!response.ok) {
      const text = await readResponseTextLimited(response).catch(() => "");
      let evidence: { error?: { no_charge?: boolean; code?: string } } = {};
      try { evidence = JSON.parse(text); } catch {}
      const rejected = evidence.error?.code !== "idempotency_key_reused" &&
        (evidence.error?.no_charge === true || response.headers.get("x-partner-no-charge") === "true");
      await billing.settleRequest({
        userId: claims.sub,
        requestId,
        state: rejected ? "failed" : "unknown",
        channelId,
        ...(rejected ? { reconcileReason: "submit_rejected" } : { reconcileReason: "submit_upstream_5xx", nextCheckAt: null }),
      });
      if (rejected) {
        res.set("X-Partner-No-Charge", "true");
      }
      throw upstreamResponseError(response.status, "上游拒绝了音乐生成请求", response.headers.get("retry-after"));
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
    const rawTaskId = dataObj.task_id ?? dataObj.id ?? dataObj.taskId;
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
      upstreamSubmitPath: "/music/v1/tasks",
      tenant: claims.tenant,
      modelId,
      mediaType: "music",
      musicAction: effectiveAction,
      downloadOrigins,
      submitRequestId: requestId,
      ...(channelApiKey ? { channelApiKey } : {}),
      ...(siteTarget ? { upstreamSubject: siteTarget.subject, queryCredentials: siteTarget.credentials } : {}),
    };
    const sealedTask = database.seal(taskMeta, `usageTask:${hold.usageId}:${claims.sub}`);
    await billing.bindTaskUpstream({
      userId: claims.sub,
      usageId: hold.usageId,
      channelId,
      sealedTask,
      nextCheckAt: new Date(Date.now() + 30_000),
      reconcileReason: null,
      telemetry: dispatched.telemetry,
    });

    res.json({
      id: hold.usageId,
      task_id: hold.usageId,
      status: "queued",
    });
  }

  async function getMusicRequestStatus(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const requestId = typeof req.params.requestId === "string" ? req.params.requestId.trim() : "";
    if (!requestId || requestId.length > 128 || !/^[A-Za-z0-9_.:-]+$/.test(requestId)) {
      throw Object.assign(new Error("requestId 格式无效"), { status: 400, code: "invalid_request_id" });
    }
    const usage = await billing.getUsageByRequest(claims.sub, requestId);
    if (!usage || usage.tenant !== claims.tenant || (usage.mediaType !== "music" && usage.mediaType !== "audio")) {
      throw Object.assign(new Error("音乐请求记录不存在"), { status: 404, code: "request_not_found" });
    }
    let unsealedMeta: SealedGatewayTask | undefined;
    let hasUpstreamTaskId = false;
    let isMusicTask = usage.mediaType === "music";
    if (usage.sealedTask) {
      try {
        unsealedMeta = database.unseal<SealedGatewayTask>(usage.sealedTask, `usageTask:${usage.id}:${claims.sub}`);
        hasUpstreamTaskId = Boolean(unsealedMeta.upstreamTaskId);
        if (unsealedMeta.mediaType === "music") isMusicTask = true;
      } catch {
        hasUpstreamTaskId = false;
      }
    }
    if (!isMusicTask) {
      throw Object.assign(new Error("音乐请求记录不存在"), { status: 404, code: "request_not_found" });
    }
    if (!hasUpstreamTaskId && (usage.state === "failed" || usage.state === "cancelled")) {
      res.set("X-Partner-No-Charge", "true");
      res.status(404).json({
        error: {
          code: "E_NO_TASK",
          message: "音乐请求未创建上游任务",
          no_charge: true,
        },
      });
      return;
    }
    if (!hasUpstreamTaskId) {
      if (usage.state === "running") {
        res.json({ status: "pending", task_id: null });
        return;
      }
      res.status(409).json({
        error: {
          type: "invalid_request_error",
          code: "submission_outcome_unknown",
          message: "上游未返回音乐任务编号且不支持按请求标识无副作用反查，请保留原请求标识联系管理员核对，勿重复提交",
          no_charge: false,
        },
      });
      return;
    }
    let currentState = usage.state;
    if (unsealedMeta && (currentState === "running" || currentState === "unknown")) {
      const apiKey = await resolveTaskCredential(usage, unsealedMeta, claims);
      if (apiKey) {
        await readBoundTask(usage, unsealedMeta, apiKey, "", 15000);
        const refreshed = await billing.getUsageById(claims.sub, usage.id);
        if (refreshed) currentState = refreshed.state;
      }
    }
    const mappedStatus: "running" | "succeeded" | "failed" = currentState === "succeeded"
      ? "succeeded"
      : (currentState === "failed" || currentState === "cancelled")
        ? "failed"
        : "running";
    res.json({ status: mappedStatus, task_id: usage.id });
  }

  return {
    submitMusicTask,
    getMusicRequestStatus,
  };
}

export type GatewayMusic = ReturnType<typeof createMusic>;
