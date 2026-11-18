import type { Request, Response as ExpressResponse } from "express";
import { readResponseTextLimited } from "@coda/identity/oidc";
import { isValidTokenCount } from "@coda/billing";
import { createHash } from "node:crypto";
import { conversationTrackingId, readConversationHeaders, withConversationFallback } from "@coda/identity/endpoints";
import { requestConcurrencySignal } from "@coda/server-kit/rateLimit";
import { assertSafeResponsesBody, chatCompletionBodySchema, chatForwardKeys, maxSafeInt32, readCacheUsage, responsesBodySchema, responsesForwardKeys } from "./schemas";
import { computeRequestHash, estimatePromptTokens, isUpstreamEndpointUnsupported, normalizeRequestId, parseBodyOrThrow, readUpstreamRejection, sanitizeChatCompletionReceipt, sanitizeResponsesReceipt, upstreamResponseError } from "./helpers";
import type { GatewayContext } from "./context";
import type { GatewayAuth } from "./auth";
import type { GatewayUpstream } from "./upstream";
import { assertMetadataEndpointSupported, assertPriceEndpointSupported } from "./protocols/registry";

// OpenAI 的 prompt_cache_key 上限 64 字符；更长的会话 ID 取摘要，保证同一会话始终得到同一个键。
const promptCacheKeyMaxLength = 64;
function promptCacheKeyFor(trackingId: string) {
  return trackingId.length <= promptCacheKeyMaxLength ? trackingId : createHash("sha256").update(trackingId).digest("hex");
}

