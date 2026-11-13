import type { CompatHttpTransport, CompatModelSpec, EndpointStyle, ImageRequest, MediaAsset, MediaInput } from "./types";
import { encodeCompatMultipart, invalid, malformed, resultUrl } from "./endpoints";

const dataUriPattern = /^data:(image\/[a-z0-9.+-]+);base64,([\s\S]+)$/i;

export function assertCompatImageRequest(model: CompatModelSpec, request: ImageRequest): void {
  if (model.type !== "image" || model.protocol !== "openaiImages" || request.model !== model.modelId) invalid("所选媒体模型或协议不匹配");
  if (!request.prompt.trim()) invalid("请输入图片提示词");
  if (request.images?.length) {
    const modes = Array.isArray(model.mode) ? model.mode : [];
    const allowsReference = !modes.length || modes.some(item => item === "singleImage" || item === "multiReference" || (Array.isArray(item) && item.some(entry => typeof entry === "string" && entry.startsWith("imageReference:"))));
    if (!allowsReference) invalid("当前图片模型未声明参考图能力");
    if (modes.length && !modes.includes("multiReference") && !modes.some(item => Array.isArray(item)) && request.images.length > 1) invalid("当前图片模型仅支持单张参考图");
    if (model.maxReferences !== undefined && request.images.length > model.maxReferences) invalid("参考图片数量超出模型声明");
  }
  // 预校验时参考图仍是工作区引用，素材内容在 executeCompatImage 转换时校验。
  if (request.mask && model.supportsMask === false) invalid("当前图片模型不支持蒙版");
  if (request.mask && !request.images?.length) invalid("局部重绘蒙版需要搭配参考原图");
  if (request.n !== undefined && (!Number.isSafeInteger(request.n) || request.n < 1)) invalid("图片生成数量无效");
  if (request.size !== undefined && model.imageSizes?.length && !model.imageSizes.includes(request.size)) invalid("所选图片尺寸未在模型目录中声明");
  if (request.ratio !== undefined && model.imageRatios?.length && !model.imageRatios.includes(request.ratio)) invalid("所选图片比例未在模型目录中声明");
  if (request.size && /^\d+x\d+$/.test(request.size) && request.ratio) {
    const [width, height] = request.size.split("x").map(Number);
    const [ratioWidth, ratioHeight] = request.ratio.split(":").map(Number);
    if (!width || !height || !ratioWidth || !ratioHeight || width * ratioHeight !== height * ratioWidth) invalid("图片像素尺寸与比例不一致，请重新选择");
  }
  if (request.quality !== undefined && model.qualities?.length && !model.qualities.includes(request.quality)) invalid("所选图片画质未在模型目录中声明");
  if (request.outputFormat !== undefined && model.outputFormats?.length && !model.outputFormats.includes(request.outputFormat)) invalid("所选图片格式未在模型目录中声明");
}

function detectUploadImageFormat(bytes: Uint8Array): { contentType: "image/png" | "image/jpeg" | "image/webp"; ext: "png" | "jpg" | "webp" } | null {
  if (bytes.byteLength >= 8 && bytes[0] === 137 && bytes[1] === 80 && bytes[2] === 78 && bytes[3] === 71 && bytes[4] === 13 && bytes[5] === 10 && bytes[6] === 26 && bytes[7] === 10) {
    return { contentType: "image/png", ext: "png" };
  }
  if (bytes.byteLength >= 3 && bytes[0] === 255 && bytes[1] === 216 && bytes[2] === 255) {
    return { contentType: "image/jpeg", ext: "jpg" };
  }
  if (bytes.byteLength >= 12 && bytes[0] === 82 && bytes[1] === 73 && bytes[2] === 70 && bytes[3] === 70 && bytes[8] === 87 && bytes[9] === 69 && bytes[10] === 66 && bytes[11] === 80) {
    return { contentType: "image/webp", ext: "webp" };
  }
  return null;
}

function mediaInputToUploadFile(input: MediaInput, fieldName: string, fileStem: string, pngOnly = false) {
  if (input.type === "url") invalid("参考图片必须提供内联图片内容");
  if (!input.mimeType.toLowerCase().startsWith("image/")) invalid("参考素材类型无效");
  let bytes: Uint8Array;
  if (input.type === "binary") {
    bytes = input.data;
  } else {
    const match = dataUriPattern.exec(input.data);
    const content = (match?.[2] ?? input.data).replace(/\s+/g, "");
    if (!content || content.length % 4 === 1 || !/^[A-Za-z0-9+/]*={0,2}$/.test(content)) invalid("参考图片的 Base64 内容无效");
    bytes = Buffer.from(content, "base64");
  }
  if (!bytes.byteLength) invalid("参考图片内容为空");
  const detected = detectUploadImageFormat(bytes);
  if (pngOnly) {
    if (detected?.contentType !== "image/png") invalid("局部重绘蒙版仅支持 PNG 格式");
    return { name: fieldName, filename: `${fileStem}.png`, contentType: "image/png", bytes };
  }
  if (!detected) invalid("参考图片仅支持 PNG、JPG 或 WebP 格式");
  return { name: fieldName, filename: `${fileStem}.${detected.ext}`, contentType: detected.contentType, bytes };
}

