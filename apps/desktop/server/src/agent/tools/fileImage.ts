import { open } from "@coda/file";
import type { ToolResult } from "@coda/tools-scaffold/runtime";
import type { ResizeOptions } from "@/utils/image/codec";
import { formatDimensionNote, resizeImage } from "@/utils/image/resize";

function bmp(header: Buffer) {
  if (header.length < 26) return false;
  const size = header.readUInt32LE(2), pixels = header.readUInt32LE(10), dib = header.readUInt32LE(14);
  if ((size && (size < 26 || pixels >= size)) || pixels < 14 + dib) return false;
  const planes = dib === 12 ? 22 : 26;
  if (dib !== 12 && (dib < 40 || dib > 124 || header.length < 30)) return false;
  return header.readUInt16LE(planes) === 1 && [1, 4, 8, 16, 24, 32].includes(header.readUInt16LE(planes + 2));
}

function imageType(header: Buffer) {
  const tag = (start: number, length: number) => header.toString("latin1", start, start + length);
  if (tag(0, 3) === "\xff\xd8\xff") return header[3] === 0xf7 ? null : "image/jpeg";
  if (["GIF87a", "GIF89a"].includes(tag(0, 6))) return "image/gif";
  if (tag(0, 4) === "RIFF" && tag(8, 4) === "WEBP") return "image/webp";
  if (tag(0, 2) === "BM" && bmp(header)) return "image/bmp";
  if (tag(0, 8) !== "\x89PNG\r\n\x1a\n" || tag(12, 4) !== "IHDR" || header.readUInt32BE(8) !== 13) return null;
  for (let pos = 8; pos + 8 <= header.length; pos += header.readUInt32BE(pos) + 12) {
    if (tag(pos + 4, 4) === "acTL") return null;
    if (tag(pos + 4, 4) === "IDAT") break;
  }
  return "image/png";
}

export async function detectSupportedImageMimeTypeFromFile(path: string) {
  const file = await open(path, "r");
  try {
    const header = Buffer.alloc(4100);
    const { bytesRead } = await file.read(header, 0, header.length, 0);
    return imageType(header.subarray(0, bytesRead));
  } finally { await file.close(); }
}

async function asPng(bytes: Buffer) {
  try {
    const { default: photon } = await import("@silvia-odwyer/photon-node");
    const image = photon.PhotonImage.new_from_byteslice(bytes);
    try { return Buffer.from(image.get_bytes()); } finally { image.free(); }
  } catch { return null; }
}

export async function readImage(bytes: Buffer, mime: string, vision: boolean, autoResize: boolean, options?: ResizeOptions): Promise<ToolResult> {
  const original = mime.split(";")[0]!.trim().toLowerCase();
  let type = original === "image/jpg" ? "image/jpeg" : original;
  const convert = !["image/jpeg", "image/png", "image/webp", "image/gif"].includes(type);
  const normalized = convert ? await asPng(bytes) : bytes;
  if (convert) type = "image/png";
  const image = normalized && (autoResize ? await resizeImage(normalized, type, options) : { data: normalized.toString("base64"), mimeType: type });
  const lines = [`Read image file [${image?.mimeType ?? mime}]`];
  if (!normalized) lines.push("[Image omitted: could not be converted to a supported inline image format.]");
  else if (!image) lines.push("[Image omitted: could not be resized below the inline image size limit.]");
  else {
    if (convert && original !== image.mimeType) lines.push(`[Image converted from ${original} to ${image.mimeType}.]`);
    if ("wasResized" in image) {
      const note = formatDimensionNote(image);
      if (note) lines.push(note);
    }
  }
  if (!vision) lines.push("[Current model does not support images. The image will be omitted from this request.]");
  const text = lines.join("\n");
  const note = { type: "text" as const, text };
  if (!image) return { content: [note], details: undefined, structuredContent: text };
  const block = { type: "image" as const, data: image.data, mimeType: image.mimeType };
  return { content: [note, block], details: undefined, structuredContent: { ...block, note: text } };
}
