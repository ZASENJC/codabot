import { createHash } from "node:crypto";
import { basename, extname } from "node:path";
import { Readable } from "node:stream";
import { createReadStream, lstat, open } from "@coda/file";
import { detectMimeType, isSupportedMediaMime, normalizeMediaMime } from "@coda/media/assets";
import type { MediaType } from "@coda/media/types";
import { z } from "zod";
import type { TenantId } from "@coda/contracts/projectManifest";
import * as desktopAccount from "@/utils/desktop/account";
import { readDesktopManifestAllowOffline } from "@/utils/desktop/manifest";
import { resolveWorkspacePath } from "@/utils/workspace/files";

export type DesktopCloudAsset = {
  id: string; projectId: string; name: string; mimeType: string; size: number;
  kind: "input" | "generated" | "export"; clientRef: string | null; createdAt: number;
};

const extensionMimes: Record<string, string> = {
  png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", webp: "image/webp", gif: "image/gif", avif: "image/avif", bmp: "image/bmp", tif: "image/tiff", tiff: "image/tiff",
  mp4: "video/mp4", webm: "video/webm", mov: "video/quicktime", ogv: "video/ogg",
  mp3: "audio/mpeg", wav: "audio/wav", ogg: "audio/ogg", flac: "audio/flac", aac: "audio/aac", m4a: "audio/mp4", opus: "audio/opus", pcm: "audio/pcm",
};

function contentUuid(projectId: string, path: string, kind: "input" | "export", digest: string) {
  const bytes = createHash("sha256").update(`coda-desktop-upload\0${projectId}\0${path}\0${kind}\0${digest}`).digest().subarray(0, 16);
  bytes[6] = (bytes[6]! & 0x0f) | 0x80;
  bytes[8] = (bytes[8]! & 0x3f) | 0x80;
  const hex = bytes.toString("hex");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

async function hashFile(path: string) {
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(path)) hash.update(chunk as Buffer);
  return hash.digest("hex");
}

export async function uploadDesktopFile(input: {
  directory: string; path: string; siteId: TenantId; projectId: string;
  kind: "input" | "export"; clientRef?: string; signal?: AbortSignal;
}) {
  const project = await readDesktopManifestAllowOffline(input.directory, input.projectId);
  if (project.origin === "cloud" && (!project.boundSiteId || !project.userId)) throw Object.assign(new Error("工程尚未完成站点绑定，不能进行联网生产"), { status: 409 });
  if (project.origin === "cloud" && project.siteId !== input.siteId) throw Object.assign(new Error("本地工程与请求站点不一致"), { status: 409 });
  const target = await resolveWorkspacePath(input.directory, input.path);
  const before = await lstat(target.path);
  if (!before.isFile() || before.isSymbolicLink()) throw Object.assign(new Error("只能上传工作区内的普通文件"), { status: 403 });
  if (!before.size) throw Object.assign(new Error("不能上传空文件"), { status: 413 });
  const handle = await open(target.path, "r");
  let header: Buffer;
  try {
    header = Buffer.alloc(Math.min(64, before.size));
    const { bytesRead } = await handle.read(header, 0, header.byteLength, 0);
    if (bytesRead !== header.byteLength) throw new Error("无法读取完整文件头");
  } finally { await handle.close(); }
  const fallback = extensionMimes[extname(target.path).slice(1).toLowerCase()] ?? "application/octet-stream";
  const mimeType = normalizeMediaMime(detectMimeType(header, fallback));
  const mediaType = mimeType.split("/", 1)[0] as MediaType;
  if (!["image", "video", "audio"].includes(mediaType) || !isSupportedMediaMime(mimeType, mediaType)) {
    throw Object.assign(new Error("只支持可识别的图片、视频和音频文件"), { status: 415 });
  }
  const digest = await hashFile(target.path);
  const after = await lstat(target.path);
  if (!after.isFile() || after.isSymbolicLink() || after.size !== before.size || after.mtimeMs !== before.mtimeMs) {
    throw Object.assign(new Error("文件在上传准备期间发生变化，请重试"), { status: 409 });
  }
  const normalizedPath = input.path.replaceAll("\\", "/");
  const clientRef = input.clientRef ? z.uuid().parse(input.clientRef) : contentUuid(input.projectId, normalizedPath, input.kind, digest);
  const stream = createReadStream(target.path);
  try {
    return await desktopAccount.cloudJson<DesktopCloudAsset>(input.siteId, "assetUpload", {
      query: { projectId: input.projectId, name: basename(target.path), mimeType, kind: input.kind, clientRef },
      binary: { body: Readable.toWeb(stream) as unknown as NonNullable<RequestInit["body"]>, length: before.size },
      signal: input.signal,
    });
  } finally { stream.destroy(); }
}
