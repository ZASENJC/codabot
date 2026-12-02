// Cloudflare R2 单入口附件存储模块：Worker 内仅本文件允许访问 env.BUCKET。
// Bucket 保持私有，对象键固定为 spaces/<spaceId>/attachments/<attachmentId>，不设置对象 ACL，
// 不透传原始文件名到对象键，下载强制使用附件安全头并禁止 SVG/HTML/可执行文件内联执行。

import { newId, sha256Hex } from "./crypto";
import { ApiError, baseSecurityHeaders } from "./http";
import type { AttachmentOwnerType, D1Database, Env, R2Bucket } from "./workerTypes";

export const maxAdminAttachmentBytes = 20 * 1024 * 1024;

const allowedExtensionMimes: Readonly<Record<string, readonly string[]>> = {
  ".png": ["image/png"],
  ".jpg": ["image/jpeg", "image/pjpeg"],
  ".jpeg": ["image/jpeg", "image/pjpeg"],
  ".webp": ["image/webp"],
  ".gif": ["image/gif"],
  ".pdf": ["application/pdf"],
  ".txt": ["text/plain"],
  ".md": ["text/markdown", "text/x-markdown", "text/plain"],
  ".csv": ["text/csv", "application/csv", "application/vnd.ms-excel", "text/plain"],
  ".json": ["application/json", "text/json", "text/plain"],
  ".doc": ["application/msword"],
  ".docx": ["application/vnd.openxmlformats-officedocument.wordprocessingml.document"],
  ".xls": ["application/vnd.ms-excel"],
  ".xlsx": ["application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"],
  ".ppt": ["application/vnd.ms-powerpoint"],
  ".pptx": ["application/vnd.openxmlformats-officedocument.presentationml.presentation"],
  ".odt": ["application/vnd.oasis.opendocument.text"],
  ".ods": ["application/vnd.oasis.opendocument.spreadsheet"],
  ".odp": ["application/vnd.oasis.opendocument.presentation"],
  ".zip": ["application/zip", "application/x-zip-compressed", "multipart/x-zip"],
};

const allowedMimeTypes = new Set<string>([
  "application/octet-stream",
  ...Object.values(allowedExtensionMimes).flat(),
]);

const blockedExtensions = new Set([
  ".exe",
  ".dll",
  ".bat",
  ".cmd",
  ".sh",
  ".msi",
  ".app",
  ".scr",
  ".vbs",
  ".js",
  ".mjs",
  ".cjs",
  ".ts",
  ".html",
  ".htm",
  ".xhtml",
  ".svg",
  ".xml",
  ".php",
  ".jsp",
  ".py",
  ".rb",
  ".pl",
  ".jar",
  ".ps1",
]);

const blockedMimeTypes = new Set([
  "text/html",
  "application/xhtml+xml",
  "image/svg+xml",
  "application/javascript",
  "text/javascript",
  "application/ecmascript",
  "text/xml",
  "application/xml",
  "application/x-msdownload",
  "application/x-sh",
  "application/x-executable",
]);

export interface AttachmentRecord {
  id: string;
  spaceId: string;
  ownerType: AttachmentOwnerType;
  ownerId: string;
  fileName: string;
  mime: string;
  sizeBytes: number;
  sha256: string;
  storageKey: string;
  createdBy: string;
  createdAt: number;
}

export function isR2Enabled(env: Env): boolean {
  return Boolean(env.BUCKET);
}

function requireBucket(env: Env): R2Bucket {
  if (!env.BUCKET) {
    throw new ApiError(503, "当前工作空间未绑定 R2 存储桶，仅支持纯文本模式", { r2Enabled: false });
  }
  return env.BUCKET;
}

