import { Buffer } from "node:buffer";
import { msg, translate, type MessageDescriptor } from "@coda/i18n";
import type { MediaAsset } from "@coda/providers";
import type { MediaType } from "./types";

export const maxMediaSize = 100 * 1024 * 1024;
const mediaExtensions: Record<string, string> = {
  "image/png": "png", "image/jpeg": "jpg", "image/webp": "webp", "image/gif": "gif",
  "image/avif": "avif", "image/bmp": "bmp", "image/tiff": "tiff",
  "video/mp4": "mp4", "video/webm": "webm", "video/quicktime": "mov", "video/ogg": "ogv",
  "audio/mpeg": "mp3", "audio/wav": "wav", "audio/ogg": "ogg", "audio/webm": "webm",
  "audio/flac": "flac", "audio/aac": "aac", "audio/mp4": "m4a", "audio/opus": "opus", "audio/pcm": "pcm",
};

const mediaMimeAliases: Record<string, string> = {
  "image/jpg": "image/jpeg", "image/pjpeg": "image/jpeg", "audio/mp3": "audio/mpeg",
  "audio/x-wav": "audio/wav", "audio/wave": "audio/wav", "audio/x-flac": "audio/flac",
};

function invalid(message: string): never {
  throw Object.assign(new Error(message), { status: 400 });
}

function sizeLabel(maxBytes: number) {
  const megabytes = maxBytes / (1024 * 1024);
  return Number.isInteger(megabytes) ? `${megabytes} MB` : `${maxBytes} 字节`;
}

export function normalizeMediaMime(mimeType: string) {
  const base = mimeType.split(";")[0]!.trim().toLowerCase();
  return mediaMimeAliases[base] ?? base;
}

export function isSupportedMediaMime(mimeType: string, mediaType: MediaType) {
  const normalized = normalizeMediaMime(mimeType);
  return normalized.startsWith(`${mediaType}/`) && Boolean(mediaExtensions[normalized]);
}

export function detectMimeType(bytes: Uint8Array, fallback: string) {
  const header = Buffer.from(bytes.buffer, bytes.byteOffset, Math.min(bytes.byteLength, 16));
  const text = header.toString("ascii");
  const mimeType = normalizeMediaMime(fallback);
  if (header.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))) return "image/png";
  if (header[0] === 255 && header[1] === 216 && header[2] === 255) return "image/jpeg";
  if (/^GIF8[79]a/.test(text)) return "image/gif";
  if (text.startsWith("RIFF") && text.slice(8, 12) === "WEBP") return "image/webp";
  // BMP 只有两字节标识，额外要求保留字段为空，降低把普通文本误判为图片的概率。
  if (text.startsWith("BM") && header[6] === 0 && header[7] === 0 && header[8] === 0 && header[9] === 0) return "image/bmp";
  if (header.subarray(0, 4).equals(Buffer.from([73, 73, 42, 0])) || header.subarray(0, 4).equals(Buffer.from([77, 77, 0, 42]))) return "image/tiff";
  if (text.startsWith("RIFF") && text.slice(8, 12) === "WAVE") return "audio/wav";
  if (text.startsWith("fLaC")) return "audio/flac";
  if (text.startsWith("OggS")) return mimeType.startsWith("video/") ? "video/ogg" : mimeType === "audio/opus" ? "audio/opus" : "audio/ogg";
  if (header[0] === 0xff && (header[1]! & 0xf6) === 0xf0) return "audio/aac";
  if (text.startsWith("ID3") || (header[0] === 0xff && (header[1]! & 0xe0) === 0xe0 && (header[1]! & 0x06) !== 0)) return "audio/mpeg";
  if (text.slice(4, 8) === "ftyp") {
    if (/avif|avis/.test(text.slice(8))) return "image/avif";
    if (/^M4[AB] $/.test(text.slice(8, 12)) || mimeType.startsWith("audio/")) return "audio/mp4";
    return text.slice(8, 12) === "qt  " ? "video/quicktime" : "video/mp4";
  }
  if (header.subarray(0, 4).equals(Buffer.from([26, 69, 223, 163]))) return mimeType.startsWith("audio/") ? "audio/webm" : "video/webm";
  return mimeType;
}

