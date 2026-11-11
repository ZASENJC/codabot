import axios from "axios";
import useWorkspaceFiles, { type TextSnapshot } from "@/lib/workspaceFiles";

// 创作会话：把创作页的生成记录分组保存在实际执行后端的 Coda 工作区 shared/mobileStudioSessions.json。
// 只负责分组与终态快照（结果路径、失败信息），历史会话不依赖任务表分页；防重复提交仍只看 shared/mobileStudioRequests.json。
// 已存在时按读取时的修订号原子覆盖，首次只允许新建；冲突或格式无效时报错，不重试、不覆盖。
export type StudioState = "submitting" | "queued" | "running" | "succeeded" | "failed" | "cancelled" | "unknown";
export type GeneratedMedia = { path: string; mimeType: string; mediaType: "image" | "video" | "audio" };
export type StudioEntry = { requestId: string; music: boolean; prompt: string; state: StudioState; createdAt: number; message?: string; assets: GeneratedMedia[] };
export type StudioSession = { id: string; name: string; createdAt: number; updatedAt: number; entries: StudioEntry[] };
// syncedAt：已同步到会话的任务表最新创建时间；之后新出现、不属于任何会话的任务才归入默认会话。
// removed：随会话删除、但还比 syncedAt 新的任务 ID，归档时跳过，避免删掉的记录又被收回；同步水位越过后清掉。
export type StudioSessions = { activeId: string; syncedAt: number; removed: string[]; sessions: StudioSession[] };

const path = "shared/mobileStudioSessions.json";
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const states = new Set<string>(["submitting", "queued", "running", "succeeded", "failed", "cancelled", "unknown"]);
const mediaTypes = new Set<string>(["image", "video", "audio"]);

export const isTerminal = (state: StudioState) => state === "succeeded" || state === "failed" || state === "cancelled";

function invalid(): never {
  throw new Error("创作会话记录格式或工作区身份无效，已保留原文件");
}
function object(value: unknown) {
  return value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : invalid();
}
const time = (value: unknown) => typeof value === "number" && Number.isSafeInteger(value) && value >= 0 ? value : invalid();
const text = (value: unknown, max: number) => typeof value === "string" && value.length <= max ? value : invalid();

function parseEntry(value: unknown): StudioEntry {
  const entry = object(value);
  const requestId = text(entry.requestId, 36);
  if (!uuid.test(requestId) || typeof entry.music !== "boolean" || !states.has(String(entry.state)) || !Array.isArray(entry.assets)) invalid();
  const assets = entry.assets.map(item => {
    const asset = object(item);
    if (!mediaTypes.has(String(asset.mediaType))) invalid();
    return { path: text(asset.path, 4096), mimeType: text(asset.mimeType, 200), mediaType: asset.mediaType as GeneratedMedia["mediaType"] };
  });
  return {
    requestId, music: entry.music, prompt: text(entry.prompt, 32000), state: entry.state as StudioState, createdAt: time(entry.createdAt),
    ...(entry.message === undefined ? {} : { message: text(entry.message, 2000) }), assets,
  };
}

function parse(raw: string, projectId: string): StudioSessions {
  const value = object(JSON.parse(raw));
  if (value.version !== 1 || value.projectId !== projectId || !Array.isArray(value.sessions) || !value.sessions.length) invalid();
  const sessions = value.sessions.map(item => {
    const session = object(item);
    const id = text(session.id, 36);
    const name = text(session.name, 40).trim();
    if (!uuid.test(id) || !name || !Array.isArray(session.entries)) invalid();
    return { id, name, createdAt: time(session.createdAt), updatedAt: time(session.updatedAt), entries: session.entries.map(parseEntry) };
  });
  const ids = sessions.flatMap(session => session.entries.map(entry => entry.requestId));
  if (new Set(sessions.map(session => session.id)).size !== sessions.length || new Set(ids).size !== ids.length) invalid();
  const activeId = typeof value.activeId === "string" && sessions.some(session => session.id === value.activeId) ? value.activeId : invalid();
  if (!Array.isArray(value.removed)) invalid();
  const removed = value.removed.map(item => text(item, 36));
  if (removed.some(item => !uuid.test(item)) || new Set(removed).size !== removed.length) invalid();
  return { activeId, syncedAt: time(value.syncedAt), removed, sessions };
}

export function newSession(name: string): StudioSession {
  const now = Date.now();
  return { id: crypto.randomUUID(), name, createdAt: now, updatedAt: now, entries: [] };
}

export function nextSessionName(data?: StudioSessions) {
  const names = new Set(data?.sessions.map(session => session.name));
  let index = (data?.sessions.length ?? 0) + 1;
  while (names.has(`创作 ${index}`)) index++;
  return `创作 ${index}`;
}

// 读改写：mutate 返回同一个对象表示无需写入。directory 是调用方在操作开始时取得的固定快照。
export async function updateStudioSessions(
  directory: string,
  projectId: string,
  mutate: (data: StudioSessions | undefined) => StudioSessions | undefined | Promise<StudioSessions | undefined>,
): Promise<StudioSessions | undefined> {
  const files = useWorkspaceFiles(directory);
  let snapshot: TextSnapshot | undefined;
  try { snapshot = await files.readTextSnapshot(path); }
  catch (cause) { if (!(axios.isAxiosError(cause) && cause.response?.status === 404)) throw cause; }
  const data = snapshot ? parse(snapshot.text, projectId) : undefined;
  const next = await mutate(data);
  if (!next || next === data) return data;
  const textValue = `${JSON.stringify({ version: 1, projectId, activeId: next.activeId, syncedAt: next.syncedAt, removed: next.removed, sessions: next.sessions })}\n`;
  if (snapshot) await files.writeTextSnapshot(path, textValue, snapshot);
  else await files.write(path, textValue, true);
  return next;
}
