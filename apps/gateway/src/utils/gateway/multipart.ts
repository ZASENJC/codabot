import type { Request } from "express";

// multipart/form-data 请求的读取与分段：只做边界与头部的结构校验，字段含义由各处理器校验。
// 出错一律 400/413 且不计费（请求尚未预扣）。

// filename 只保留安全的扩展名部分（如 audio.mp3），contentType 只保留合法的 MIME 值，其余丢弃。
export type MultipartPart = { name: string; isFile: boolean; filename?: string; contentType?: string; content: Buffer };

export function badMultipartRequest(message: string, status = 400, code = "invalid_request"): never {
  throw Object.assign(new Error(message), { status, code, noCharge: true, upstreamNotAccepted: true });
}

export function extractMultipartBoundary(contentTypeHeader: string | undefined): string {
  if (!contentTypeHeader || !/^multipart\/form-data\s*;/i.test(contentTypeHeader)) {
    badMultipartRequest("请求必须使用 multipart/form-data 格式");
  }
  const match = /(?:^|;)\s*boundary=(?:"([^"\r\n]{1,200})"|([^;\s\r\n]{1,200}))/i.exec(contentTypeHeader);
  const boundary = (match?.[1] ?? match?.[2] ?? "").trim();
  if (!boundary) badMultipartRequest("缺少有效的 multipart boundary 参数");
  return boundary;
}

export async function readMultipartRequestBuffer(req: Request, maxBytes: number): Promise<Buffer> {
  const declaredLength = Number(req.headers["content-length"]);
  if (Number.isFinite(declaredLength) && declaredLength > maxBytes) {
    badMultipartRequest("上传内容总大小超出上限", 413, "payload_too_large");
  }
  if (Buffer.isBuffer(req.body)) {
    if (req.body.byteLength > maxBytes) badMultipartRequest("上传内容总大小超出上限", 413, "payload_too_large");
    return req.body;
  }
  const chunks: Buffer[] = [];
  let total = 0;
  try {
    for await (const chunk of req) {
      const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk as Uint8Array);
      total += buf.byteLength;
      if (total > maxBytes) badMultipartRequest("上传内容总大小超出上限", 413, "payload_too_large");
      chunks.push(buf);
    }
  } catch (error) {
    if ((error as { status?: number })?.status) throw error;
    badMultipartRequest("读取请求体失败");
  }
  if (req.aborted || !req.complete) badMultipartRequest("请求上传中断");
  if (!total) badMultipartRequest("请求体为空");
  return Buffer.concat(chunks, total);
}

function parsePartHeaders(headerText: string): Omit<MultipartPart, "content"> {
  const lines = headerText.split("\r\n");
  const dispositionLine = lines.find(line => /^content-disposition\s*:/i.test(line));
  if (!dispositionLine) badMultipartRequest("multipart 分段缺少 Content-Disposition");
  const value = dispositionLine.slice(dispositionLine.indexOf(":") + 1).trim();
  if (!/^form-data(?:\s*;|$)/i.test(value)) badMultipartRequest("multipart Content-Disposition 必须为 form-data");
  const nameMatch = /(?:^|;)\s*name=(?:"([^"\r\n]+)"|([^;\s\r\n]+))/i.exec(value);
  const name = (nameMatch?.[1] ?? nameMatch?.[2] ?? "").trim();
  if (!name) badMultipartRequest("multipart 分段缺少字段名");
  const isFile = /(?:^|;)\s*filename\*?=/i.test(value);
  const ext = /(?:^|;)\s*filename="?[^";\r\n]*\.([A-Za-z0-9]{1,8})"?\s*(?:;|$)/i.exec(value)?.[1]?.toLowerCase();
  const typeLine = lines.find(line => /^content-type\s*:/i.test(line));
  const contentType = typeLine?.slice(typeLine.indexOf(":") + 1).trim().toLowerCase();
  return {
    name,
    isFile,
    ...(isFile && ext ? { filename: `file.${ext}` } : {}),
    ...(isFile && contentType && /^[a-z0-9.+-]+\/[a-z0-9.+-]+$/.test(contentType) ? { contentType } : {}),
  };
}

export function splitMultipart(raw: Buffer, boundary: string, maxParts = 32): MultipartPart[] {
  const dashBoundary = Buffer.from(`--${boundary}`, "utf8");
  const crlfDashBoundary = Buffer.from(`\r\n--${boundary}`, "utf8");
  const headerSep = Buffer.from("\r\n\r\n", "utf8");

  let pos = raw.indexOf(dashBoundary);
  if (pos < 0 || (pos > 0 && (pos < 2 || raw[pos - 2] !== 13 || raw[pos - 1] !== 10))) {
    badMultipartRequest("multipart 请求体边界无效");
  }
  pos += dashBoundary.length;

  const parts: MultipartPart[] = [];
  while (pos < raw.byteLength) {
    if (raw[pos] === 45 && raw[pos + 1] === 45) {
      const after = pos + 2;
      if (after === raw.byteLength || (raw[after] === 13 && raw[after + 1] === 10)) return parts;
    }
    if (raw[pos] !== 13 || raw[pos + 1] !== 10) badMultipartRequest("multipart 分段边界格式无效");
    pos += 2;
    if (parts.length >= maxParts) badMultipartRequest("multipart 分段数量超出上限");

    const headerEnd = raw.indexOf(headerSep, pos);
    if (headerEnd < 0 || headerEnd - pos > 8192) badMultipartRequest("multipart 分段头部无效或过长");
    const disposition = parsePartHeaders(raw.subarray(pos, headerEnd).toString("utf8"));
    const contentStart = headerEnd + 4;
    const nextBoundary = raw.indexOf(crlfDashBoundary, contentStart);
    if (nextBoundary < 0) badMultipartRequest("multipart 请求体不完整");
    parts.push({ ...disposition, content: raw.subarray(contentStart, nextBoundary) });
    pos = nextBoundary + 2 + dashBoundary.length;
  }
  badMultipartRequest("multipart 请求体缺少结束边界");
}
