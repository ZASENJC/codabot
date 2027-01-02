import { setTimeout } from "node:timers/promises";
import type { RequestHandler } from "express";
import { z } from "zod";
import { detectMimeType } from "@coda/media/assets";
import { encodeCompatMultipart } from "@coda/providers/compat";
import type { MediaInput } from "@coda/providers/types";
import { referenceError, referenceKind, type ReferenceKind } from "../src/references";
import { gateway, reject } from "./auth";
import { query, relay, type Payer } from "./sources";

export type Reference = Extract<MediaInput, { type: "binary" }> & { kind: ReferenceKind };

// MP4 的 ftyp 品牌可以被音频和视频共用。只读轨道头，跳过 mdat 等媒体数据。
function audioOnlyMp4(data: Uint8Array) {
  const bytes = Buffer.from(data.buffer, data.byteOffset, data.byteLength);
  const path = ["moov", "trak", "mdia", "hdlr"];
  let audio = false;
  let remaining = 4096;
  function scan(offset: number, end: number, depth: number): boolean {
    while (offset < end) {
      if (--remaining < 0 || end - offset < 8) return false;
      const type = bytes.toString("latin1", offset + 4, offset + 8);
      let size = bytes.readUInt32BE(offset);
      const header = size === 1 ? 16 : 8;
      if (end - offset < header) return false;
      if (size === 1) size = Number(bytes.readBigUInt64BE(offset + 8));
      else if (!size) size = end - offset;
      if (size < header || size > end - offset) return false;
      if (type === path[depth]) {
        const body = offset + header;
        if (type === "hdlr") {
          if (size < header + 12) return false;
          const handler = bytes.toString("latin1", body + 8, body + 12);
          if (handler === "vide") return false;
          if (handler === "soun") audio = true;
        } else if (!scan(body, offset + size, depth + 1)) return false;
      }
      offset += size;
    }
    return true;
  }
  return scan(0, bytes.length, 0) && audio;
}

export const readReferences: RequestHandler = async (req, res, next) => {
  if (!req.is("multipart/form-data")) return next();
  let form: FormData;
  try {
    form = await new Response(req.body, { headers: { "content-type": req.get("content-type")! } }).formData();
    const payload = form.get("payload");
    if (typeof payload !== "string" || payload.length > 65536 || form.getAll("payload").length !== 1) {
      reject(400, "缺少生成参数");
    }
    req.body = JSON.parse(payload);
  } catch {
    reject(400, "素材或生成参数格式无效");
  }
  if (req.body?.images !== undefined) reject(400, "请使用同一种素材提交格式");
  const files = form.getAll("reference").map(item => {
    if (typeof item === "string") reject(400, "请选择参考素材");
    return item;
  });
  if (!files.length) reject(400, "请选择参考素材");
  // Bun 解析表单时不保留素材声明的类型，一律按内容识别。
  const references: Reference[] = [];
  for (const file of files) {
    const data = new Uint8Array(await file.arrayBuffer());
    const detected = detectMimeType(data, "");
    const mp4 = detected === "video/mp4" || detected === "audio/mp4";
    const mimeType = mp4 && audioOnlyMp4(data) ? "audio/mp4" : mp4 ? "video/mp4" : detected;
    const kind = referenceKind(mimeType);
    if (!kind) reject(400, "请选择支持的图片、音频或视频文件");
    references.push({ type: "binary", mimeType, data, kind });
  }
  const error = referenceError(references.map(({ mimeType, data }) => ({ type: mimeType, size: data.length })), req.body?.kind);
  if (error) reject(400, error);
  res.locals.references = references;
  next();
};

const uploadResponse = z.object({
  source_id: z.string().regex(/^msrc_[0-9a-f]{32}$/),
  request_id: z.uuid(),
  state: z.enum(["ready", "uploading", "failed"]),
});

// 音源归上传它的账号，要和生成用同一个付款账号。
export async function uploadAudio(payer: Payer, audio: Reference, requestId: string) {
  const { signal } = payer.session.lifetime;
  const body = encodeCompatMultipart([["request_id", requestId]], [{
    name: "file", filename: "source." + audio.mimeType.split("/")[1], contentType: audio.mimeType, bytes: audio.data,
  }]);
  const response = await relay(payer, gateway + "/v1/music/sources", {
    method: "POST",
    headers: { "Idempotency-Key": requestId, "Content-Type": body.contentType },
    body: body.bytes, signal, redirect: "error",
  });
  if (!response.ok) {
    await response.body?.cancel();
    reject(response.status, "音频上传失败，请核对音源格式、时长与账号权限");
  }
  const deadline = Date.now() + 120000;
  let receipt = uploadResponse.parse(await response.json());
  const uploadId = receipt.source_id;
  while (true) {
    if (receipt.request_id !== requestId || receipt.source_id !== uploadId) reject(502, "音频来源回执不匹配");
    if (receipt.state === "ready") return { kind: "upload" as const, uploadId };
    if (receipt.state === "failed") reject(400, "网关无法处理参考音频");
    if (Date.now() >= deadline) reject(504, "音频来源等待超时，生成请求尚未发出");
    await setTimeout(2000, undefined, { signal });
    receipt = uploadResponse.parse(await query(payer, "/v1/music/sources/" + uploadId));
  }
}
