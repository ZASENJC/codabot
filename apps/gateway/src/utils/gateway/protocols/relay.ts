import type { Request, Response as ExpressResponse } from "express";
import { readResponseTextLimited, type OidcAccessTokenClaims } from "@coda/identity/oidc";
import type { EndpointType } from "@coda/identity/types";
import { isValidTokenCount } from "@coda/billing";
import { requestConcurrencySignal } from "@coda/server-kit/rateLimit";
import type { GatewayContext } from "../context";
import type { GatewayAuth } from "../auth";
import type { GatewayUpstream } from "../upstream";
import type { HoldRequestInput } from "../host";
import { isUpstreamEndpointUnsupported, readUpstreamRejection, upstreamResponseError } from "../helpers";
import { maxSafeInt32 } from "../schemas";

// 新协议适配器共用的同步转发：预扣 → 派发 → 拒绝处理 → 原样透传（SSE 或一次性响应）→ 按协议用量结算。
// 现有 Chat / Responses 处理器保持原实现，不经这里。

export type TokenUsage = {
  inputTokens: number;
  outputTokens: number;
  cachedTokens?: number;
  cacheCreationTokens?: number;
  cacheCreation1hTokens?: number;
};

// 逐帧跟踪上游事件流：遇到上游错误帧抛 502；completed 置位后的帧（含置位帧本身）延后到结算完成再下发。
export interface StreamTracker {
  onFrame(event: string, data: string): void;
  readonly completed: boolean;
  readonly sawOutput: boolean;
  readonly usage: TokenUsage | undefined;
}

export type RelayResult = { usage?: TokenUsage; receipt: Record<string, unknown>; contentType: string };

export type RelayInput = {
  req: Request;
  res: ExpressResponse;
  claims: OidcAccessTokenClaims;
  endpoint: EndpointType;
  modelId: string;
  requestId: string;
  requestHash: string;
  hold: Pick<HoldRequestInput, "mediaType" | "allowedBillingModes" | "estimatedInputTokens" | "maxTokens">;
  requestPath: string;
  path: string;
  pathFor?: (upstreamModelId: string) => string;
  stream: boolean;
  body?: (effectiveMaxTokens: number) => Record<string, unknown>;
  rawBody?: (upstreamModelId: string) => { bytes: Uint8Array; contentType: string };
  extraHeaders?: Record<string, string>;
  resolvedSiteTarget?: Awaited<ReturnType<GatewayAuth["resolveSiteTarget"]>>;
  maxResponseBytes: number;
  timeoutMs?: number;
  tracker?: () => StreamTracker;
  // 一次性响应：校验并读取用量，格式不符时抛 502。
  readResult?: (text: string, contentType: string) => RelayResult;
  // 上游不返回用量的端点（coda 租户）按本地估算结算，回执标注 usageEstimated。
  estimateUsage?: () => TokenUsage;
  label: string;
};

const streamMaxBytes = 16 * 1024 * 1024;

export function sseFrameData(rawFrame: string): { event: string; data: string } | undefined {
  let event = "";
  const dataLines: string[] = [];
  for (const line of rawFrame.split(/\r\n|\r|\n/)) {
    if (line.startsWith("event:")) event = line.slice(6).trim();
    else if (line.startsWith("data:")) {
      const content = line.slice(5);
      dataLines.push(content.startsWith(" ") ? content.slice(1) : content);
    }
  }
  return dataLines.length ? { event, data: dataLines.join("\n").trim() } : undefined;
}

export function parseJsonObject(text: string, message: string): Record<string, unknown> {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    throw Object.assign(new Error(message), { status: 502 });
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) throw Object.assign(new Error(message), { status: 502 });
  return parsed as Record<string, unknown>;
}

export function tokenCount(value: unknown): number | undefined {
  return isValidTokenCount(value) ? value : undefined;
}

// 用量快速估算（约 3 字节一个 token）：只用于上游不返回用量时的 coda 结算与 count_tokens 本地估算，不用于预扣。
export function approximateTokens(value: unknown): number {
  return Math.min(maxSafeInt32, Math.max(1, Math.ceil(Buffer.byteLength(JSON.stringify(value ?? ""), "utf8") / 3)));
}

// 客户端断开只停止下行写入，读取与结算照常进行；背压超过 15 秒视为客户端失联。
function createStreamWriter(res: ExpressResponse) {
  const abortSignal = requestConcurrencySignal(res);
  let closed = abortSignal?.aborted === true;
  const onClose = () => { closed = true; };
  abortSignal?.addEventListener("abort", onClose, { once: true });
  res.on("close", onClose);
  res.on("error", onClose);
  return {
    get closed() { return closed; },
    async write(chunk: string) {
      if (closed || res.writableEnded || res.destroyed) {
        closed = true;
        return;
      }
      if (res.write(chunk)) return;
      await new Promise<void>(resolve => {
        const finish = (lost: boolean) => {
          clearTimeout(timer);
          res.off("drain", onDrain);
          res.off("close", onAbort);
          res.off("error", onAbort);
          if (lost) closed = true;
          resolve();
        };
        const onDrain = () => finish(false);
        const onAbort = () => finish(true);
        const timer = setTimeout(() => {
          finish(true);
          res.destroy();
        }, 15000);
        res.on("drain", onDrain);
        res.on("close", onAbort);
        res.on("error", onAbort);
      });
    },
    end() {
      if (!closed && !res.writableEnded && !res.destroyed) res.end();
    },
    dispose() {
      abortSignal?.removeEventListener("abort", onClose);
      res.off("close", onClose);
      res.off("error", onClose);
    },
  };
}

