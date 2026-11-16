import { createHash } from "node:crypto";
import type { Request, Response as ExpressResponse } from "express";
import { readResponseTextLimited, type OidcAccessTokenClaims } from "@coda/identity/oidc";
import { decodeMediaAsset, detectMimeType } from "@coda/media/assets";
import { encodeCompatMultipart } from "@coda/providers/compat";
import {
  imageEditFieldsSchema,
  imageGenerationBodySchema,
  maxImageEditFileBytes,
  maxImageEditFiles,
  maxImageEditRequestBytes,
  maxImageResponseBytes,
} from "./schemas";
import { computeRequestHash, normalizeRequestId, parseBodyOrThrow, readUpstreamRejection, upstreamResponseError } from "./helpers";
import type { GatewayContext } from "./context";
import type { GatewayAuth } from "./auth";
import type { GatewayUpstream } from "./upstream";
import { badMultipartRequest, extractMultipartBoundary, readMultipartRequestBuffer, splitMultipart } from "./multipart";

type ValidatedEditImage = {
  bytes: Uint8Array;
  contentType: "image/png" | "image/jpeg" | "image/webp";
  ext: "png" | "jpg" | "webp";
  sha256: string;
};

const editExtByMime: Record<string, { contentType: "image/png" | "image/jpeg" | "image/webp"; ext: "png" | "jpg" | "webp" }> = {
  "image/png": { contentType: "image/png", ext: "png" },
  "image/jpeg": { contentType: "image/jpeg", ext: "jpg" },
  "image/webp": { contentType: "image/webp", ext: "webp" },
};

function badImageRequest(message: string, status = 400, code = "invalid_request"): never {
  return badMultipartRequest(message, status, code);
}

function parseImageEditMultipart(raw: Buffer, boundary: string): {
  fields: Record<string, string>;
  images: ValidatedEditImage[];
  mask?: ValidatedEditImage;
} {
  const fields: Record<string, string> = {};
  const rawImages: Buffer[] = [];
  const rawMasks: Buffer[] = [];
  for (const part of splitMultipart(raw, boundary)) {
    if (part.isFile) {
      if (part.name === "image" || part.name === "image[]") {
        rawImages.push(part.content);
      } else if (part.name === "mask") {
        rawMasks.push(part.content);
      } else {
        badImageRequest(`不支持的图片文件字段 ${part.name}`);
      }
    } else {
      if (part.content.byteLength > 131072) badImageRequest(`字段 ${part.name} 长度超出上限`);
      if (Object.hasOwn(fields, part.name)) badImageRequest(`重复的图片编辑参数 ${part.name}`);
      fields[part.name] = part.content.toString("utf8");
    }
  }

  if (rawImages.length < 1) badImageRequest("缺少参考图片文件");
  if (rawImages.length > maxImageEditFiles) badImageRequest(`参考图片数量不能超过 ${maxImageEditFiles} 张`);
  if (rawMasks.length > 1) badImageRequest("仅支持上传单张蒙版图片");

  const validateFile = (buf: Buffer, pngOnly: boolean): ValidatedEditImage => {
    if (!buf.byteLength) badImageRequest("上传的图片文件为空");
    if (buf.byteLength > maxImageEditFileBytes) badImageRequest("单张参考图片超出大小上限", 413, "payload_too_large");
    const detectedMime = detectMimeType(buf, "");
    const meta = editExtByMime[detectedMime];
    if (pngOnly) {
      if (meta?.contentType !== "image/png") badImageRequest("局部重绘蒙版仅支持 PNG 格式");
      return { bytes: buf, contentType: "image/png", ext: "png", sha256: createHash("sha256").update(buf).digest("hex") };
    }
    if (!meta) badImageRequest("参考图片仅支持 PNG、JPG 或 WebP 格式");
    return { bytes: buf, contentType: meta.contentType, ext: meta.ext, sha256: createHash("sha256").update(buf).digest("hex") };
  };

  return {
    fields,
    images: rawImages.map(buf => validateFile(buf, false)),
    ...(rawMasks[0] ? { mask: validateFile(rawMasks[0], true) } : {}),
  };
}

