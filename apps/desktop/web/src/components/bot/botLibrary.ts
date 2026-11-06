import { botSharedDirectory, isBotStoreId } from "@coda/bot";
import type { AgentMessage } from "@/components/agent/types";

// 资料库：对话里出现过的文件。主人上传的附件，Coda 用文件工具成功读过、写过、改过的文件，以及它生成的图片、视频、音频。
export type LibraryAction = "attachment" | "write" | "edit" | "read" | "generate";
export type LibraryFile = { path: string; name: string; action: LibraryAction };

export const libraryActionLabel: Record<LibraryAction, string> = { attachment: "上传", write: "写入", edit: "修改", read: "读取", generate: "生成" };
const toolActions: Record<string, LibraryAction | undefined> = { write: "write", edit: "edit", read: "read" };
const generationTools = new Set(["generateImage", "generateVideo", "generateAudio"]);
// ACT: 会话接口只返回工具结果的文本，产物路径从 packages/tools/mediaGeneration 写的这一行取；要结构化时让接口带上 details。
const generatedFileLine = /^工作区文件：(.+)$/gm;

// 工作区内的绝对路径或专属目录相对路径统一换算为 ~/.coda 下的相对路径，供文件读取接口寻址。
function inWorkspace(directory: string | undefined, path: string, storeId?: string) {
  const base = directory?.replaceAll("\\", "/").replace(/\/+$/, "");
  const normalized = path.replaceAll("\\", "/").replace(/^(?:\.\/)+/, "");
  const rel = base && normalized.startsWith(`${base}/`) ? normalized.slice(base.length + 1) : normalized;
  if (!storeId || rel.startsWith("/")) return rel;
  const clean = rel.replace(/^\.\.\//, "");
  const first = clean.split("/")[0] ?? "";
  if (first === botSharedDirectory || first === "assets" || first === "skill" || isBotStoreId(first)) return clean;
  return `${storeId}/${rel}`;
}

// 同一文件只列一次，写明最近一次对它做了什么；最近用到的排在前面。
export function libraryOf(messages: AgentMessage[], directory?: string, storeId?: string): LibraryFile[] {
  const files = new Map<string, LibraryFile>();
  const add = (rawPath: unknown, action: LibraryAction, name?: string) => {
    if (typeof rawPath !== "string" || !rawPath) return;
    const path = inWorkspace(directory, rawPath, storeId);
    if (!files.has(path)) files.set(path, { path, name: name || path.split(/[\\/]/).pop() || path, action });
  };
  for (const message of [...messages].reverse()) {
    for (const part of [...(message.parts ?? [])].reverse()) {
      if (part.type !== "tool" || part.tool.status !== "success") continue;
      const action = toolActions[part.tool.name];
      if (action) add(part.tool.args?.path, action);
      if (part.tool.name === "copyBotFile") add(part.tool.args?.targetPath ?? part.tool.args?.sourcePath, "write");
      if (generationTools.has(part.tool.name) && typeof part.tool.result === "string") {
        for (const [, path] of [...part.tool.result.matchAll(generatedFileLine)].reverse()) add(path, "generate");
      }
    }
    for (const attachment of [...(message.attachments ?? [])].reverse()) add(attachment.path, "attachment", attachment.name);
  }
  return [...files.values()];
}