export function createRelay(ctx: GatewayContext, { settleSyncUnknown, dispatchUpstream, precheckEndpoint, respondDuplicateUsage }: GatewayAuth & GatewayUpstream) {
  const { billing } = ctx;

  function usageFields(usage: TokenUsage | undefined) {
    if (!usage) return {};
    return {
      inputTokens: usage.inputTokens,
      outputTokens: usage.outputTokens,
      ...(usage.cachedTokens ? { cachedTokens: usage.cachedTokens } : {}),
      ...(usage.cacheCreationTokens ? { cacheCreationTokens: usage.cacheCreationTokens } : {}),
      ...(usage.cacheCreation1hTokens ? { cacheCreation1hTokens: usage.cacheCreation1hTokens } : {}),
    };
  }

  async function relay(input: RelayInput): Promise<void> {
    const { res, claims, requestId, modelId } = input;
    res.locals.gatewayRequestId = requestId;
    const resolvedSiteTarget = await precheckEndpoint(claims, modelId, input.endpoint, input.resolvedSiteTarget);
    const hold = await billing.holdForRequest({
      userId: claims.sub,
      tenant: claims.tenant,
      requestId,
      requestHash: input.requestHash,
      modelId,
      count: 1,
      ...input.hold,
      telemetry: { stream: input.stream, requestPath: input.requestPath },
    });
    if (hold.duplicate) {
      respondDuplicateUsage(res, hold.usage, input.stream);
      return;
    }

    let dispatched: Awaited<ReturnType<typeof dispatchUpstream>>;
    try {
      dispatched = await dispatchUpstream({
        claims,
        modelId,
        endpoint: input.endpoint,
        path: input.path,
        ...(input.pathFor ? { pathFor: input.pathFor } : {}),
        method: "POST",
        ...(input.body ? { body: input.body(hold.effectiveMaxTokens) } : {}),
        ...(input.rawBody ? { rawBody: input.rawBody } : {}),
        ...(input.extraHeaders ? { extraHeaders: input.extraHeaders } : {}),
        timeoutMs: input.timeoutMs ?? (input.stream ? 600_000 : 120_000),
        ...(input.stream ? { headersTimeoutMs: 120_000, bodyIdleTimeoutMs: 120_000 } : {}),
        maxResponseBytes: input.stream ? streamMaxBytes : input.maxResponseBytes,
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
      console.warn(`${input.label}被上游拒绝`, { requestId, channelId, modelId, tenant: claims.tenant, ...rejection });
      const failTelemetry = { ...dispatchTelemetry, durationMs: elapsedMs() };
      await (rejected
        ? billing.settleRequest({ userId: claims.sub, requestId, state: "failed", channelId, telemetry: failTelemetry })
        : settleSyncUnknown(claims, requestId, channelId, "sync_upstream_5xx", failTelemetry));
      if (rejected && isUpstreamEndpointUnsupported(response.status, rejection)) {
        throw Object.assign(new Error("当前模型不支持该请求端点"), { status: 400, code: "endpoint_not_supported", noCharge: true });
      }
      if (rejected) res.set("X-Coda-Retry-Safe", "true");
      throw upstreamResponseError(response.status, `上游拒绝了本次${input.label}`, response.headers.get("retry-after"));
    }

    // coda 租户只有按 token 计费时需要上游权威用量；按次计费的模型以预扣快照的次数结算。
    const needsUsage = claims.tenant === "coda" && hold.priceSnapshot?.billingMode === "tokens";
    if (input.stream && input.tracker) {
      await relayStream(input, input.tracker(), response, channelId, dispatchTelemetry, elapsedMs, needsUsage);
      return;
    }

    try {
      const text = await readResponseTextLimited(response, input.maxResponseBytes);
      const result = input.readResult!(text, (response.headers.get("content-type") ?? "").toLowerCase());
      const estimated = !result.usage && needsUsage && input.estimateUsage ? input.estimateUsage() : undefined;
      const usage = result.usage ?? estimated;
      if (needsUsage && !usage) {
        throw Object.assign(new Error(`${input.label}的上游响应缺少有效的权威用量`), { status: 502 });
      }
      await billing.settleRequest({
        userId: claims.sub,
        requestId,
        state: "succeeded",
        ...usageFields(usage),
        channelId,
        telemetry: { ...dispatchTelemetry, durationMs: elapsedMs() },
        receipt: { ...result.receipt, ...(estimated ? { usageEstimated: true } : {}) },
      });
      res.status(200).type(result.contentType).send(text);
    } catch (error) {
      await settleSyncUnknown(claims, requestId, channelId, "sync_response_invalid", { ...dispatchTelemetry, durationMs: elapsedMs() });
      if ((error as { status?: number })?.status) throw error;
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502 });
    }
  }

  async function relayStream(
    input: RelayInput,
    tracker: StreamTracker,
    response: Response,
    channelId: string | null,
    dispatchTelemetry: Awaited<ReturnType<typeof dispatchUpstream>>["telemetry"],
    elapsedMs: () => number,
    needsUsage: boolean,
  ): Promise<void> {
    const { res, claims, requestId } = input;
    const contentType = (response.headers.get("content-type") ?? "").toLowerCase();
    if (!contentType.includes("text/event-stream") || !response.body) {
      await response.body?.cancel().catch(() => {});
      await settleSyncUnknown(claims, requestId, channelId, "sync_stream_incomplete", { ...dispatchTelemetry, durationMs: elapsedMs() });
      throw Object.assign(new Error("上游未返回有效的事件流响应"), { status: 502 });
    }
    res.set({ "Content-Type": "text/event-stream; charset=utf-8", "Cache-Control": "no-store", Connection: "keep-alive" });

    const reader = response.body.getReader();
    const decoder = new TextDecoder();
    const writer = createStreamWriter(res);
    const deferred: string[] = [];
    let totalBytes = 0;
    let buffer = "";
    let firstTokenMs: number | undefined;
    const timing = () => ({ ...dispatchTelemetry, ...(firstTokenMs !== undefined ? { firstTokenMs } : {}), durationMs: elapsedMs() });

    const processFrame = async (rawFrame: string) => {
      if (!rawFrame.trim()) return;
      const frame = `${rawFrame}\n\n`;
      const parsed = sseFrameData(rawFrame);
      if (parsed) {
        const wasCompleted = tracker.completed;
        tracker.onFrame(parsed.event, parsed.data);
        if (firstTokenMs === undefined && tracker.sawOutput) firstTokenMs = elapsedMs();
        if (tracker.completed || wasCompleted) {
          deferred.push(frame);
          return;
        }
      } else if (tracker.completed) {
        deferred.push(frame);
        return;
      }
      await writer.write(frame);
    };

    try {
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        totalBytes += value.byteLength;
        if (totalBytes > streamMaxBytes) throw Object.assign(new Error("上游流式响应超出大小限制"), { status: 502 });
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
      // 部分上游（如 Gemini）以单个换行结束最后一帧，末尾残留的完整帧照常处理。
      if (buffer.trim()) await processFrame(buffer);
      if (!tracker.completed || (needsUsage && !tracker.usage)) {
        throw Object.assign(new Error("上游流式响应未完整结束或缺少权威用量"), { status: 502 });
      }
      const usage = tracker.usage;
      await billing.settleRequest({
        userId: claims.sub,
        requestId,
        state: "succeeded",
        ...usageFields(usage),
        channelId,
        telemetry: timing(),
        receipt: {
          object: `${input.endpoint}.stream.summary`,
          model: input.modelId,
          stream: true,
          status: "succeeded",
          clientDisconnected: writer.closed,
          ...(usage ? { usage: { input_tokens: usage.inputTokens, output_tokens: usage.outputTokens } } : {}),
        },
      });
      for (const frame of deferred) await writer.write(frame);
      writer.end();
    } catch (error) {
      await reader.cancel().catch(() => {});
      await settleSyncUnknown(claims, requestId, channelId, "sync_stream_incomplete", timing());
      if (!res.headersSent) throw error;
      writer.end();
    } finally {
      writer.dispose();
    }
  }

  // coda 租户按模型声明的上下文窗口限定预扣输入估算；站点租户不在 SSO 计费，用默认预算。
  async function contextBudget(claims: OidcAccessTokenClaims, modelId: string): Promise<{ budget: number; declared: boolean }> {
    if (claims.tenant !== "coda") return { budget: 32768, declared: false };
    const price = await billing.getModelPrice(modelId);
    const declaredCtx = Number(price?.specs?.contextWindow ?? price?.specs?.context_window ?? price?.specs?.maxInputTokens ?? 0);
    if (Number.isFinite(declaredCtx) && declaredCtx > 0) return { budget: Math.min(maxSafeInt32, Math.ceil(declaredCtx)), declared: true };
    if (price?.defaultMaxTokens) return { budget: Math.min(maxSafeInt32, Math.max(32768, price.defaultMaxTokens * 4)), declared: false };
    return { budget: 32768, declared: false };
  }

  return { relay, contextBudget };
}

export type GatewayRelay = ReturnType<typeof createRelay>;
