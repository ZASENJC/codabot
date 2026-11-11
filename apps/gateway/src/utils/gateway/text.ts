import type { Request, Response as ExpressResponse } from "express";
import { readResponseTextLimited } from "@coda/identity/oidc";
import { isValidTokenCount } from "@coda/billing";
import { requestConcurrencySignal } from "@coda/server-kit/rateLimit";
import { chatCompletionBodySchema, chatForwardKeys, maxSafeInt32, readCacheUsage } from "./schemas";
import { computeRequestHash, estimatePromptTokens, normalizeRequestId, parseBodyOrThrow, readUpstreamRejection, sanitizeChatCompletionReceipt, upstreamResponseError } from "./helpers";
import type { GatewayContext } from "./context";
import type { GatewayAuth } from "./auth";
import type { GatewayUpstream } from "./upstream";

// 文本：/v1/chat/completions 的预扣、转发（含流式）与结算。
export function createText(ctx: GatewayContext, { authenticateRequest, settleSyncUnknown, dispatchUpstream, respondDuplicateUsage }: GatewayAuth & GatewayUpstream) {
  const { billing } = ctx;

  async function handleChatCompletions(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const body = parseBodyOrThrow(chatCompletionBodySchema, req.body, "缺少或无效的聊天请求参数");
    const modelId = body.model;
    const requestId = normalizeRequestId(req, body.request_id ?? body.requestId);
    const requestHash = computeRequestHash(req, modelId, body as Record<string, unknown>);
    const usesCompletionTokensAlias = body.max_completion_tokens !== undefined;
    const requestedMaxTokens = usesCompletionTokensAlias ? body.max_completion_tokens : body.max_tokens;

    let contextBudget = 32768;
    let contextDeclared = false;
    if (claims.tenant === "coda") {
      const price = await billing.getModelPrice(modelId);
      const declaredCtx = Number(price?.specs?.contextWindow ?? price?.specs?.context_window ?? price?.specs?.maxInputTokens ?? 0);
      if (Number.isFinite(declaredCtx) && declaredCtx > 0) {
        contextBudget = Math.min(maxSafeInt32, Math.ceil(declaredCtx));
        contextDeclared = true;
      } else if (price?.defaultMaxTokens) {
        contextBudget = Math.min(maxSafeInt32, Math.max(32768, price.defaultMaxTokens * 4));
      }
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
      respondDuplicateUsage(res, hold.usage);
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
        path: "/v1/chat/completions",
        method: "POST",
        body: upstreamBody,
        timeoutMs: 120000,
        maxResponseBytes: isStream ? 16 * 1024 * 1024 : 2 * 1024 * 1024,
        requestId,
        usageId: hold.usageId,
        priceSnapshot: hold.priceSnapshot,
      });
    } catch (error) {
      const notAccepted = (error as { upstreamNotAccepted?: boolean })?.upstreamNotAccepted === true;
      await (notAccepted
        ? billing.settleRequest({ userId: claims.sub, requestId, state: "failed" })
        : settleSyncUnknown(claims, requestId, null, "sync_dispatch_unknown"));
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

      // 客户端断开后立即取消上游读取；槽位仍由处理生命周期持有，结算在下方完成后再释放。
      const onClientClose = () => {
        if (clientClosed) return;
        clientClosed = true;
        void reader.cancel().catch(() => {});
      };
      if (clientClosed) void reader.cancel().catch(() => {});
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
          if (clientClosed) break;
          const { done, value } = await reader.read();
          if (done || clientClosed) break;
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

  return {
    handleChatCompletions,
  };
}

export type GatewayText = ReturnType<typeof createText>;
