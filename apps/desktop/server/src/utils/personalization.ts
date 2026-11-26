import { t, translateMessage } from "@/lib/i18n";
import { createHash } from "node:crypto";
import { lstat, mkdir, readFile, realpath } from "@coda/file";
import { dirname, join } from "node:path";
import { usesNativeMemory, memoryDocument, memoryNickname } from "./memoryStore";
import conf from "@/utils/conf";
import { resolveWorkspacePath, withWorkspaceFileLock, writeWorkspaceFile } from "@/utils/workspace/files";

export const personalizationDocuments = ["memory", "agents", "persona"] as const;
export type PersonalizationDocument = (typeof personalizationDocuments)[number];

const documents = { memory: "memories/memory.md", agents: "AGENTS.md", persona: "persona.md" };
const labels = { memory: "全局记忆", agents: "全局 AGENTS.md", persona: "Coda 人设" };
export const maxDocumentLength = 20000;
// 主人的置顶记忆会进每次对话的提示词：模型写入时不能超过这个长度（主人在设置里手动编辑仍按文档上限）。
export const pinnedDocumentLength = 1500;

export function isMemoryEnabled() {
  const value = conf.get("settings", {}).personalization;
  return !value || typeof value !== "object" || Array.isArray(value) || (value as Record<string, unknown>).memoryEnabled !== false;
}

function result(content: string) {
  return { content, revision: createHash("sha256").update(content).digest("hex") };
}

async function documentPath(document: PersonalizationDocument) {
  if (!Object.hasOwn(documents, document)) throw Object.assign(new Error("个性化文档类型无效"), { status: 400 });
  const directory = dirname(conf.path);
  await mkdir(directory, { recursive: true });
  const directories = [directory, ...(document === "memory" ? [join(directory, "memories")] : [])];
  for (const path of directories) {
    const info = await lstat(path).catch((err: NodeJS.ErrnoException) => { if (err.code === "ENOENT") return null; throw err; });
    if (info?.isSymbolicLink()) throw Object.assign(new Error("不能通过符号链接访问个性化文档"), { status: 403 });
    if (info && !info.isDirectory()) throw Object.assign(new Error("个性化文档所在路径不是目录"), { status: 400 });
  }
  return (await resolveWorkspacePath(await realpath(directory), documents[document], true)).path;
}

async function readContent(path: string) {
  const info = await lstat(path).catch((err: NodeJS.ErrnoException) => { if (err.code === "ENOENT") return null; throw err; });
  if (!info) return "";
  if (info.isSymbolicLink()) throw Object.assign(new Error("不能通过符号链接访问个性化文档"), { status: 403 });
  if (!info.isFile()) throw Object.assign(new Error("个性化文档必须是普通文件"), { status: 400 });
  if (info.size > maxDocumentLength * 3 + 3) throw Object.assign(new Error(t`个性化文档不能超过 ${maxDocumentLength} 个字符`), { status: 413 });
  const content = (await readFile(path, "utf8")).replace(/^\uFEFF/, "");
  if (content.length > maxDocumentLength) throw Object.assign(new Error(t`个性化文档不能超过 ${maxDocumentLength} 个字符`), { status: 413 });
  return content;
}

function documentError(action: "read" | "save", document: PersonalizationDocument, cause: unknown) {
  const err = cause as NodeJS.ErrnoException & { status?: number };
  const label = translateMessage(labels[document] ?? "个性化文档");
  const message = translateMessage(err?.message ?? String(cause));
  return Object.assign(new Error(action === "read" ? t`读取${label}失败：${message}` : t`保存${label}失败：${message}`, { cause }), { status: err?.status, code: err?.code });
}

export async function readDocument(document: PersonalizationDocument, admin = true) {
  try {
    if (document === "memory" && usesNativeMemory()) return await memoryDocument(admin);
    return result(await readContent(await documentPath(document)));
  } catch (err) { throw documentError("read", document, err); }
}

// 称呼固定为全局记忆开头的一行“称呼：X”，所有 Coda 与 Work 共用；手动编辑时写成半角冒号也认。
const nicknameLine = /^\s*称呼\s*[:：]/;

// 替换或清除称呼行，其余记忆原样保留；读取后内容被改动时由 saveDocument 返回 409。
export async function saveNickname(nickname: string) {
  if (usesNativeMemory()) return memoryNickname(nickname);
  const current = await readDocument("memory");
  const rest = current.content.split("\n").filter(line => !nicknameLine.test(line)).join("\n").replace(/^(?:[ \t]*\r?\n)+/, "");
  return saveDocument("memory", [nickname && `称呼：${nickname}`, rest].filter(Boolean).join("\n"), current.revision);
}

export async function saveDocument(document: PersonalizationDocument, content: string, revision: string, admin = true) {
  try {
    content = content.replace(/^\uFEFF/, "");
    if (content.length > maxDocumentLength) throw Object.assign(new Error(t`个性化文档不能超过 ${maxDocumentLength} 个字符`), { status: 413 });
    if (document === "memory" && usesNativeMemory()) return await memoryDocument(admin, content, revision);
    const path = await documentPath(document);
    return await withWorkspaceFileLock([path], async () => {
      const current = result(await readContent(path));
      if (revision !== current.revision) throw Object.assign(new Error("文档已被其他操作更新，请重新加载后再保存，避免覆盖最新内容"), { status: 409 });
      await mkdir(dirname(path), { recursive: true });
      await writeWorkspaceFile(await documentPath(document), content);
      return result(content);
    });
  } catch (err) { throw documentError("save", document, err); }
}