async function downloadAsset(url: string, signal: AbortSignal | undefined, translateMessage: (message: string | MessageDescriptor) => string, fetchRequest: typeof fetch, maxBytes = maxMediaSize) {
  let parsedUrl: URL;
  try { parsedUrl = new URL(url); } catch { invalid("生成结果必须使用 HTTPS 地址"); }
  if (parsedUrl.protocol !== "https:" || parsedUrl.username || parsedUrl.password) {
    invalid("生成结果必须使用不含账号密码的 HTTPS 地址");
  }
  parsedUrl.hash = "";
  // 来源与 DNS 由宿主的受控下载校验；URL 产物禁止任何重定向。
  const response = await fetchRequest(parsedUrl.href, { signal, redirect: "error" });
  if (!response.ok) {
    await response.body?.cancel();
    throw new Error(translateMessage(msg`下载生成结果失败（HTTP ${response.status}）`));
  }
  if (Number(response.headers.get("content-length")) > maxBytes) {
    await response.body?.cancel();
    invalid(`生成文件不能超过 ${sizeLabel(maxBytes)}`);
  }
  const reader = response.body?.getReader();
  if (!reader) invalid("生成结果为空");
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (true) {
      signal?.throwIfAborted();
      const { done, value } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > maxBytes) invalid(`生成文件不能超过 ${sizeLabel(maxBytes)}`);
      chunks.push(value);
    }
  } finally { await reader.cancel(); }
  return { bytes: Buffer.concat(chunks, size), mimeType: response.headers.get("content-type") ?? "" };
}

export async function decodeMediaAsset(asset: MediaAsset, mediaType: MediaType, signal?: AbortSignal,
  translateMessage: (message: string | MessageDescriptor) => string = translate, fetchRequest: typeof fetch = fetch, maxBytes = maxMediaSize) {
  if (!asset || asset.mediaType !== mediaType) invalid("模型服务返回的媒体类型不正确");
  let bytes: Uint8Array;
  let mimeType = asset.mimeType ?? "";
  if (asset.type === "url") {
    const result = await downloadAsset(asset.url, signal, translateMessage, fetchRequest, maxBytes);
    bytes = result.bytes;
    const responseMimeType = result.mimeType.split(";")[0].trim().toLowerCase();
    mimeType = responseMimeType && responseMimeType !== "application/octet-stream" ? result.mimeType : mimeType;
  } else if (asset.type === "base64") {
    const data = /^data:([^;,]+);base64,([\s\S]+)$/.exec(asset.data);
    const content = (data?.[2] ?? asset.data).replace(/\s/g, "");
    if (content.length > Math.ceil(maxBytes / 3) * 4 || !/^[a-zA-Z0-9+/]*={0,2}$/.test(content) || content.length % 4 === 1) invalid(`生成结果的 base64 内容无效或超过 ${sizeLabel(maxBytes)}`);
    bytes = Buffer.from(content, "base64");
    mimeType = data?.[1] ?? mimeType;
  } else if (asset.type === "binary" && ArrayBuffer.isView(asset.data) && asset.data.BYTES_PER_ELEMENT === 1) {
    bytes = asset.data;
  } else { return invalid("模型服务返回了无效的媒体结果"); }
  if (!bytes.byteLength || bytes.byteLength > maxBytes) invalid(`生成文件为空或超过 ${sizeLabel(maxBytes)}`);
  mimeType = detectMimeType(bytes, mimeType);
  if (!isSupportedMediaMime(mimeType, mediaType)) invalid("生成结果不是支持的图片、视频或音频格式");
  return { bytes, mimeType, mediaType, extension: mediaExtensions[mimeType] };
}
