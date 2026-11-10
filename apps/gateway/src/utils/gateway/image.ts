import type { Request, Response as ExpressResponse } from "express";
import { readResponseTextLimited } from "@coda/identity/oidc";
import { decodeMediaAsset, detectMimeType } from "@coda/media/assets";
import { imageGenerationBodySchema, maxImageResponseBytes } from "./schemas";
import { computeRequestHash, normalizeRequestId, parseBodyOrThrow, readUpstreamRejection, upstreamResponseError } from "./helpers";
import type { GatewayContext } from "./context";
import type { GatewayAuth } from "./auth";
import type { GatewayUpstream } from "./upstream";

// 图片：/v1/images/generations 的预扣、转发与结算。
export function createImage(ctx: GatewayContext, { authenticateRequest, validateDownloadUrl, settleSyncUnknown, dispatchUpstream, respondDuplicateUsage }: GatewayAuth & GatewayUpstream) {
  const { billing } = ctx;

  async function handleImageGenerations(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const body = parseBodyOrThrow(imageGenerationBodySchema, req.body, "缺少或无效的图片生成请求参数");
    const modelId = body.model;
    const count = body.n;
    const requestId = normalizeRequestId(req, body.request_id ?? body.requestId);
    res.locals.gatewayRequestId = requestId;
    const normalizedImageBody: Record<string, unknown> = {
      ...body,
      ...(body.size !== undefined ? { size: body.size } : {}),
      ...(body.quality !== undefined ? { quality: body.quality } : {}),
    };
    if (normalizedImageBody.metadata && typeof normalizedImageBody.metadata === "object" && !Array.isArray(normalizedImageBody.metadata)) {
      const meta = { ...(normalizedImageBody.metadata as Record<string, unknown>) };
      if (meta.size !== undefined && body.size !== undefined) meta.size = body.size;
      if (meta.quality !== undefined && body.quality !== undefined) meta.quality = body.quality;
      normalizedImageBody.metadata = meta;
    }
    if (normalizedImageBody.options && typeof normalizedImageBody.options === "object" && !Array.isArray(normalizedImageBody.options)) {
      const opts = { ...(normalizedImageBody.options as Record<string, unknown>) };
      if (opts.size !== undefined && body.size !== undefined) opts.size = body.size;
      if (opts.quality !== undefined && body.quality !== undefined) opts.quality = body.quality;
      normalizedImageBody.options = opts;
    }
    const requestHash = computeRequestHash(req, modelId, normalizedImageBody);

    const hold = await billing.holdForRequest({
      userId: claims.sub,
      tenant: claims.tenant,
      requestId,
      requestHash,
      modelId,
      mediaType: "image",
      allowedBillingModes: ["perCall"],
      count,
      specification: {
        ...(body.size !== undefined ? { size: body.size } : {}),
        ...(body.quality !== undefined ? { quality: body.quality } : {}),
      },
      telemetry: { stream: false, requestPath: "/v1/images/generations" },
    });
    if (hold.duplicate) {
      respondDuplicateUsage(res, hold.usage);
      return;
    }

    const upstreamBody: Record<string, unknown> = { ...normalizedImageBody, model: modelId, n: count, response_format: body.response_format ?? "b64_json" };
    delete upstreamBody.request_id;
    delete upstreamBody.requestId;

    let dispatched: Awaited<ReturnType<typeof dispatchUpstream>>;
    try {
      dispatched = await dispatchUpstream({
        claims,
        modelId,
        path: "/v1/images/generations",
        method: "POST",
        body: upstreamBody,
        timeoutMs: 120000,
        maxResponseBytes: maxImageResponseBytes,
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
      throw upstreamResponseError(response.status, "上游拒绝了图片生成请求", response.headers.get("retry-after"));
    }

    try {
      const text = await readResponseTextLimited(response, maxImageResponseBytes);
      const parsed = JSON.parse(text) as Record<string, unknown>;
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed) || !Array.isArray(parsed.data)) {
        throw Object.assign(new Error("上游图片响应格式无效"), { status: 502, code: "invalid_image_response" });
      }
      const items = parsed.data as unknown[];
      if (items.length < 1) {
        throw Object.assign(new Error("上游返回的图片数量异常"), { status: 502, code: "invalid_image_count" });
      }
      // ACT: 部分渠道忽略 n 多返回图片；只交付并结算请求的 count 张，多出部分不下发、不计费。
      const deliveredItems = items.slice(0, count);
      const sanitizedItems: { url?: string; b64_json?: string; mime_type?: string; revised_prompt?: string }[] = [];
      for (const item of deliveredItems) {
        if (!item || typeof item !== "object" || Array.isArray(item)) {
          throw Object.assign(new Error("上游图片数据项无效"), { status: 502, code: "invalid_image_response" });
        }
        const rec = item as Record<string, unknown>;
        const rawUrl = typeof rec.url === "string" ? rec.url.trim() : "";
        const rawB64 = (typeof rec.b64_json === "string" && rec.b64_json.trim()) || (/^data:image\//i.test(rawUrl) ? rawUrl : "");
        const revisedPrompt = typeof rec.revised_prompt === "string" ? { revised_prompt: rec.revised_prompt } : {};
        if (rawB64) {
          let decoded: Awaited<ReturnType<typeof decodeMediaAsset>>;
          try {
            decoded = await decodeMediaAsset({ mediaType: "image", type: "base64", data: rawB64, mimeType: "" }, "image");
          } catch {
            throw Object.assign(new Error("上游图片内容无效或超出大小上限"), { status: 502, code: "invalid_image_content" });
          }
          const mimeType = detectMimeType(decoded.bytes, "");
          if (!mimeType.startsWith("image/")) {
            throw Object.assign(new Error("上游图片内容无效"), { status: 502, code: "invalid_image_content" });
          }
          sanitizedItems.push({ b64_json: Buffer.from(decoded.bytes).toString("base64"), mime_type: mimeType, ...revisedPrompt });
        } else if (rawUrl) {
          validateDownloadUrl(rawUrl, downloadOrigins);
          sanitizedItems.push({ url: rawUrl, ...revisedPrompt });
        } else {
          throw Object.assign(new Error("上游图片缺少有效的 url 或 b64_json"), { status: 502, code: "missing_image_content" });
        }
      }
      const created = typeof parsed.created === "number" && Number.isSafeInteger(parsed.created) ? parsed.created : Math.floor(Date.now() / 1000);
      const receiptUrlItems = sanitizedItems
        .filter((rec): rec is { url: string; revised_prompt?: string } => typeof rec.url === "string")
        .map(rec => ({
          url: rec.url,
          ...(typeof rec.revised_prompt === "string" ? { revised_prompt: rec.revised_prompt } : {}),
        }));
      const imageReceipt = receiptUrlItems.length === deliveredItems.length
        ? {
            created,
            data: receiptUrlItems,
          }
        : {
            object: "image.generation.summary",
            status: "succeeded",
            count: deliveredItems.length,
          };
      await billing.settleRequest({
        userId: claims.sub,
        requestId,
        state: "succeeded",
        count: deliveredItems.length,
        channelId,
        telemetry: { ...dispatchTelemetry, durationMs: elapsedMs() },
        receipt: imageReceipt,
      });
      res.json({ created, data: sanitizedItems });
    } catch (error) {
      await settleSyncUnknown(claims, requestId, channelId, "sync_response_invalid", { ...dispatchTelemetry, durationMs: elapsedMs() });
      if ((error as { status?: number })?.status) throw error;
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502, code: error instanceof SyntaxError ? "invalid_image_json" : "image_response_failed" });
    }
  }

  return {
    handleImageGenerations,
  };
}

export type GatewayImage = ReturnType<typeof createImage>;
