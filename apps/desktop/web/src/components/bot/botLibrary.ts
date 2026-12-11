import type { AgentMessage } from "@/components/agent/types";
import { parseMarkdownLink, resolveDialogFile, type ResolvedDialogFile } from "@/lib/codaFiles";
import { findBot } from "./botState";

// 资料库：对话里出现过的文件。主人上传的附件，Coda 用文件工具成功读过、写过、改过的文件，以及它生成的图片、视频、音频。
export type LibraryAction = "attachment" | "write" | "edit" | "read" | "generate";
export type LibraryFile = {
  key: string;
  path: string;
  displayPath: string;
  name: string;
  action: LibraryAction;
  resolved?: ResolvedDialogFile;
};

export const libraryActionLabel: Record<LibraryAction, string> = { attachment: "上传", write: "写入", edit: "修改", read: "读取", generate: "生成" };
const toolActions: Record<string, LibraryAction | undefined> = { write: "write", edit: "edit", read: "read" };
const generationTools = new Set(["generateImage", "generateVideo", "generateAudio"]);
// ACT: 会话接口只返回工具结果的文本，产物路径从内置工具 mediaGeneration 写的这一行取；要结构化时让接口带上 details。
const generatedFileLine = /^工作区文件：(.+)$/gm;
const downloadedImageLine = /^图片已保存到工作区：(.+)$/gm;
const markdownLinkPattern = /!?\[[^\]]*\]\((?:<([^>\n]+)>|([^)\s]+))\)/g;

// 同一文件只列一次，写明最近一次对它做了什么；最近用到的排在前面。
export function libraryOf(messages: AgentMessage[], directory?: string, storeId?: string, workspace?: string): LibraryFile[] {
  const files = new Map<string, LibraryFile>();
  for (const message of [...messages].reverse()) {
    const speaker = message.memberSpeaker;
    const speakerBot = speaker ? findBot(speaker.file) : undefined;
    const messageStoreId = speaker ? (speakerBot?.storeId ?? speaker.storeId ?? storeId) : storeId;
    const messageWorkspace = speaker ? speakerBot?.workspace : workspace;
    const add = (rawPath: unknown, action: LibraryAction, name?: string, forceHome = false) => {
      if (typeof rawPath !== "string" || !rawPath.trim()) return;
      const effectiveWorkspace = forceHome ? undefined : messageWorkspace;
      const effectiveStoreId = forceHome ? undefined : messageStoreId;
      const resolved = resolveDialogFile(rawPath, {
        directory,
        workspace: effectiveWorkspace,
        storeId: effectiveStoreId,
      });
      const key = resolved ? resolved.absolutePath : rawPath.replaceAll("\\", "/");
      if (files.has(key)) return;
      const relPath = resolved ? resolved.path : rawPath.replaceAll("\\", "/");
      files.set(key, {
        key,
        path: relPath,
        displayPath: resolved && effectiveWorkspace && resolved.directory === effectiveWorkspace ? relPath : (resolved?.path ?? relPath),
        name: name || relPath.split(/[\\/]/).pop() || relPath,
        action,
        resolved,
      });
    };
    if (message.role === "assistant") {
      const textChunks = message.parts?.length
        ? message.parts
          .filter((part): part is Extract<typeof part, { type: "text" }> => part.type === "text" && Boolean(part.content))
          .map(part => part.content)
        : (message.content ? [message.content] : []);
      for (const chunk of [...textChunks].reverse()) {
        for (const match of [...chunk.matchAll(markdownLinkPattern)].reverse()) {
          const rawUrl = match[1] ?? match[2];
          if (!rawUrl) continue;
          const parsed = parseMarkdownLink(rawUrl);
          if (parsed.kind === "local" && /\.[A-Za-z0-9]{1,12}$/.test(parsed.path)) {
            add(parsed.path, "generate");
          }
        }
      }
    }
    for (const part of [...(message.parts ?? [])].reverse()) {
      if (part.type !== "tool" || part.tool.status !== "success") continue;
      const action = toolActions[part.tool.name];
      if (action) add(part.tool.args?.path, action);
      if (part.tool.name === "copyBotFile") {
        let copiedTarget: unknown;
        if (typeof part.tool.result === "string") {
          try { copiedTarget = (JSON.parse(part.tool.result) as { targetPath?: unknown }).targetPath; }
          catch { /* 忽略非 JSON */ }
        }
        add(copiedTarget ?? part.tool.args?.targetPath ?? part.tool.args?.sourcePath, "write");
      }
      if (part.tool.name === "workspaceFiles") {
        const fileAct = part.tool.args?.action;
        if (fileAct === "writeBinary") add(part.tool.args?.path, "write");
        else if (fileAct === "rename") add(part.tool.args?.target ?? part.tool.args?.path, "edit");
      }
      if (part.tool.name === "downloadImage" && typeof part.tool.result === "string") {
        for (const [, path] of [...part.tool.result.matchAll(downloadedImageLine)].reverse()) add(path, "write", undefined, true);
      }
      if (generationTools.has(part.tool.name) && typeof part.tool.result === "string") {
        for (const [, path] of [...part.tool.result.matchAll(generatedFileLine)].reverse()) add(path, "generate", undefined, true);
      }
    }
    for (const attachment of [...(message.attachments ?? [])].reverse()) add(attachment.path, "attachment", attachment.name, true);
  }
  return [...files.values()];
}
