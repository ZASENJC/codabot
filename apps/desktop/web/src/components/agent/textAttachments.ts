import { translate } from "@coda/i18n";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import type { AgentAttachment } from "./types";
import { decodeTextFile, getReadableFileMimeType } from "@coda/contracts/documentFormats";

export function createPastedTextFile(text: string): File | undefined {
  if (text.length <= 2000 && text.split(/\r\n|\r|\n/).length <= 30) return;
  if (text.length > 100000) throw new Error(translate("文本附件不能超过 100000 字符"));
  const file = new File([text], `${translate("粘贴文本")}.txt`, { type: "text/plain" });
  if (file.size > 400000) throw new Error(translate("文本附件不能超过 400000 字节"));
  return file;
}

export async function readTextAttachment(attachment: AgentAttachment, directory?: string) {
  if (attachment.file) return decodeTextFile(new Uint8Array(await attachment.file.arrayBuffer()));
  if (!directory) throw new Error(translate("请先打开项目"));
  return decodeTextFile(new Uint8Array(await useWorkspaceFiles(directory).read(attachment.path)));
}

/** 输入框附件的统一准入：单聊与群聊共用。通过时返回规范化的 MIME，不通过时返回提示文字。 */
export function checkDraftAttachment(file: File): { mimeType: string } | { error: string } {
  const readableMimeType = getReadableFileMimeType(file.name, file.type);
  const mimeType = readableMimeType ?? file.type.split(";")[0]!.trim().toLowerCase();
  if (!readableMimeType && !/^(image|video|audio)\//.test(mimeType)) return { error: "只支持图片、视频、音频和受支持的文本或文档文件" };
  if (!file.size || file.size > 100 * 1024 * 1024) return { error: "附件不能为空且不能超过 100 MB" };
  if (mimeType === "text/plain" && file.size > 400000) return { error: "文本附件不能超过 400000 字节" };
  return { mimeType };
}