function sanitizeFileName(rawName: string): string {
  const base = rawName.split(/[\\/]/).pop() ?? "file";
  const cleaned = base.replace(/[\r\n\0"<>|?*]/g, "_").trim();
  if (!cleaned) return "attachment.bin";
  return cleaned.slice(0, 180);
}

function validateSafeFile(fileName: string, rawMime: string): string {
  const lowerName = fileName.toLowerCase();
  const dotIdx = lowerName.lastIndexOf(".");
  if (dotIdx <= 0 || dotIdx === lowerName.length - 1) {
    throw new ApiError(400, "附件必须包含受支持的安全文件扩展名");
  }
  const ext = lowerName.slice(dotIdx);
  if (blockedExtensions.has(ext)) {
    throw new ApiError(400, `不允许上传此扩展名文件: ${ext}`);
  }
  const expectedMimes = allowedExtensionMimes[ext];
  if (!expectedMimes) {
    throw new ApiError(400, `不支持此扩展名附件: ${ext}`);
  }
  const normalizedMime = (rawMime.split(";")[0] ?? "").trim().toLowerCase() || "application/octet-stream";
  if (blockedMimeTypes.has(normalizedMime)) {
    throw new ApiError(400, `不允许上传此 MIME 类型文件: ${normalizedMime}`);
  }
  if (!allowedMimeTypes.has(normalizedMime)) {
    throw new ApiError(400, `不支持此 MIME 类型附件: ${normalizedMime}`);
  }
  if (normalizedMime !== "application/octet-stream" && !expectedMimes.includes(normalizedMime)) {
    throw new ApiError(400, `附件扩展名 (${ext}) 与 MIME 类型 (${normalizedMime}) 不匹配`);
  }
  return normalizedMime;
}

function buildStorageKey(spaceId: string, attachmentId: string): string {
  return `spaces/${spaceId}/attachments/${attachmentId}`;
}

function buildContentDisposition(fileName: string): string {
  const asciiFallback = fileName.replace(/[^\x20-\x7e]/g, "_").replace(/["\\]/g, "_");
  const encoded = encodeURIComponent(fileName).replace(/[!'()*]/g, ch => `%${ch.charCodeAt(0).toString(16).toUpperCase()}`);
  return `attachment; filename="${asciiFallback}"; filename*=UTF-8''${encoded}`;
}

export async function uploadAttachment(
  db: D1Database,
  env: Env,
  params: {
    spaceId: string;
    ownerType: AttachmentOwnerType;
    ownerId: string;
    file: File;
    maxBytes: number;
    createdBy: string;
  },
): Promise<AttachmentRecord> {
  const bucket = requireBucket(env);
  const fileName = sanitizeFileName(params.file.name || "attachment.bin");
  const mime = validateSafeFile(fileName, params.file.type || "application/octet-stream");

  if (params.file.size <= 0) {
    throw new ApiError(400, "附件不能为空");
  }
  if (params.file.size > params.maxBytes) {
    throw new ApiError(413, `附件大小超过限制 (${params.maxBytes} 字节)`);
  }

  const buffer = await params.file.arrayBuffer();
  if (buffer.byteLength <= 0 || buffer.byteLength > params.maxBytes) {
    throw new ApiError(413, `附件大小超过限制 (${params.maxBytes} 字节)`);
  }

  const sha256 = await sha256Hex(buffer);
  const id = newId("att");
  const storageKey = buildStorageKey(params.spaceId, id);
  const createdAt = Date.now();

  await bucket.put(storageKey, buffer, {
    httpMetadata: { contentType: mime },
  });

  try {
    await db
      .prepare(
        `INSERT INTO attachments (
          id, spaceId, ownerType, ownerId, fileName, mime, sizeBytes, sha256, storageKey, createdBy, createdAt
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      )
      .bind(
        id,
        params.spaceId,
        params.ownerType,
        params.ownerId,
        fileName,
        mime,
        buffer.byteLength,
        sha256,
        storageKey,
        params.createdBy,
        createdAt,
      )
      .run();
  } catch (err) {
    try {
      await bucket.delete(storageKey);
    } catch {
      // 尽量清理孤儿对象
    }
    throw err;
  }

  return {
    id,
    spaceId: params.spaceId,
    ownerType: params.ownerType,
    ownerId: params.ownerId,
    fileName,
    mime,
    sizeBytes: buffer.byteLength,
    sha256,
    storageKey,
    createdBy: params.createdBy,
    createdAt,
  };
}

export async function deleteAttachments(
  db: D1Database,
  env: Env,
  items: readonly { id: string; storageKey: string }[],
): Promise<void> {
  if (items.length === 0) return;
  for (const item of items) {
    try {
      await db.prepare("DELETE FROM attachments WHERE id = ?").bind(item.id).run();
    } catch {
      // 尽量清理孤儿附件元数据
    }
    if (env.BUCKET) {
      try {
        await env.BUCKET.delete(item.storageKey);
      } catch {
        // 尽量清理孤儿 R2 对象
      }
    }
  }
}

export async function readAttachmentResponse(
  request: Request,
  env: Env,
  db: D1Database,
  attachmentId: string,
): Promise<Response> {
  const bucket = requireBucket(env);
  const row = await db
    .prepare(
      "SELECT id, spaceId, ownerType, ownerId, fileName, mime, sizeBytes, sha256, storageKey, createdBy, createdAt FROM attachments WHERE id = ? LIMIT 1",
    )
    .bind(attachmentId)
    .first<AttachmentRecord>();

  if (!row) {
    throw new ApiError(404, "附件不存在");
  }

  const normalizedRowMime = (row.mime.split(";")[0] ?? "").trim().toLowerCase();
  const safeMime =
    !blockedMimeTypes.has(normalizedRowMime) && allowedMimeTypes.has(normalizedRowMime)
      ? normalizedRowMime
      : "application/octet-stream";

  const rangeHeader = request.headers.get("Range");
  if (rangeHeader) {
    const match = /^bytes=(\d*)-(\d*)$/i.exec(rangeHeader.trim());
    if (!match) {
      return new Response("Invalid Range", {
        status: 416,
        headers: {
          "Content-Range": `bytes */${row.sizeBytes}`,
          ...baseSecurityHeaders,
        },
      });
    }
    const startRaw = match[1];
    const endRaw = match[2];
    let offset = 0;
    let end = row.sizeBytes - 1;
    if (startRaw && endRaw) {
      offset = Number(startRaw);
      end = Math.min(Number(endRaw), row.sizeBytes - 1);
    } else if (startRaw) {
      offset = Number(startRaw);
    } else if (endRaw) {
      const suffixLen = Number(endRaw);
      offset = Math.max(0, row.sizeBytes - suffixLen);
    } else {
      return new Response("Invalid Range", {
        status: 416,
        headers: {
          "Content-Range": `bytes */${row.sizeBytes}`,
          ...baseSecurityHeaders,
        },
      });
    }

    if (!Number.isFinite(offset) || !Number.isFinite(end) || offset < 0 || offset > end || offset >= row.sizeBytes) {
      return new Response("Range Not Satisfiable", {
        status: 416,
        headers: {
          "Content-Range": `bytes */${row.sizeBytes}`,
          ...baseSecurityHeaders,
        },
      });
    }

    const length = end - offset + 1;
    const obj = await bucket.get(row.storageKey, { range: { offset, length } });
    if (!obj) {
      throw new ApiError(404, "附件底层对象不存在");
    }

    return new Response(obj.body, {
      status: 206,
      headers: {
        "Content-Type": safeMime,
        "Content-Length": String(length),
        "Content-Range": `bytes ${offset}-${end}/${row.sizeBytes}`,
        "Accept-Ranges": "bytes",
        "Content-Disposition": buildContentDisposition(row.fileName),
        "Cache-Control": "private, no-store",
        ...baseSecurityHeaders,
      },
    });
  }

  const obj = await bucket.get(row.storageKey);
  if (!obj) {
    throw new ApiError(404, "附件底层对象不存在");
  }

  return new Response(obj.body, {
    status: 200,
    headers: {
      "Content-Type": safeMime,
      "Content-Length": String(obj.size),
      "Accept-Ranges": "bytes",
      "Content-Disposition": buildContentDisposition(row.fileName),
      "Cache-Control": "private, no-store",
      ...baseSecurityHeaders,
    },
  });
}