// 图片：/v1/images/generations 与 /v1/images/edits 的预扣、转发与结算。
export function createImage(ctx: GatewayContext, { authenticateRequest, validateDownloadUrl, settleSyncUnknown, dispatchUpstream, precheckEndpoint, respondDuplicateUsage }: GatewayAuth & GatewayUpstream) {
  const { billing } = ctx;

  async function executeImageDispatchAndSettle(input: {
    res: ExpressResponse;
    claims: OidcAccessTokenClaims;
    requestId: string;
    requestHash: string;
    requestPath: "/v1/images/generations" | "/v1/images/edits";
    modelId: string;
    count: number;
    size?: string;
    quality?: string;
    body?: Record<string, unknown>;
    rawBody?: (upstreamModelId: string) => { bytes: Uint8Array; contentType: string };
  }) {
    const { res, claims, requestId, requestHash, requestPath, modelId, count, size, quality } = input;
    const endpoint = requestPath === "/v1/images/edits" ? "image-edit" : "image-generation";
    const resolvedSiteTarget = await precheckEndpoint(claims, modelId, endpoint);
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
        ...(size !== undefined ? { size } : {}),
        ...(quality !== undefined ? { quality } : {}),
      },
      telemetry: { stream: false, requestPath },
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
        endpoint: requestPath === "/v1/images/edits" ? "image-edit" : "image-generation",
        path: requestPath,
        method: "POST",
        ...(input.body !== undefined ? { body: input.body } : {}),
        ...(input.rawBody !== undefined ? { rawBody: input.rawBody } : {}),
        timeoutMs: 120000,
        maxResponseBytes: maxImageResponseBytes,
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
    const upstreamBody: Record<string, unknown> = { ...normalizedImageBody, model: modelId, n: count, response_format: body.response_format ?? "b64_json" };
    delete upstreamBody.request_id;
    delete upstreamBody.requestId;

    await executeImageDispatchAndSettle({
      res,
      claims,
      requestId,
      requestHash,
      requestPath: "/v1/images/generations",
      modelId,
      count,
      size: body.size,
      quality: body.quality,
      body: upstreamBody,
    });
  }

  async function handleImageEdits(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const boundary = extractMultipartBoundary(req.headers["content-type"]);
    const rawBuffer = await readMultipartRequestBuffer(req, maxImageEditRequestBytes);
    const parsedMultipart = parseImageEditMultipart(rawBuffer, boundary);
    const fields = parseBodyOrThrow(imageEditFieldsSchema, parsedMultipart.fields, "缺少或无效的图片编辑请求参数");
    const modelId = fields.model;
    const count = fields.n;
    const requestId = normalizeRequestId(req, fields.request_id ?? fields.requestId);
    res.locals.gatewayRequestId = requestId;

    const hashPayload: Record<string, unknown> = {
      model: modelId,
      prompt: fields.prompt,
      n: count,
      ...(fields.size !== undefined ? { size: fields.size } : {}),
      ...(fields.quality !== undefined ? { quality: fields.quality } : {}),
      ...(fields.response_format !== undefined ? { response_format: fields.response_format } : {}),
      ...(fields.output_format !== undefined ? { output_format: fields.output_format } : {}),
      ...(fields.background !== undefined ? { background: fields.background } : {}),
      ...(fields.input_fidelity !== undefined ? { input_fidelity: fields.input_fidelity } : {}),
      ...(fields.user !== undefined ? { user: fields.user } : {}),
      imageDigests: parsedMultipart.images.map(item => item.sha256),
      ...(parsedMultipart.mask ? { maskDigest: parsedMultipart.mask.sha256 } : {}),
    };
    const requestHash = computeRequestHash(req, modelId, hashPayload);
    const imageFieldName = parsedMultipart.images.length > 1 ? "image[]" : "image";

    await executeImageDispatchAndSettle({
      res,
      claims,
      requestId,
      requestHash,
      requestPath: "/v1/images/edits",
      modelId,
      count,
      size: fields.size,
      quality: fields.quality,
      rawBody: upstreamModelId => {
        const outFields: [string, string][] = [
          ["model", upstreamModelId],
          ["prompt", fields.prompt],
          ["n", String(count)],
          ["response_format", fields.response_format ?? "b64_json"],
          ...(fields.size !== undefined ? [["size", fields.size] as [string, string]] : []),
          ...(fields.quality !== undefined ? [["quality", fields.quality] as [string, string]] : []),
          ...(fields.output_format !== undefined ? [["output_format", fields.output_format] as [string, string]] : []),
          ...(fields.background !== undefined ? [["background", fields.background] as [string, string]] : []),
          ...(fields.input_fidelity !== undefined ? [["input_fidelity", fields.input_fidelity] as [string, string]] : []),
          ...(fields.user !== undefined ? [["user", fields.user] as [string, string]] : []),
        ];
        const outFiles = parsedMultipart.images.map((item, idx) => ({
          name: imageFieldName,
          filename: `image${idx}.${item.ext}`,
          contentType: item.contentType,
          bytes: item.bytes,
        }));
        if (parsedMultipart.mask) {
          outFiles.push({
            name: "mask",
            filename: "mask.png",
            contentType: "image/png",
            bytes: parsedMultipart.mask.bytes,
          });
        }
        return encodeCompatMultipart(outFields, outFiles);
      },
    });
  }

  return {
    handleImageGenerations,
    handleImageEdits,
  };
}

export type GatewayImage = ReturnType<typeof createImage>;
