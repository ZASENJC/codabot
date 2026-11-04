import { readFile, stat } from "@coda/file";
import { detectMimeType, maxMediaSize } from "@coda/media/assets";
import type { MediaInput } from "@coda/providers";
import type { MediaReference } from "@coda/media/types";
import { t } from "@/lib/i18n";
import { resolveWorkspacePath } from "@/utils/workspace/files";

export async function readReference(directory: string, reference: MediaReference, mediaType: string, signal?: AbortSignal): Promise<Extract<MediaInput, { type: "base64" }>> {
  signal?.throwIfAborted();
  const { path } = await resolveWorkspacePath(directory, reference.path);
  const info = await stat(path);
  if (!info.isFile() || info.size > maxMediaSize) throw Object.assign(new Error("参考媒体须为不超过 100 MB 的文件"), { status: 400 });
  const bytes = await readFile(path, { signal });
  if (!bytes.length || bytes.length > maxMediaSize) throw Object.assign(new Error("参考媒体为空或超过 100 MB"), { status: 400 });
  const mimeType = detectMimeType(bytes, reference.mimeType);
  if (!mimeType.startsWith(`${mediaType}/`)) throw Object.assign(new Error(t`参考媒体类型须为 ${mediaType}`), { status: 400 });
  return { type: "base64", data: bytes.toString("base64"), mimeType, name: reference.path };
}
