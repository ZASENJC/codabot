import type { CompatHttpTransport, CompatModelSpec, EndpointStyle, ImageRequest, MediaAsset } from "./types";
import { invalid, malformed, mediaInputToDataOrUrl, resultUrl } from "./endpoints";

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

export async function executeCompatImage(transport: CompatHttpTransport, model: CompatModelSpec, request: ImageRequest, _endpointStyle?: EndpointStyle): Promise<MediaAsset[]> {
  assertCompatImageRequest(model, request);
  const images = request.images?.length ? request.images.map(image => mediaInputToDataOrUrl(image, "image")) : undefined;
  const mask = request.mask ? mediaInputToDataOrUrl(request.mask, "image") : undefined;
  const raw = await transport.json("/v1/images/generations", false, {
    ...(request.other ?? {}),
    model: request.model,
    prompt: request.prompt,
    ...(images ? { image: images.length === 1 ? images[0] : images, images } : {}),
    ...(mask ? { mask } : {}),
    ...(request.n === undefined ? {} : { n: request.n }),
    ...(request.size === undefined ? {} : { size: request.size }),
    ...(request.ratio === undefined ? {} : { ratio: request.ratio }),
    ...(request.quality === undefined ? {} : { quality: request.quality }),
    ...(request.outputFormat === undefined ? {} : { output_format: request.outputFormat }),
  });
  return parseCompatImageResponse(raw, Math.max(1, request.n ?? 1));
}
