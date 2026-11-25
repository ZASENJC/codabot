import { join, sep } from "node:path";
import { readFile, readdir, stat, type Stats } from "@coda/file";
import { readHistoryRows } from "@/agent/kernel/historyRows";
import { memoryHistory } from "@/agent/kernel/history";
import { botStoreId, defaultCodaIntroFor, defaultCodaPersona, getBotPreset, type BotPresetId } from "@coda/bot";
import { isWorkbenchAvailable } from "@/utils/workbench";
import { getActiveAgentSession, getToolResultText, hasActiveGroupThreadSession } from "@/agent";
import { isMemberInGroupRun } from "@/utils/bot/groupBus";
import { botFileSchema, readBotRegistry, type BotIntro, type BotMeta, type BotPlugins, type BotRegistry, type BotTimer } from "@/utils/bot/registry";

export type BotSummary = {
  file: string; storeId: string; name: string; modified: string; preview: string; running: boolean;
  intro?: BotIntro; members?: string[]; timers: BotTimer[]; isDefault?: true; avatar?: string; preset?: BotPresetId; persona?: string; plugins?: BotPlugins; workspace?: string;
};
type SessionSummary = { name: string; preview: string; child: boolean };

// ACT: 按修改时间与大小缓存摘要，轮询时只重读变化的会话；会话很长时可改为只读文件尾部。
const summaries = new Map<string, { mtimeMs: number; size: number; summary: SessionSummary | undefined }>();

function messageText(content: string | { type: string; text?: string }[]) {
  return typeof content === "string" ? content : getToolResultText(content.filter(part => part.type === "text"));
}

async function summarize(path: string) {
  const info = await stat(path);
  const cached = summaries.get(path);
  if (cached?.mtimeMs === info.mtimeMs && cached.size === info.size) return { info, summary: cached.summary };
  const rows = readHistoryRows(await readFile(path));
  let summary: SessionSummary | undefined;
  const header = rows[0];
  if (header?.type === "session") {
    const entries = memoryHistory(header.cwd, rows).getBranch();
    // 转达消息的会话正文带来源说明，摘要改用原文或例行任务名。
    const relays = new Map<string, string>();
    for (const entry of entries) {
      if (entry.type !== "custom" || entry.customType !== "codaRelay") continue;
      const data = entry.data as { messageId?: string; kind?: string; name?: string; content?: string };
      if (data.messageId) relays.set(data.messageId, data.kind === "timer" ? `例行任务：${data.name}` : data.content ?? "");
    }
    let name = "";
    let first = "";
    let preview = "";
    for (const entry of entries) {
      if (entry.type === "session_info" && entry.name) name = entry.name;
      if (entry.type !== "message" || (entry.message.role !== "user" && entry.message.role !== "assistant")) continue;
      const text = (relays.get(entry.id) ?? messageText(entry.message.content)).replace(/\s+/g, " ").trim();
      if (!text) continue;
      if (!first && entry.message.role === "user") first = text;
      preview = text;
    }
    summary = { name: name || first.slice(0, 60) || "新对话", preview: preview.slice(0, 120), child: Boolean(header.parentSession) };
  }
  const previous = summaries.get(path);
  if (!previous || info.mtimeMs >= previous.mtimeMs) {
    summaries.set(path, { mtimeMs: info.mtimeMs, size: info.size, summary });
  }
  return { info, summary };
}

function buildBotSummary(
  home: string,
  path: string,
  file: string,
  info: Stats,
  summary: SessionSummary,
  meta: BotMeta | undefined,
  members: string[] | undefined,
  workbench: boolean,
): BotSummary {
  const preset = getBotPreset(meta?.preset);
  const active = getActiveAgentSession(path);
  const activeName = active?.history.getSessionName()?.trim();
  const runningInGroup = !meta?.members && (isMemberInGroupRun(home, file) || hasActiveGroupThreadSession(home, file));
  return {
    file,
    storeId: botStoreId(file),
    name: activeName || summary.name,
    preview: summary.preview,
    modified: info.mtime.toISOString(),
    running: Boolean(active) || runningInGroup,
    intro: meta?.isDefault ? defaultCodaIntroFor(workbench) : meta?.intro ?? preset?.intro,
    members,
    timers: meta?.timers ?? [],
    isDefault: meta?.isDefault,
    avatar: meta?.members ? undefined : (meta?.avatar ?? preset?.avatar ?? (meta?.isDefault ? "codaAvatar" : undefined)),
    preset: preset?.id,
    persona: meta?.members || preset ? undefined : (meta?.persona ?? (meta?.isDefault ? defaultCodaPersona : undefined)),
    plugins: meta?.members ? undefined : meta?.plugins,
    workspace: meta?.members ? undefined : meta?.workspace,
  };
}

export async function readBot(home: string, file: string, registry?: BotRegistry): Promise<BotSummary | undefined> {
  if (!botFileSchema.safeParse(file).success) return undefined;
  const directory = join(home, ".agent", "sessions");
  const path = join(directory, file);
  const [{ info, summary }, resolvedRegistry] = await Promise.all([
    summarize(path).catch((error: NodeJS.ErrnoException) => {
      if (error.code === "ENOENT") return { info: undefined, summary: undefined };
      throw error;
    }),
    registry ? Promise.resolve(registry) : readBotRegistry(home),
  ]);
  if (!info || !summary || summary.child) return undefined;
  const meta = resolvedRegistry.bots[file];
  const members = meta?.members
    ? (await Promise.all(meta.members.map(member =>
      stat(join(directory, member)).then(() => member, (error: NodeJS.ErrnoException) => {
        if (error.code === "ENOENT") return undefined;
        throw error;
      })
    ))).filter((member): member is string => Boolean(member))
    : undefined;
  return buildBotSummary(home, path, file, info, summary, meta, members, await isWorkbenchAvailable());
}

// bot 列表：家目录中的顶层会话（委派子会话除外），按最近活动排序；群聊只保留仍存在的成员。
export async function listBots(home: string): Promise<BotSummary[]> {
  const directory = join(home, ".agent", "sessions");
  const [files, registry, workbench] = await Promise.all([
    readdir(directory).catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return [] as string[]; throw error; }),
    readBotRegistry(home),
    isWorkbenchAvailable(),
  ]);
  const validFiles = files.filter(file => botFileSchema.safeParse(file).success);
  const fileSet = new Set(files);
  const prefix = `${directory}${sep}`;
  const livePaths = new Set(validFiles.map(file => join(directory, file)));
  for (const cachedPath of summaries.keys()) {
    if (cachedPath.startsWith(prefix) && !livePaths.has(cachedPath)) summaries.delete(cachedPath);
  }
  const items = await Promise.all(validFiles.map(async file => {
    const path = join(directory, file);
    const { info, summary } = await summarize(path).catch((error: NodeJS.ErrnoException) => {
      if (error.code !== "ENOENT") console.warn("无法读取单个 Coda 会话摘要", file);
      return { info: undefined, summary: undefined };
    });
    if (!info || !summary || summary.child) return undefined;
    const meta = registry.bots[file];
    const members = meta?.members?.filter(member => fileSet.has(member));
    return buildBotSummary(home, path, file, info, summary, meta, members, workbench);
  }));
  return items
    .filter((item): item is BotSummary => Boolean(item))
    .sort((left, right) => right.modified.localeCompare(left.modified));
}