// 文本：/v1/chat/completions 与 /v1/responses 的预扣、转发（含流式）与结算；端点声明预扣前先查一次，派发时按快照再核对（upstream.dispatchUpstream）。
export function createText(ctx: GatewayContext, { authenticateRequest, resolveSiteTarget, settleSyncUnknown, dispatchUpstream, respondDuplicateUsage }: GatewayAuth & GatewayUpstream) {
  const { billing } = ctx;

  async function handleChatCompletions(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const body = parseBodyOrThrow(chatCompletionBodySchema, req.body, "缺少或无效的聊天请求参数");
    const conversationHeaders = readConversationHeaders(name => req.get(name));
    const modelId = body.model;
    const requestId = normalizeRequestId(req, body.request_id ?? body.requestId);
    const requestHash = computeRequestHash(req, modelId, body as Record<string, unknown>);
    const usesCompletionTokensAlias = body.max_completion_tokens !== undefined;
    const requestedMaxTokens = usesCompletionTokensAlias ? body.max_completion_tokens : body.max_tokens;

    let contextBudget = 32768;
    let contextDeclared = false;
    let resolvedSiteTarget: Awaited<ReturnType<typeof resolveSiteTarget>> | undefined;
    if (claims.tenant === "coda") {
      const price = await billing.getModelPrice(modelId);
      assertPriceEndpointSupported(price, "openai");
      const declaredCtx = Number(price?.specs?.contextWindow ?? price?.specs?.context_window ?? price?.specs?.maxInputTokens ?? 0);
      if (Number.isFinite(declaredCtx) && declaredCtx > 0) {
        contextBudget = Math.min(maxSafeInt32, Math.ceil(declaredCtx));
        contextDeclared = true;
      } else if (price?.defaultMaxTokens) {
        contextBudget = Math.min(maxSafeInt32, Math.max(32768, price.defaultMaxTokens * 4));
      }
    } else {
      resolvedSiteTarget = await resolveSiteTarget(claims, modelId);
      assertMetadataEndpointSupported(resolvedSiteTarget.modelMetadata, "openai");
    }
    const estimatedInput = estimatePromptTokens(body as Record<string, unknown>, contextBudget, contextDeclared);
    const isStream = body.stream === true;
    const rawEffort = typeof (body as Record<string, unknown>).reasoning_effort === "string"
      ? String((body as Record<string, unknown>).reasoning_effort).trim().slice(0, 32)
      : "";

    const hold = await billing.holdForRequest({
      userId: claims.sub,
      tenant: claims.tenant,
      requestId,
      requestHash,
      modelId,
      mediaType: "text",
      allowedBillingModes: ["tokens", "perCall"],
      estimatedInputTokens: estimatedInput,
      maxTokens: requestedMaxTokens,
      count: 1,
      telemetry: {
        stream: isStream,
        requestPath: "/v1/chat/completions",
        ...(rawEffort ? { reasoningEffort: rawEffort } : {}),
      },
    });
    if (hold.duplicate) {
      respondDuplicateUsage(res, hold.usage, isStream);
      return;
    }

    const upstreamBody: Record<string, unknown> = Object.fromEntries(
      Object.entries(body).filter(([key, value]) => chatForwardKeys.has(key) && value !== undefined),
    );
    upstreamBody.model = modelId;
    upstreamBody.n = 1;
    if (isStream) {
      upstreamBody.stream = true;
      upstreamBody.stream_options = { include_usage: true };
    }
    upstreamBody[usesCompletionTokensAlias ? "max_completion_tokens" : "max_tokens"] = hold.effectiveMaxTokens;

    let dispatched: Awaited<ReturnType<typeof dispatchUpstream>>;
    try {
      dispatched = await dispatchUpstream({
        claims,
        modelId,
        endpoint: "openai",
        path: "/v1/chat/completions",
        extraHeaders: withConversationFallback(conversationHeaders, requestId),
        method: "POST",
        body: upstreamBody,
        timeoutMs: isStream ? 600_000 : 120_000,
        ...(isStream ? { headersTimeoutMs: 120_000, bodyIdleTimeoutMs: 120_000 } : {}),
        maxResponseBytes: isStream ? 16 * 1024 * 1024 : 2 * 1024 * 1024,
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
      if (notAccepted) res.set("X-Coda-Retry-Safe", "true");
      throw error;
    }

    const { response, channelId, startedAt, telemetry: dispatchTelemetry } = dispatched;
    const elapsedMs = () => Math.max(1, Math.round(performance.now() - startedAt));
    if (!response.ok) {
      const rejection = await readUpstreamRejection(response);
      const rejected = rejection.noCharge === true && response.status !== 409 && rejection.code !== "idempotency_key_reused";
      console.warn("同步请求被上游拒绝", { requestId, channelId, modelId, tenant: claims.tenant, ...rejection });
      const failTelemetry = { ...dispatchTelemetry, durationMs: elapsedMs() };
      await (rejected
        ? billing.settleRequest({ userId: claims.sub, requestId, state: "failed", channelId, telemetry: failTelemetry })
        : settleSyncUnknown(claims, requestId, channelId, "sync_upstream_5xx", failTelemetry));
      if (rejected && rejection.reasoningRejected) {
        throw Object.assign(new Error("所选思考档位被上游拒绝"), { status: 400, code: "unsupported_reasoning_effort", noCharge: true });
      }
      if (rejected && isUpstreamEndpointUnsupported(response.status, rejection)) {
        throw Object.assign(new Error("当前模型不支持该请求协议"), {
          status: response.status >= 400 && response.status < 500 ? response.status : 400,
          code: "endpoint_not_supported",
          noCharge: true,
        });
      }
      if (rejected) res.set("X-Coda-Retry-Safe", "true");
      throw upstreamResponseError(response.status, "上游拒绝了本次模型请求", response.headers.get("retry-after"));
    }

    if (isStream) {
      const contentType = (response.headers.get("content-type") ?? "").toLowerCase();
      if (!contentType.includes("text/event-stream") || !response.body) {
        await response.body?.cancel().catch(() => {});
        await settleSyncUnknown(claims, requestId, channelId, "sync_stream_incomplete", { ...dispatchTelemetry, durationMs: elapsedMs() });
        throw Object.assign(new Error("上游未返回有效的事件流响应"), { status: 502 });
      }

      res.set({
        "Content-Type": "text/event-stream; charset=utf-8",
        "Cache-Control": "no-store",
        Connection: "keep-alive",
      });

      const reader = response.body.getReader();
      const decoder = new TextDecoder();
      const maxBytes = 16 * 1024 * 1024;
      let totalBytes = 0;
      let buffer = "";
      let sawDone = false;
      let sawFinishReason = false;
      let sawValidUsage = false;
      let promptTokens: number | undefined;
      let cacheUsage: ReturnType<typeof readCacheUsage> = {};
      let completionTokens: number | undefined;
      let firstTokenMs: number | undefined;
      const abortSignal = requestConcurrencySignal(res);
      let clientClosed = abortSignal?.aborted === true;

      // 客户端断开只停止下行写入；继续在上游超时与大小上限内读取权威用量，结算后才释放槽位。
      const onClientClose = () => { clientClosed = true; };
      abortSignal?.addEventListener("abort", onClientClose, { once: true });
      res.on("close", onClientClose);
      res.on("error", onClientClose);

      const writeChunkBounded = async (chunk: string) => {
        if (clientClosed || res.writableEnded || res.destroyed) {
          clientClosed = true;
          return;
        }
        if (res.write(chunk)) return;
        await new Promise<void>(resolve => {
          const timer = setTimeout(() => {
            cleanup();
            clientClosed = true;
            res.destroy();
            resolve();
          }, 15000);
          const onDrain = () => {
            cleanup();
            resolve();
          };
          const onAbort = () => {
            cleanup();
            clientClosed = true;
            resolve();
          };
          const cleanup = () => {
            clearTimeout(timer);
            res.off("drain", onDrain);
            res.off("close", onAbort);
            res.off("error", onAbort);
          };
          res.on("drain", onDrain);
          res.on("close", onAbort);
          res.on("error", onAbort);
        });
      };

      const processFrame = async (rawFrame: string) => {
        const trimmedFrame = rawFrame.trim();
        if (!trimmedFrame) return;
        const lines = rawFrame.split(/\r\n|\r|\n/);
        const dataLines: string[] = [];
        for (const line of lines) {
          if (line.startsWith("data:")) {
            const content = line.slice(5);
            dataLines.push(content.startsWith(" ") ? content.slice(1) : content);
          }
        }
        if (dataLines.length === 0) {
          if (!sawDone) await writeChunkBounded(`${rawFrame}\n\n`);
          return;
        }
        const payload = dataLines.join("\n").trim();
        if (payload === "[DONE]") {
          sawDone = true;
          return;
        }
        let chunk: {
          error?: unknown;
          usage?: { prompt_tokens?: unknown; completion_tokens?: unknown } | null;
          choices?: { finish_reason?: unknown }[];
        };
        try {
          chunk = JSON.parse(payload) as typeof chunk;
        } catch {
          throw Object.assign(new Error("上游流式数据帧格式无效"), { status: 502 });
        }
        if (!chunk || typeof chunk !== "object" || chunk.error) {
          throw Object.assign(new Error("上游流式响应返回错误"), { status: 502 });
        }
        if (Array.isArray(chunk.choices) && chunk.choices.length > 0 && firstTokenMs === undefined) {
          firstTokenMs = elapsedMs();
        }
        if (Array.isArray(chunk.choices)) {
          for (const choice of chunk.choices) {
            if (choice?.finish_reason !== undefined && choice.finish_reason !== null) {
              if (!["stop", "length", "tool_calls", "function_call"].includes(String(choice.finish_reason))) {
                throw Object.assign(new Error("上游流式生成异常中断"), { status: 502 });
              }
              sawFinishReason = true;
            }
          }
        }
        if (chunk.usage !== undefined && chunk.usage !== null) {
          if (
            typeof chunk.usage !== "object" ||
            !isValidTokenCount(chunk.usage.prompt_tokens) ||
            !isValidTokenCount(chunk.usage.completion_tokens)
          ) {
            throw Object.assign(new Error("上游流式响应返回的用量数据无效"), { status: 502 });
          }
          promptTokens = chunk.usage.prompt_tokens;
          completionTokens = chunk.usage.completion_tokens;
          cacheUsage = readCacheUsage(chunk.usage);
          sawValidUsage = true;
        }
        await writeChunkBounded(`${rawFrame}\n\n`);
      };

      try {
        while (true) {
          const { done, value } = await reader.read();
          if (done) break;
          totalBytes += value.byteLength;
          if (totalBytes > maxBytes) {
            await reader.cancel().catch(() => {});
            throw Object.assign(new Error("上游流式响应超出大小限制"), { status: 502 });
          }
          buffer += decoder.decode(value, { stream: true });
          let boundary = /\r\n\r\n|\n\n|\r\r/.exec(buffer);
          while (boundary) {
            const frame = buffer.slice(0, boundary.index);
            buffer = buffer.slice(boundary.index + boundary[0].length);
            await processFrame(frame);
            boundary = /\r\n\r\n|\n\n|\r\r/.exec(buffer);
          }
        }
        buffer += decoder.decode();
        if (buffer.trim().length > 0) throw Object.assign(new Error("上游事件流末帧不完整"), { status: 502 });

        if (!sawDone || !sawFinishReason || (claims.tenant === "coda" && !sawValidUsage)) {
          throw Object.assign(new Error("上游流式响应未完整结束或缺少权威用量"), { status: 502 });
        }

        await billing.settleRequest({
          userId: claims.sub,
          requestId,
          state: "succeeded",
          ...(sawValidUsage ? { inputTokens: promptTokens, outputTokens: completionTokens, ...cacheUsage } : {}),
          channelId,
          telemetry: {
            ...dispatchTelemetry,
            ...(firstTokenMs !== undefined ? { firstTokenMs } : {}),
            durationMs: elapsedMs(),
          },
          receipt: {
            object: "chat.completion.stream.summary",
            model: modelId,
            stream: true,
            status: "succeeded",
            clientDisconnected: clientClosed,
            ...(sawValidUsage ? { usage: { prompt_tokens: promptTokens, completion_tokens: completionTokens, total_tokens: (promptTokens ?? 0) + (completionTokens ?? 0) } } : {}),
          },
        });
        await writeChunkBounded("data: [DONE]\n\n");
        if (!clientClosed && !res.writableEnded && !res.destroyed) res.end();
        return;
      } catch (err) {
        await reader.cancel().catch(() => {});
        await settleSyncUnknown(claims, requestId, channelId, "sync_stream_incomplete", {
          ...dispatchTelemetry,
          ...(firstTokenMs !== undefined ? { firstTokenMs } : {}),
          durationMs: elapsedMs(),
        });
        if (!res.headersSent) throw err;
        if (!clientClosed && !res.writableEnded && !res.destroyed) res.end();
        return;
      } finally {
        abortSignal?.removeEventListener("abort", onClientClose);
        res.off("close", onClientClose);
        res.off("error", onClientClose);
      }
    }

    try {
      const text = await readResponseTextLimited(response, 2 * 1024 * 1024);
      const parsed = JSON.parse(text) as {
        error?: unknown;
        usage?: { prompt_tokens?: unknown; completion_tokens?: unknown };
        choices?: { finish_reason?: unknown; message?: { content?: unknown } }[];
      };
      if (!parsed || typeof parsed !== "object" || parsed.error || !Array.isArray(parsed.choices) || parsed.choices.length === 0) {
        throw Object.assign(new Error("上游响应格式无效"), { status: 502 });
      }
      const hasValidFinish = parsed.choices.some(
        c => ["stop", "length", "tool_calls", "function_call"].includes(String(c?.finish_reason)),
      );
      if (!hasValidFinish) {
        throw Object.assign(new Error("上游响应未正常完成"), { status: 502 });
      }
      const hasValidUsage = isValidTokenCount(parsed.usage?.prompt_tokens) && isValidTokenCount(parsed.usage?.completion_tokens);
      if (claims.tenant === "coda" && !hasValidUsage) {
        throw Object.assign(new Error("上游响应缺少有效的权威 token 用量"), { status: 502 });
      }
      if (parsed.usage !== undefined && parsed.usage !== null && !hasValidUsage) {
        throw Object.assign(new Error("上游响应 token 用量无效"), { status: 502 });
      }
      const safeReceipt = sanitizeChatCompletionReceipt(parsed as Record<string, unknown>);
      await billing.settleRequest({
        userId: claims.sub,
        requestId,
        state: "succeeded",
        ...(hasValidUsage
          ? { inputTokens: parsed.usage!.prompt_tokens as number, outputTokens: parsed.usage!.completion_tokens as number, ...readCacheUsage(parsed.usage) }
          : {}),
        channelId,
        telemetry: { ...dispatchTelemetry, durationMs: elapsedMs() },
        receipt: safeReceipt,
      });
      res.json(safeReceipt);
    } catch (error) {
      await settleSyncUnknown(claims, requestId, channelId, "sync_response_invalid", { ...dispatchTelemetry, durationMs: elapsedMs() });
      if ((error as { status?: number })?.status) throw error;
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502 });
    }
  }

  async function handleResponses(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const body = parseBodyOrThrow(responsesBodySchema, req.body, "缺少或无效的 Responses 请求参数");
    const conversationHeaders = readConversationHeaders(name => req.get(name));
    assertSafeResponsesBody(body as Record<string, unknown>);
    const modelId = body.model;
    const requestId = normalizeRequestId(req, body.request_id ?? body.requestId);
    const requestHash = computeRequestHash(req, modelId, body as Record<string, unknown>);

    let contextBudget = 32768;
    let contextDeclared = false;
    let requestedMaxTokens = body.max_output_tokens;
    let resolvedSiteTarget: Awaited<ReturnType<typeof resolveSiteTarget>> | undefined;
    if (claims.tenant === "coda") {
      const price = await billing.getModelPrice(modelId);
      assertPriceEndpointSupported(price, "openai-response");
      if (price && price.defaultMaxTokens * 4 < 16) {
        throw Object.assign(new Error("当前模型输出上限不足以支持 Responses 协议"), {
          status: 400,
          code: "endpoint_not_supported",
          noCharge: true,
        });
      }
      if (requestedMaxTokens === undefined && price && price.defaultMaxTokens < 16) {
        requestedMaxTokens = 16;
      }
      const declaredCtx = Number(price?.specs?.contextWindow ?? price?.specs?.context_window ?? price?.specs?.maxInputTokens ?? 0);
      if (Number.isFinite(declaredCtx) && declaredCtx > 0) {
        contextBudget = Math.min(maxSafeInt32, Math.ceil(declaredCtx));
        contextDeclared = true;
      } else if (price?.defaultMaxTokens) {
        contextBudget = Math.min(maxSafeInt32, Math.max(32768, price.defaultMaxTokens * 4));
      }
    } else {
      resolvedSiteTarget = await resolveSiteTarget(claims, modelId);
      assertMetadataEndpointSupported(resolvedSiteTarget.modelMetadata, "openai-response");
    }

    const estimatedInput = estimatePromptTokens(body as Record<string, unknown>, contextBudget, contextDeclared);
    const isStream = body.stream === true;
    const reasoningObj = body.reasoning && typeof body.reasoning === "object" && !Array.isArray(body.reasoning)
      ? (body.reasoning as { effort?: unknown })
      : undefined;
    const rawEffort = typeof reasoningObj?.effort === "string" ? reasoningObj.effort.trim().slice(0, 32) : "";

    const hold = await billing.holdForRequest({
      userId: claims.sub,
      tenant: claims.tenant,
      requestId,
      requestHash,
      modelId,
      mediaType: "text",
      allowedBillingModes: ["tokens", "perCall"],
      estimatedInputTokens: estimatedInput,
      maxTokens: requestedMaxTokens,
      count: 1,
      telemetry: {
        stream: isStream,
        requestPath: "/v1/responses",
        ...(rawEffort ? { reasoningEffort: rawEffort } : {}),
      },
    });
    if (hold.duplicate) {
      respondDuplicateUsage(res, hold.usage, isStream);
      return;
    }
    if (hold.effectiveMaxTokens < 16) {
      await billing.settleRequest({ userId: claims.sub, requestId, state: "failed" });
      throw Object.assign(new Error("当前模型输出上限不足以支持 Responses 协议"), {
        status: 400,
        code: "endpoint_not_supported",
        noCharge: true,
      });
    }

    const upstreamBody: Record<string, unknown> = Object.fromEntries(
      Object.entries(body).filter(([key, value]) => responsesForwardKeys.has(key) && value !== undefined),
    );
    upstreamBody.model = modelId;
    upstreamBody.store = false;
    upstreamBody.stream = isStream;
    upstreamBody.max_output_tokens = hold.effectiveMaxTokens;
    const trackingHeaders = withConversationFallback(conversationHeaders, requestId);
    // 客户端未带 prompt_cache_key 时按会话 ID 补齐：上游据此固定缓存路由，也满足要求会话跟踪的上游。
    if (typeof upstreamBody.prompt_cache_key !== "string" || !upstreamBody.prompt_cache_key.trim()) {
      const trackingId = conversationTrackingId(trackingHeaders);
      if (trackingId) upstreamBody.prompt_cache_key = promptCacheKeyFor(trackingId);
    }

    let dispatched: Awaited<ReturnType<typeof dispatchUpstream>>;
    try {
      dispatched = await dispatchUpstream({
        claims,
        modelId,
        endpoint: "openai-response",
        path: "/v1/responses",
        extraHeaders: trackingHeaders,
        method: "POST",
        body: upstreamBody,
        timeoutMs: isStream ? 600_000 : 120_000,
        ...(isStream ? { headersTimeoutMs: 360_000, bodyIdleTimeoutMs: 120_000 } : {}),
        maxResponseBytes: isStream ? 16 * 1024 * 1024 : 2 * 1024 * 1024,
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
      if (notAccepted) res.set("X-Coda-Retry-Safe", "true");
      throw error;
    }

    const { response, channelId, startedAt, telemetry: dispatchTelemetry } = dispatched;
    const elapsedMs = () => Math.max(1, Math.round(performance.now() - startedAt));
    if (!response.ok) {
      const rejection = await readUpstreamRejection(response);
      const rejected = rejection.noCharge === true && response.status !== 409 && rejection.code !== "idempotency_key_reused";
      console.warn("Responses 同步请求被上游拒绝", { requestId, channelId, modelId, tenant: claims.tenant, ...rejection });
      const failTelemetry = { ...dispatchTelemetry, durationMs: elapsedMs() };
      await (rejected
        ? billing.settleRequest({ userId: claims.sub, requestId, state: "failed", channelId, telemetry: failTelemetry })
        : settleSyncUnknown(claims, requestId, channelId, "sync_upstream_5xx", failTelemetry));
      if (rejected && rejection.reasoningRejected) {
        throw Object.assign(new Error("所选思考档位被上游拒绝"), { status: 400, code: "unsupported_reasoning_effort", noCharge: true });
      }
      if (rejected && isUpstreamEndpointUnsupported(response.status, rejection)) {
        throw Object.assign(new Error("当前模型不支持该请求协议"), {
          status: response.status >= 400 && response.status < 500 ? response.status : 400,
          code: "endpoint_not_supported",
          noCharge: true,
        });
      }
      if (rejected) res.set("X-Coda-Retry-Safe", "true");
      throw upstreamResponseError(response.status, "上游拒绝了本次模型请求", response.headers.get("retry-after"));
    }

    if (isStream) {
      const contentType = (response.headers.get("content-type") ?? "").toLowerCase();
      if (!contentType.includes("text/event-stream") || !response.body) {
        await response.body?.cancel().catch(() => {});
        await settleSyncUnknown(claims, requestId, channelId, "sync_stream_incomplete", { ...dispatchTelemetry, durationMs: elapsedMs() });
        throw Object.assign(new Error("上游未返回有效的事件流响应"), { status: 502 });
      }

      res.set({
        "Content-Type": "text/event-stream; charset=utf-8",
        "Cache-Control": "no-store",
        Connection: "keep-alive",
      });

      const reader = response.body.getReader();
      const decoder = new TextDecoder();
      const maxBytes = 16 * 1024 * 1024;
      let totalBytes = 0;
      let buffer = "";
      let sawTerminalCompleted = false;
      let sawValidUsage = false;
      let inputTokens: number | undefined;
      let outputTokens: number | undefined;
      let cacheUsage: ReturnType<typeof readCacheUsage> = {};
      let firstTokenMs: number | undefined;
      const deferredTerminalFrames: string[] = [];
      const abortSignal = requestConcurrencySignal(res);
      let clientClosed = abortSignal?.aborted === true;

      const onClientClose = () => { clientClosed = true; };
      abortSignal?.addEventListener("abort", onClientClose, { once: true });
      res.on("close", onClientClose);
      res.on("error", onClientClose);

      const writeChunkBounded = async (chunk: string) => {
        if (clientClosed || res.writableEnded || res.destroyed) {
          clientClosed = true;
          return;
        }
        if (res.write(chunk)) return;
        await new Promise<void>(resolve => {
          const timer = setTimeout(() => {
            cleanup();
            clientClosed = true;
            res.destroy();
            resolve();
          }, 15000);
          const onDrain = () => {
            cleanup();
            resolve();
          };
          const onAbort = () => {
            cleanup();
            clientClosed = true;
            resolve();
          };
          const cleanup = () => {
            clearTimeout(timer);
            res.off("drain", onDrain);
            res.off("close", onAbort);
            res.off("error", onAbort);
          };
          res.on("drain", onDrain);
          res.on("close", onAbort);
          res.on("error", onAbort);
        });
      };

      const processFrame = async (rawFrame: string) => {
        const trimmedFrame = rawFrame.trim();
        if (!trimmedFrame) return;
        const lines = rawFrame.split(/\r\n|\r|\n/);
        let eventName = "";
        const dataLines: string[] = [];
        for (const line of lines) {
          if (line.startsWith("event:")) {
            eventName = line.slice(6).trim();
          } else if (line.startsWith("data:")) {
            const content = line.slice(5);
            dataLines.push(content.startsWith(" ") ? content.slice(1) : content);
          }
        }
        if (dataLines.length === 0) {
          if (!sawTerminalCompleted) await writeChunkBounded(`${rawFrame}\n\n`);
          return;
        }
        const payload = dataLines.join("\n").trim();
        if (payload === "[DONE]") {
          deferredTerminalFrames.push(`${rawFrame}\n\n`);
          return;
        }
        let parsedEvent: Record<string, unknown>;
        try {
          parsedEvent = JSON.parse(payload) as Record<string, unknown>;
        } catch {
          throw Object.assign(new Error("上游 Responses 流式数据帧格式无效"), { status: 502 });
        }
        if (!parsedEvent || typeof parsedEvent !== "object" || Array.isArray(parsedEvent)) {
          throw Object.assign(new Error("上游 Responses 流式事件无效"), { status: 502 });
        }
        const type = typeof parsedEvent.type === "string" ? parsedEvent.type : eventName;
        if (type === "error" || type === "response.failed" || parsedEvent.error) {
          throw Object.assign(new Error("上游 Responses 流式响应返回错误"), { status: 502 });
        }
        if (
          firstTokenMs === undefined &&
          (type === "response.output_text.delta" ||
            type === "response.reasoning_summary_text.delta" ||
            type === "response.reasoning_text.delta" ||
            type === "response.function_call_arguments.delta" ||
            type === "response.output_item.added")
        ) {
          firstTokenMs = elapsedMs();
        }
        if (type === "response.completed" || type === "response.incomplete") {
          if (!parsedEvent.response || typeof parsedEvent.response !== "object" || Array.isArray(parsedEvent.response)) {
            throw Object.assign(new Error("上游 Responses 终态事件缺少 response 对象"), { status: 502 });
          }
          const respObj = parsedEvent.response as Record<string, unknown>;
          const respStatus = typeof respObj.status === "string" ? respObj.status : "";
          if (type === "response.completed" && respStatus !== "completed") {
            throw Object.assign(new Error("上游 Responses 完成事件状态不一致"), { status: 502 });
          }
          if (type === "response.incomplete") {
            const reason = respObj.incomplete_details && typeof respObj.incomplete_details === "object"
              ? (respObj.incomplete_details as { reason?: unknown }).reason
              : undefined;
            if (respStatus !== "incomplete" || reason !== "max_output_tokens") {
              throw Object.assign(new Error("上游 Responses 流式响应异常截断"), { status: 502 });
            }
          }
          const rawUsage = respObj.usage;
          if (rawUsage !== undefined && rawUsage !== null) {
            const usageObj = rawUsage as { input_tokens?: unknown; output_tokens?: unknown };
            if (typeof rawUsage !== "object" || !isValidTokenCount(usageObj.input_tokens) || !isValidTokenCount(usageObj.output_tokens)) {
              throw Object.assign(new Error("上游 Responses 流式响应返回的用量数据无效"), { status: 502 });
            }
            inputTokens = usageObj.input_tokens;
            outputTokens = usageObj.output_tokens;
            cacheUsage = readCacheUsage(rawUsage);
            sawValidUsage = true;
          }
          sawTerminalCompleted = true;
          deferredTerminalFrames.push(`${rawFrame}\n\n`);
          return;
        }
        if (sawTerminalCompleted) {
          deferredTerminalFrames.push(`${rawFrame}\n\n`);
          return;
        }
        await writeChunkBounded(`${rawFrame}\n\n`);
      };

      try {
        while (true) {
          const { done, value } = await reader.read();
          if (done) break;
          totalBytes += value.byteLength;
          if (totalBytes > maxBytes) {
            await reader.cancel().catch(() => {});
            throw Object.assign(new Error("上游流式响应超出大小限制"), { status: 502 });
          }
          buffer += decoder.decode(value, { stream: true });
          let boundary = /\r\n\r\n|\n\n|\r\r/.exec(buffer);
          while (boundary) {
            const frame = buffer.slice(0, boundary.index);
            buffer = buffer.slice(boundary.index + boundary[0].length);
            await processFrame(frame);
            boundary = /\r\n\r\n|\n\n|\r\r/.exec(buffer);
          }
        }
        buffer += decoder.decode();
        if (buffer.trim().length > 0) throw Object.assign(new Error("上游事件流末帧不完整"), { status: 502 });

        if (!sawTerminalCompleted || (claims.tenant === "coda" && !sawValidUsage)) {
          throw Object.assign(new Error("上游 Responses 流式响应未完整结束或缺少权威用量"), { status: 502 });
        }

        await billing.settleRequest({
          userId: claims.sub,
          requestId,
          state: "succeeded",
          ...(sawValidUsage ? { inputTokens, outputTokens, ...cacheUsage } : {}),
          channelId,
          telemetry: {
            ...dispatchTelemetry,
            ...(firstTokenMs !== undefined ? { firstTokenMs } : {}),
            durationMs: elapsedMs(),
          },
          receipt: {
            object: "response.stream.summary",
            model: modelId,
            stream: true,
            status: "succeeded",
            clientDisconnected: clientClosed,
            ...(sawValidUsage ? { usage: { input_tokens: inputTokens, output_tokens: outputTokens, total_tokens: (inputTokens ?? 0) + (outputTokens ?? 0) } } : {}),
          },
        });
        for (const frame of deferredTerminalFrames) {
          await writeChunkBounded(frame);
        }
        if (!clientClosed && !res.writableEnded && !res.destroyed) res.end();
        return;
      } catch (err) {
        await reader.cancel().catch(() => {});
        await settleSyncUnknown(claims, requestId, channelId, "sync_stream_incomplete", {
          ...dispatchTelemetry,
          ...(firstTokenMs !== undefined ? { firstTokenMs } : {}),
          durationMs: elapsedMs(),
        });
        if (!res.headersSent) throw err;
        if (!clientClosed && !res.writableEnded && !res.destroyed) res.end();
        return;
      } finally {
        abortSignal?.removeEventListener("abort", onClientClose);
        res.off("close", onClientClose);
        res.off("error", onClientClose);
      }
    }

    try {
      const text = await readResponseTextLimited(response, 2 * 1024 * 1024);
      const parsed = JSON.parse(text) as {
        error?: unknown;
        status?: unknown;
        incomplete_details?: { reason?: unknown } | null;
        output?: unknown[];
        usage?: { input_tokens?: unknown; output_tokens?: unknown } | null;
      };
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed) || parsed.error || !Array.isArray(parsed.output)) {
        throw Object.assign(new Error("上游 Responses 响应格式无效"), { status: 502 });
      }
      const respStatus = typeof parsed.status === "string" ? parsed.status : "";
      const validIncomplete = respStatus === "incomplete" && parsed.incomplete_details?.reason === "max_output_tokens";
      if (respStatus !== "completed" && !validIncomplete) {
        throw Object.assign(new Error("上游 Responses 响应未正常完成"), { status: 502 });
      }
      const hasValidUsage = isValidTokenCount(parsed.usage?.input_tokens) && isValidTokenCount(parsed.usage?.output_tokens);
      if (claims.tenant === "coda" && !hasValidUsage) {
        throw Object.assign(new Error("上游 Responses 响应缺少有效的权威 token 用量"), { status: 502 });
      }
      if (parsed.usage !== undefined && parsed.usage !== null && !hasValidUsage) {
        throw Object.assign(new Error("上游 Responses 响应 token 用量无效"), { status: 502 });
      }
      const safeReceipt = sanitizeResponsesReceipt(parsed as Record<string, unknown>);
      await billing.settleRequest({
        userId: claims.sub,
        requestId,
        state: "succeeded",
        ...(hasValidUsage
          ? { inputTokens: parsed.usage!.input_tokens as number, outputTokens: parsed.usage!.output_tokens as number, ...readCacheUsage(parsed.usage) }
          : {}),
        channelId,
        telemetry: { ...dispatchTelemetry, durationMs: elapsedMs() },
        receipt: safeReceipt,
      });
      res.json(safeReceipt);
    } catch (error) {
      await settleSyncUnknown(claims, requestId, channelId, "sync_response_invalid", { ...dispatchTelemetry, durationMs: elapsedMs() });
      if ((error as { status?: number })?.status) throw error;
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502 });
    }
  }

  return {
    handleChatCompletions,
    handleResponses,
  };
}

export type GatewayText = ReturnType<typeof createText>;
