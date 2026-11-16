import type { Request, Response as ExpressResponse } from "express";
import { readResponseTextLimited } from "@coda/identity/oidc";
import { isValidTokenCount } from "@coda/billing";
import { embeddingsBodySchema, maxSafeInt32 } from "./schemas";
import { computeRequestHash, normalizeRequestId, parseBodyOrThrow, readUpstreamRejection, upstreamResponseError } from "./helpers";
import type { GatewayContext } from "./context";
import type { GatewayAuth } from "./auth";
import type { GatewayUpstream } from "./upstream";

const maxResponseBytes = 64 * 1024 * 1024;

// 校验上游结果：条数与输入一致、每条是同维度的有限数组；任何不符都按上游响应无效处理。
function readEmbeddings(parsed: unknown, count: number) {
  const value = (parsed ?? {}) as { error?: unknown; data?: unknown; usage?: { prompt_tokens?: unknown } };
  if (!parsed || typeof parsed !== "object" || value.error || !Array.isArray(value.data) || value.data.length !== count) return undefined;
  const vectors: number[][] = new Array(count);
  let dimensions = 0;
  for (const item of value.data as { index?: unknown; embedding?: unknown }[]) {
    const index = item?.index;
    const embedding = item?.embedding;
    if (typeof index !== "number" || !Number.isInteger(index) || index < 0 || index >= count || vectors[index]) return undefined;
    if (!Array.isArray(embedding) || !embedding.length || !embedding.every(number => typeof number === "number" && Number.isFinite(number))) return undefined;
    if (dimensions && embedding.length !== dimensions) return undefined;
    dimensions = embedding.length;
    vectors[index] = embedding as number[];
  }
  return { vectors, dimensions, promptTokens: value.usage?.prompt_tokens };
}

// 向量：/v1/embeddings 按输入 token 计费（与文本模型同一套上游定价，输出恒为 0），同步预扣、转发、结算。
// 回执只记条数、维度与用量，不存向量本身；重复的 request_id 返回请求状态，不重放结果。
export function createEmbeddings(ctx: GatewayContext, { authenticateRequest, settleSyncUnknown, dispatchUpstream, precheckEndpoint, respondDuplicateUsage }: GatewayAuth & GatewayUpstream) {
  const { billing } = ctx;

  async function handleEmbeddings(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const body = parseBodyOrThrow(embeddingsBodySchema, req.body, "缺少或无效的向量请求参数");
    const modelId = body.model;
    const inputs = typeof body.input === "string" ? [body.input] : body.input;
    const requestId = normalizeRequestId(req, body.request_id ?? body.requestId);
    const requestHash = computeRequestHash(req, modelId, body as Record<string, unknown>);
    const resolvedSiteTarget = await precheckEndpoint(claims, modelId, "embeddings");
    // 字节数不小于 token 数，按字节预扣，结算时按上游的 prompt_tokens 退回多扣的部分。
    const estimatedInput = Math.min(maxSafeInt32, Math.max(1, inputs.reduce((total, text) => total + Buffer.byteLength(text, "utf8"), 0)));

    const hold = await billing.holdForRequest({
      userId: claims.sub,
      tenant: claims.tenant,
      requestId,
      requestHash,
      modelId,
      mediaType: "text",
      allowedBillingModes: ["tokens"],
      estimatedInputTokens: estimatedInput,
      // 向量没有输出：只预留 1 个输出 token（0 会回退到模型的默认输出上限）。
      maxTokens: 1,
      count: 1,
      telemetry: { stream: false, requestPath: "/v1/embeddings" },
    });
    if (hold.duplicate) {
      respondDuplicateUsage(res, hold.usage);
      return;
    }

    let dispatched: Awaited<ReturnType<typeof dispatchUpstream>>;
    try {
      dispatched = await dispatchUpstream({
        claims,
        modelId,
        endpoint: "embeddings",
        path: "/v1/embeddings",
        method: "POST",
        body: { model: modelId, input: inputs, encoding_format: "float", ...(body.dimensions ? { dimensions: body.dimensions } : {}) },
        timeoutMs: 60000,
        maxResponseBytes,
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

    const { response, channelId, startedAt, telemetry: dispatchTelemetry } = dispatched;
    const elapsedMs = () => Math.max(1, Math.round(performance.now() - startedAt));
    if (!response.ok) {
      const rejection = await readUpstreamRejection(response);
      const rejected = rejection.noCharge === true && response.status !== 409 && rejection.code !== "idempotency_key_reused";
      console.warn("向量请求被上游拒绝", { requestId, channelId, modelId, tenant: claims.tenant, ...rejection });
      const failTelemetry = { ...dispatchTelemetry, durationMs: elapsedMs() };
      await (rejected
        ? billing.settleRequest({ userId: claims.sub, requestId, state: "failed", channelId, telemetry: failTelemetry })
        : settleSyncUnknown(claims, requestId, channelId, "sync_upstream_5xx", failTelemetry));
      throw upstreamResponseError(response.status, "上游拒绝了本次向量请求", response.headers.get("retry-after"));
    }

    try {
      const result = readEmbeddings(JSON.parse(await readResponseTextLimited(response, maxResponseBytes)), inputs.length);
      if (!result) throw Object.assign(new Error("上游向量响应格式无效"), { status: 502 });
      const hasValidUsage = isValidTokenCount(result.promptTokens);
      if (claims.tenant === "coda" && !hasValidUsage) throw Object.assign(new Error("上游向量响应缺少有效的权威 token 用量"), { status: 502 });
      const usage = hasValidUsage ? { prompt_tokens: result.promptTokens as number, total_tokens: result.promptTokens as number } : undefined;
      await billing.settleRequest({
        userId: claims.sub,
        requestId,
        state: "succeeded",
        ...(usage ? { inputTokens: usage.prompt_tokens, outputTokens: 0 } : {}),
        channelId,
        telemetry: { ...dispatchTelemetry, durationMs: elapsedMs() },
        receipt: { object: "embedding.summary", model: modelId, count: inputs.length, dimensions: result.dimensions, ...(usage ? { usage } : {}) },
      });
      res.json({
        object: "list",
        model: modelId,
        data: result.vectors.map((embedding, index) => ({ object: "embedding", index, embedding })),
        ...(usage ? { usage } : {}),
      });
    } catch (error) {
      await settleSyncUnknown(claims, requestId, channelId, "sync_response_invalid", { ...dispatchTelemetry, durationMs: elapsedMs() });
      if ((error as { status?: number })?.status) throw error;
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502 });
    }
  }

  return { handleEmbeddings };
}

export type GatewayEmbeddings = ReturnType<typeof createEmbeddings>;