function optionalString(value: unknown): string {
  if (value === undefined || value === null) return "";
  if (typeof value !== "string") malformed();
  return value.trim();
}

export function parseCompatImageResponse(raw: unknown, limit = 1): MediaAsset[] {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) malformed();
  const data = (raw as { data?: unknown }).data;
  const entries = Array.isArray(data) ? data : data && typeof data === "object" ? [data] : [];
  if (!entries.length) malformed();
  const assets: MediaAsset[] = [];
  for (const item of entries.slice(0, Math.max(1, limit))) {
    if (!item || typeof item !== "object" || Array.isArray(item)) malformed();
    const record = item as Record<string, unknown>;
    const rawB64 = optionalString(record.b64_json) || optionalString(record.b64) || optionalString(record.base64);
    const rawUrl = optionalString(record.url) || optionalString(record.image_url) || optionalString(record.content_url);
    const declaredMime = optionalString(record.mime_type) || optionalString(record.mimeType);
    const fallbackMime = declaredMime.toLowerCase().startsWith("image/") ? declaredMime.toLowerCase() : "image/png";
    if (rawB64) {
      const match = dataUriPattern.exec(rawB64);
      const content = (match?.[2] ?? rawB64).trim();
      if (content) {
        assets.push({ mediaType: "image", type: "base64", data: content, mimeType: match?.[1]?.toLowerCase() ?? fallbackMime });
        continue;
      }
    }
    if (!rawUrl) continue;
    const match = dataUriPattern.exec(rawUrl);
    if (match) {
      const content = match[2]!.trim();
      if (content) assets.push({ mediaType: "image", type: "base64", data: content, mimeType: match[1]!.toLowerCase() });
      continue;
    }
    if (rawUrl.length > 16384) malformed();
    assets.push({ mediaType: "image", type: "url", url: resultUrl(rawUrl) });
  }
  if (assets.length) return assets;
  return malformed("上游图片响应缺少图片内容，结果待确认，请勿重复提交");
}

const skippedOtherKeys = new Set(["model", "prompt", "image", "image[]", "images", "mask", "ratio", "n", "size", "quality", "output_format"]);

export async function executeCompatImage(transport: CompatHttpTransport, model: CompatModelSpec, request: ImageRequest, _endpointStyle?: EndpointStyle): Promise<MediaAsset[]> {
  assertCompatImageRequest(model, request);
  const hasEditInputs = Boolean(request.images?.length || request.mask);
  if (hasEditInputs) {
    const imageField = (request.images?.length ?? 0) > 1 ? "image[]" : "image";
    const files = (request.images ?? []).map((item, idx) => mediaInputToUploadFile(item, imageField, `image${idx}`));
    if (request.mask) files.push(mediaInputToUploadFile(request.mask, "mask", "mask", true));
    const fields: [string, string][] = [
      ["model", request.model],
      ["prompt", request.prompt],
      ...(request.n === undefined ? [] : [["n", String(request.n)] as [string, string]]),
      ...(request.size === undefined ? [] : [["size", request.size] as [string, string]]),
      ...(request.quality === undefined ? [] : [["quality", request.quality] as [string, string]]),
      ...(request.outputFormat === undefined ? [] : [["output_format", request.outputFormat] as [string, string]]),
    ];
    if (request.other) {
      for (const [key, value] of Object.entries(request.other)) {
        if (skippedOtherKeys.has(key) || value === undefined || value === null) continue;
        if (typeof value === "string" || typeof value === "number" || typeof value === "boolean") {
          fields.push([key, String(value)]);
        }
      }
    }
    const raw = await transport.json("/v1/images/edits", false, encodeCompatMultipart(fields, files));
    return parseCompatImageResponse(raw, Math.max(1, request.n ?? 1));
  }

  const other: Record<string, unknown> = {};
  if (request.other) {
    for (const [key, value] of Object.entries(request.other)) {
      if (key !== "ratio" && value !== undefined) other[key] = value;
    }
  }
  const raw = await transport.json("/v1/images/generations", false, {
    ...other,
    model: request.model,
    prompt: request.prompt,
    ...(request.n === undefined ? {} : { n: request.n }),
    ...(request.size === undefined ? {} : { size: request.size }),
    ...(request.quality === undefined ? {} : { quality: request.quality }),
    ...(request.outputFormat === undefined ? {} : { output_format: request.outputFormat }),
  });
  return parseCompatImageResponse(raw, Math.max(1, request.n ?? 1));
}
