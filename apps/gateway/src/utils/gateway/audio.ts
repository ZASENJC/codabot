import type { Request, Response as ExpressResponse } from "express";
import { readResponseTextLimited } from "@coda/identity/oidc";
import { isValidDurationSeconds } from "@coda/billing";
import { audioSpeechBodySchema, seedAudioCreateBodySchema, seedAudioStatusBodySchema, type SealedGatewayTask } from "./schemas";
import { computeRequestHash, normalizeRequestId, parseBodyOrThrow, readUpstreamRejection, upstreamResponseError } from "./helpers";
import type { GatewayContext } from "./context";
import type { GatewayAuth } from "./auth";
import type { GatewayUpstream } from "./upstream";
import type { GatewayAsyncMedia } from "./asyncMedia";

// 音频：同步语音合成与 Seed 音频任务。
export function createAudio(ctx: GatewayContext, { authenticateRequest, resolveSiteTarget, validateDownloadUrl, validateMediaUrlsInPayload, settleSyncUnknown, dispatchUpstream, precheckEndpoint, respondDuplicateUsage, queryAsyncMediaTask }: GatewayAuth & GatewayUpstream & GatewayAsyncMedia) {
  const { database, billing } = ctx;

  async function handleAudioSpeech(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const body = parseBodyOrThrow(audioSpeechBodySchema, req.body, "缺少或无效的语音生成请求参数");
    const modelId = body.model;
    const durationSeconds = body.duration !== undefined ? Math.ceil(body.duration) : undefined;
    const requestId = normalizeRequestId(req, body.request_id ?? body.requestId);
    const requestHash = computeRequestHash(req, modelId, body as Record<string, unknown>);
    const resolvedSiteTarget = await precheckEndpoint(claims, modelId, "audio-speech");
    const hold = await billing.holdForRequest({
      userId: claims.sub,
      tenant: claims.tenant,
      requestId,
      requestHash,
      modelId,
      mediaType: "audio",
      allowedBillingModes: ["perCall"],
      ...(durationSeconds !== undefined ? { durationSeconds } : {}),
      count: 1,
      telemetry: { stream: false, requestPath: "/v1/audio/speech" },
    });
    if (hold.duplicate) {
      respondDuplicateUsage(res, hold.usage);
      return;
    }
    const upstreamBody: Record<string, unknown> = {
      ...body,
      model: modelId,
      ...(durationSeconds !== undefined ? { duration: durationSeconds } : {}),
    };
    delete upstreamBody.request_id;
    delete upstreamBody.requestId;
    let dispatched: Awaited<ReturnType<typeof dispatchUpstream>>;
    try {
      dispatched = await dispatchUpstream({
        claims,
        modelId,
        endpoint: "audio-speech",
        path: "/v1/audio/speech",
        method: "POST",
        body: upstreamBody,
        timeoutMs: 120000,
        maxResponseBytes: 20 * 1024 * 1024,
        requestId,
        usageId: hold.usageId,
        priceSnapshot: hold.priceSnapshot,
        ...(resolvedSiteTarget ? { resolvedSiteTarget } : {}),
      });
    } catch (error) {
      const notAccepted = (error as { upstreamNotAccepted?: boolean })?.upstreamNotAccepted === true;
      await (notAccepted
        ? billing.settleRequest({ userId: claims.sub, requestId, state: "failed" })
        : settleSyncUnknown(claims, requestId, null, "sync_dispatch_unknown"));
      throw error;
    }
    const { response, channelId, downloadOrigins, startedAt, telemetry: dispatchTelemetry } = dispatched;
    const elapsedMs = () => Math.max(1, Math.round(performance.now() - startedAt));
    if (!response.ok) {
      const rejection = await readUpstreamRejection(response);
      const rejected = rejection.noCharge === true && response.status !== 409 && rejection.code !== "idempotency_key_reused";
      console.warn("同步请求被上游拒绝", { requestId, channelId, modelId, tenant: claims.tenant, ...rejection });
      const failTelemetry = { ...dispatchTelemetry, durationMs: elapsedMs() };
      await (rejected
        ? billing.settleRequest({ userId: claims.sub, requestId, state: "failed", channelId, telemetry: failTelemetry })
        : settleSyncUnknown(claims, requestId, channelId, "sync_upstream_5xx", failTelemetry));
      throw upstreamResponseError(response.status, "上游拒绝了语音生成请求", response.headers.get("retry-after"));
    }
    try {
      const rawContentType = response.headers.get("content-type") ?? "";
      const mimeType = rawContentType.split(";")[0]!.trim().toLowerCase();
      if (mimeType === "application/json") {
        const text = await readResponseTextLimited(response);
        const parsed = JSON.parse(text) as Record<string, unknown>;
        if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
          throw Object.assign(new Error("上游语音 JSON 响应格式无效"), { status: 502 });
        }
        const dataObj = parsed.data && typeof parsed.data === "object" && !Array.isArray(parsed.data)
          ? (parsed.data as Record<string, unknown>)
          : undefined;
        const candidateUrl = parsed.audio_url ?? parsed.url ?? dataObj?.audio_url ?? dataObj?.url ?? (typeof dataObj?.data === "string" ? dataObj.data : undefined);
        const candidateB64 = parsed.b64_json ?? parsed.audio_base64 ?? dataObj?.b64_json ?? dataObj?.audio_base64;
        const hasValidMediaUrl = typeof candidateUrl === "string" && (
          candidateUrl.startsWith("https://") ||
          candidateUrl.startsWith("http://") ||
          /^data:audio\/[a-z0-9.+-]+;base64,[a-z0-9+/]+={0,2}$/i.test(candidateUrl)
        );
        const hasValidB64 = typeof candidateB64 === "string" && candidateB64.trim().length > 0;
        if (!hasValidMediaUrl && !hasValidB64) {
          throw Object.assign(new Error("上游语音 JSON 响应缺少有效的音频内容"), { status: 502 });
        }
        if (typeof candidateUrl === "string" && (candidateUrl.startsWith("https://") || candidateUrl.startsWith("http://"))) {
          validateDownloadUrl(candidateUrl, downloadOrigins);
        }
        validateMediaUrlsInPayload(parsed, downloadOrigins);
        const rawActualDuration = parsed.duration !== undefined ? parsed.duration : dataObj?.duration;
        if (rawActualDuration !== undefined && rawActualDuration !== null && !isValidDurationSeconds(rawActualDuration)) {
          throw Object.assign(new Error("上游语音响应时长参数无效"), { status: 502 });
        }
        const actualDuration = isValidDurationSeconds(rawActualDuration) ? Math.ceil(rawActualDuration) : durationSeconds;
        const trimmedUrl = hasValidMediaUrl ? (candidateUrl as string).trim() : undefined;
        const trimmedB64 = hasValidB64 ? (candidateB64 as string).trim() : undefined;
        const remoteAudioUrl = trimmedUrl && (trimmedUrl.startsWith("https://") || trimmedUrl.startsWith("http://"))
          ? trimmedUrl
          : undefined;
        await billing.settleRequest({
          userId: claims.sub,
          requestId,
          state: "succeeded",
          ...(actualDuration !== undefined ? { durationSeconds: actualDuration } : {}),
          count: 1,
          channelId,
          telemetry: { ...dispatchTelemetry, durationMs: elapsedMs() },
          receipt: {
            object: "audio.speech",
            status: "succeeded",
            ...(actualDuration !== undefined ? { duration: actualDuration } : {}),
            ...(remoteAudioUrl ? { audio_url: remoteAudioUrl, url: remoteAudioUrl } : {}),
          },
        });
        res.json({
          status: "succeeded",
          ...(trimmedUrl ? { audio_url: trimmedUrl, url: trimmedUrl } : {}),
          ...(trimmedB64 ? { b64_json: trimmedB64 } : {}),
          ...(actualDuration !== undefined ? { duration: actualDuration } : {}),
        });
        return;
      }
      if (!mimeType.startsWith("audio/")) {
        await response.body?.cancel().catch(() => {});
        throw Object.assign(new Error("上游未返回有效的音频内容类型"), { status: 502 });
      }
      const bytes = Buffer.from(await response.arrayBuffer());
      if (bytes.byteLength === 0) {
        throw Object.assign(new Error("上游返回了空音频内容"), { status: 502 });
      }
      await billing.settleRequest({
        userId: claims.sub,
        requestId,
        state: "succeeded",
        ...(durationSeconds !== undefined ? { durationSeconds } : {}),
        count: 1,
        channelId,
        telemetry: { ...dispatchTelemetry, durationMs: elapsedMs() },
        receipt: {
          object: "audio.speech",
          status: "succeeded",
          content_type: mimeType,
          ...(durationSeconds !== undefined ? { duration: durationSeconds } : {}),
        },
      });
      res.set("Content-Type", rawContentType || "audio/mpeg");
      res.send(bytes);
    } catch (error) {
      await settleSyncUnknown(claims, requestId, channelId, "sync_response_invalid", { ...dispatchTelemetry, durationMs: elapsedMs() });
      if ((error as { status?: number })?.status) throw error;
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502 });
    }
  }

  async function handleSeedAudioCreate(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const body = parseBodyOrThrow(seedAudioCreateBodySchema, req.body, "缺少或无效的语音生成请求参数");
    const modelId = body.model;
    const durationSeconds = body.duration !== undefined ? Math.ceil(body.duration) : undefined;
    const requestId = normalizeRequestId(req, body.request_id ?? body.requestId);
    const requestHash = computeRequestHash(req, modelId, body as Record<string, unknown>);
    const respondSeedAudioDuplicate = (usage: NonNullable<Awaited<ReturnType<typeof billing.getUsageByRequest>>>) => {
      const view = billing.viewUsage(usage);
      let hasBoundTaskId = false;
      if (usage.sealedTask) {
        try {
          const unsealed = database.unseal<SealedGatewayTask>(usage.sealedTask, `usageTask:${usage.id}:${claims.sub}`);
          hasBoundTaskId = Boolean(unsealed.upstreamTaskId);
        } catch {
          hasBoundTaskId = false;
        }
      }
      if (view.receipt && typeof view.receipt === "object" && !Array.isArray(view.receipt)) {
        const rec = view.receipt as Record<string, unknown>;
        if (typeof rec.audio_url === "string" || typeof rec.url === "string") {
          res.json(rec);
          return;
        }
        if (rec.artifactDelivery === "upstream" && hasBoundTaskId) {
          res.json({ id: usage.id, task_id: usage.id, taskICode: usage.id, status: usage.state });
          return;
        }
        if (rec.object === "audio.speech") {
          res.status(202).json({ object: "request", ...view, task_id: usage.id, taskICode: usage.id });
          return;
        }
        res.json({ ...rec, taskICode: usage.id });
        return;
      }
      if (hasBoundTaskId || usage.state === "failed" || usage.state === "cancelled") {
        res.json({ id: usage.id, task_id: usage.id, taskICode: usage.id, status: usage.state });
        return;
      }
      res.status(202).json({ object: "request", ...view, task_id: usage.id, taskICode: usage.id });
    };

    const existing = await billing.getUsageByRequest(claims.sub, requestId);
    if (existing) {
      if (existing.tenant !== claims.tenant || existing.requestHash !== requestHash || existing.modelId !== modelId) {
        throw Object.assign(new Error("请求标识已用于其他内容"), { status: 409, code: "request_id_conflict" });
      }
      respondSeedAudioDuplicate(existing);
      return;
    }

    let resolvedSiteTarget: Awaited<ReturnType<typeof resolveSiteTarget>> | undefined;
    if (claims.tenant !== "coda") {
      resolvedSiteTarget = await resolveSiteTarget(claims, modelId);
    }
    await precheckEndpoint(claims, modelId, "audio-speech", resolvedSiteTarget);

    const hold = await billing.holdForRequest({
      userId: claims.sub,
      tenant: claims.tenant,
      requestId,
      requestHash,
      modelId,
      mediaType: "audio",
      allowedBillingModes: ["perCall"],
      ...(durationSeconds !== undefined ? { durationSeconds } : {}),
      count: 1,
      telemetry: { stream: false, requestPath: "/v1/tts/create" },
    });
    if (hold.duplicate) {
      respondSeedAudioDuplicate(hold.usage);
      return;
    }

    const upstreamBody: Record<string, unknown> = {
      ...body,
      model: modelId,
      ...(durationSeconds !== undefined ? { duration: durationSeconds } : {}),
    };
    delete upstreamBody.request_id;
    delete upstreamBody.requestId;

    let dispatched: Awaited<ReturnType<typeof dispatchUpstream>>;
    try {
      dispatched = await dispatchUpstream({
        claims,
        modelId,
        endpoint: "audio-speech",
        path: "/v1/tts/create",
        method: "POST",
        body: upstreamBody,
        timeoutMs: 120000,
        maxResponseBytes: 20 * 1024 * 1024,
        requestId,
        usageId: hold.usageId,
        mediaType: "audio",
        priceSnapshot: hold.priceSnapshot,
        resolvedSiteTarget,
      });
    } catch (error) {
      const notAccepted = (error as { upstreamNotAccepted?: boolean })?.upstreamNotAccepted === true;
      await billing.settleRequest({
        userId: claims.sub,
        requestId,
        state: notAccepted ? "failed" : "unknown",
        ...(notAccepted ? {} : { reconcileReason: "submit_transport_error", nextCheckAt: null }),
      });
      throw error;
    }

    const { response, channelId, upstreamOrigin, downloadOrigins, siteTarget, channelApiKey, startedAt, telemetry: dispatchTelemetry } = dispatched;
    const seedElapsedMs = () => Math.max(1, Math.round(performance.now() - startedAt));
    if (!response.ok) {
      const rejection = await readUpstreamRejection(response);
      const rejected = rejection.noCharge === true && response.status !== 409 && rejection.code !== "idempotency_key_reused";
      await billing.settleRequest({
        userId: claims.sub,
        requestId,
        state: rejected ? "failed" : "unknown",
        channelId,
        telemetry: { ...dispatchTelemetry, durationMs: seedElapsedMs() },
        ...(rejected ? {} : { reconcileReason: "submit_upstream_5xx", nextCheckAt: null }),
      });
      throw upstreamResponseError(response.status, "上游拒绝了语音生成请求", response.headers.get("retry-after"));
    }

    try {
      const rawContentType = response.headers.get("content-type") ?? "";
      const mimeType = rawContentType.split(";")[0]!.trim().toLowerCase();
      if (mimeType.startsWith("audio/")) {
        const bytes = Buffer.from(await response.arrayBuffer());
        if (bytes.byteLength === 0) {
          throw Object.assign(new Error("上游返回了空音频内容"), { status: 502 });
        }
        await billing.settleRequest({
          userId: claims.sub,
          requestId,
          state: "succeeded",
          ...(durationSeconds !== undefined ? { durationSeconds } : {}),
          count: 1,
          channelId,
          telemetry: { ...dispatchTelemetry, durationMs: seedElapsedMs() },
          receipt: {
            object: "audio.speech",
            status: "succeeded",
            content_type: mimeType,
            ...(durationSeconds !== undefined ? { duration: durationSeconds } : {}),
          },
        });
        res.set("Content-Type", rawContentType || "audio/mpeg");
        res.send(bytes);
        return;
      }

      const text = await readResponseTextLimited(response, 20 * 1024 * 1024);
      const parsed = JSON.parse(text) as Record<string, unknown>;
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
        throw Object.assign(new Error("上游语音 JSON 响应格式无效"), { status: 502 });
      }
      const dataObj = parsed.data && typeof parsed.data === "object" && !Array.isArray(parsed.data)
        ? (parsed.data as Record<string, unknown>)
        : undefined;
      const directCandidate = parsed.audio_url ?? parsed.url ?? dataObj?.audio_url ?? dataObj?.url ?? dataObj?.data ?? (typeof parsed.data === "string" ? parsed.data : undefined);
      if (typeof directCandidate === "string" && (/^https?:\/\//i.test(directCandidate.trim()) || /^data:audio\/[a-z0-9.+-]+;base64,[a-z0-9+/]+={0,2}$/i.test(directCandidate.trim()))) {
        const trimmedDirect = directCandidate.trim();
        const isRemote = /^https?:\/\//i.test(trimmedDirect);
        if (isRemote) {
          validateDownloadUrl(trimmedDirect, downloadOrigins);
        }
        validateMediaUrlsInPayload(parsed, downloadOrigins);
        const rawActualDuration = parsed.duration !== undefined ? parsed.duration : dataObj?.duration;
        if (rawActualDuration !== undefined && rawActualDuration !== null && !isValidDurationSeconds(rawActualDuration)) {
          throw Object.assign(new Error("上游语音响应时长参数无效"), { status: 502 });
        }
        const actualDuration = isValidDurationSeconds(rawActualDuration) ? Math.ceil(rawActualDuration) : durationSeconds;
        await billing.settleRequest({
          userId: claims.sub,
          requestId,
          state: "succeeded",
          ...(actualDuration !== undefined ? { durationSeconds: actualDuration } : {}),
          count: 1,
          channelId,
          telemetry: { ...dispatchTelemetry, durationMs: seedElapsedMs() },
          receipt: {
            object: "audio.speech",
            status: "succeeded",
            ...(actualDuration !== undefined ? { duration: actualDuration } : {}),
            ...(isRemote ? { audio_url: trimmedDirect, url: trimmedDirect } : {}),
          },
        });
        res.json({
          status: "succeeded",
          audio_url: trimmedDirect,
          url: trimmedDirect,
          ...(actualDuration !== undefined ? { duration: actualDuration } : {}),
        });
        return;
      }

      const rawTaskId = parsed.taskICode ?? parsed.task_id ?? parsed.id ?? dataObj?.taskICode ?? dataObj?.task_id ?? dataObj?.id ?? (typeof parsed.data === "string" ? parsed.data : undefined);
      const upstreamTaskId = typeof rawTaskId === "string" ? rawTaskId.trim() : "";
      if (!upstreamTaskId || upstreamTaskId.length > 256) {
        throw Object.assign(new Error("上游语音任务未返回有效的任务标识"), { status: 502 });
      }
      const taskMeta: SealedGatewayTask = {
        channelId,
        upstreamTaskId,
        upstreamOrigin,
        upstreamSubmitPath: "/v1/tts/create",
        tenant: claims.tenant,
        modelId,
        mediaType: "audio",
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
        telemetry: dispatchTelemetry,
      });
      const rawStatus = typeof parsed.status === "string" && parsed.status.trim()
        ? parsed.status.trim()
        : typeof dataObj?.status === "string" && dataObj.status.trim()
          ? dataObj.status.trim()
          : "queued";
      res.json({
        id: hold.usageId,
        task_id: hold.usageId,
        taskICode: hold.usageId,
        status: rawStatus,
      });
    } catch (error) {
      await billing.settleRequest({
        userId: claims.sub,
        requestId,
        state: "unknown",
        channelId,
        reconcileReason: "invalid_submit_response",
        nextCheckAt: null,
      });
      if ((error as { status?: number })?.status) throw error;
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502 });
    }
  }

  async function handleSeedAudioStatus(req: Request, res: ExpressResponse) {
    const body = parseBodyOrThrow(seedAudioStatusBodySchema, req.body, "缺少或无效的语音任务查询参数");
    await queryAsyncMediaTask(req, res, "audio", "", body.taskICode);
  }

  return {
    handleAudioSpeech,
    handleSeedAudioCreate,
    handleSeedAudioStatus,
  };
}

export type GatewayAudio = ReturnType<typeof createAudio>;
