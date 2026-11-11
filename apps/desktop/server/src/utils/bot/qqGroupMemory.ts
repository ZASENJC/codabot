import { createHash, randomUUID } from "node:crypto";
import { join } from "node:path";
import { mkdir, readFile, readdir, writeAtomic } from "@coda/file";
import { buildMemoryExtraction, parseMemoryExtraction, type MemoryCandidate } from "@coda/bot";
import { desktopAiModel, streamDesktopAi } from "@/utils/desktop/ai";
import { isMemoryEnabled } from "@/utils/personalization";

const qqMemoriesDirName = "qqMemories";
const extractTimeoutMs = 60_000;
const autoCompressThreshold = 20;
const maxRecentTranscriptLines = 80;
const maxEntriesPerGroup = 100;

export type QqGroupIdentity = {
  pluginName: "qqOfficial" | "qqOnebot";
  groupId: string;
  groupName?: string;
};

export type QqGroupMemoryItem = {
  id: string;
  content: string;
  updatedAt: string;
};

export type QqGroupMemoryRecord = {
  formatVersion: 1;
  pluginName: "qqOfficial" | "qqOnebot";
  groupId: string;
  groupName: string;
  updatedAt: string;
  latestSummary: string;
  entries: QqGroupMemoryItem[];
  pendingLines: string[];
};

const compressingGroups = new Set<string>();
const writeQueues = new Map<string, Promise<unknown>>();

function qqMemoriesDirectory(home: string): string {
  return join(home, ".agent", qqMemoriesDirName);
}

function groupMemoryKey(pluginName: "qqOfficial" | "qqOnebot", groupId: string): string {
  const hash = createHash("sha256").update(`${pluginName}:${groupId.trim()}`).digest("hex").slice(0, 16);
  return `${pluginName}-${hash}`;
}

function groupMemoryFilePath(home: string, pluginName: "qqOfficial" | "qqOnebot", groupId: string): string {
  return join(qqMemoriesDirectory(home), `${groupMemoryKey(pluginName, groupId)}.json`);
}

function withGroupLock<T>(key: string, fn: () => Promise<T>): Promise<T> {
  const prev = writeQueues.get(key) ?? Promise.resolve();
  const next = prev.then(fn);
  writeQueues.set(key, next.catch(() => {}));
  return next;
}

async function readGroupMemoryRecord(
  home: string,
  identity: QqGroupIdentity,
): Promise<QqGroupMemoryRecord> {
  const path = groupMemoryFilePath(home, identity.pluginName, identity.groupId);
  const raw = await readFile(path, "utf8").catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return null;
    throw error;
  });
  if (raw) {
    try {
      const parsed = JSON.parse(raw) as Partial<QqGroupMemoryRecord>;
      return {
        formatVersion: 1,
        pluginName: identity.pluginName,
        groupId: identity.groupId,
        groupName: identity.groupName?.trim() || parsed.groupName || identity.groupId,
        updatedAt: typeof parsed.updatedAt === "string" ? parsed.updatedAt : new Date().toISOString(),
        latestSummary: typeof parsed.latestSummary === "string" ? parsed.latestSummary : "",
        entries: Array.isArray(parsed.entries) ? parsed.entries : [],
        pendingLines: Array.isArray(parsed.pendingLines) ? parsed.pendingLines : [],
      };
    } catch {}
  }
  return {
    formatVersion: 1,
    pluginName: identity.pluginName,
    groupId: identity.groupId,
    groupName: identity.groupName?.trim() || identity.groupId,
    updatedAt: new Date().toISOString(),
    latestSummary: "",
    entries: [],
    pendingLines: [],
  };
}

async function saveGroupMemoryRecord(home: string, record: QqGroupMemoryRecord): Promise<void> {
  const dir = qqMemoriesDirectory(home);
  await mkdir(dir, { recursive: true });
  const path = groupMemoryFilePath(home, record.pluginName, record.groupId);
  await writeAtomic(path, `${JSON.stringify(record, null, 2)}\n`, { mode: 0o600 });
}

// 复用系统的 buildMemoryExtraction 与 parseMemoryExtraction 逻辑，将群聊摘要或累计对话压缩保存到该群独立的记忆文件中。
export async function extractQqGroupMemory(
  home: string,
  modelId: string,
  identity: QqGroupIdentity,
  summaryText: string,
  clearPendingCount = 0,
): Promise<void> {
  if (!isMemoryEnabled() || !summaryText.trim()) return;
  const key = groupMemoryKey(identity.pluginName, identity.groupId);
  if (compressingGroups.has(key)) return;
  compressingGroups.add(key);

  try {
    const current = await readGroupMemoryRecord(home, identity);
    const label = current.groupName && current.groupName !== current.groupId
      ? `QQ群「${current.groupName}」（${current.groupId}）`
      : `QQ群 ${current.groupId}`;
    const existing: MemoryCandidate[] = current.entries.slice(-40).map(item => ({
      id: item.id,
      scope: "room",
      content: item.content,
    }));

    const { systemPrompt, prompt } = buildMemoryExtraction(
      summaryText,
      { room: `${label}群内聊过的重要话题、群友动态、重要结论与约定` },
      existing,
    );

    const message = await streamDesktopAi(
      home,
      desktopAiModel({ modelId, label: modelId, contextWindow: 0, maxOutputTokens: 0 }),
      {
        systemPrompt,
        messages: [{ role: "user", content: prompt, timestamp: Date.now() }],
      },
      { signal: AbortSignal.timeout(extractTimeoutMs), maxTokens: 1200 },
    ).result();

    if (message.stopReason === "error" || message.stopReason === "aborted") return;
    if (!isMemoryEnabled()) return;

    const answer = message.content
      .filter((part): part is { type: "text"; text: string } => part.type === "text")
      .map(part => part.text)
      .join("\n");
    const operations = parseMemoryExtraction(answer);

    await withGroupLock(key, async () => {
      const latest = await readGroupMemoryRecord(home, identity);
      if (identity.groupName?.trim()) latest.groupName = identity.groupName.trim();
      const nowIso = new Date().toISOString();
      const map = new Map(latest.entries.map(item => [item.id, item]));

      for (const op of operations) {
        if (op.op === "add" && op.scope === "room") {
          const id = randomUUID();
          map.set(id, { id, content: op.content, updatedAt: nowIso });
        } else if (op.op === "update" && map.has(op.id)) {
          map.set(op.id, { id: op.id, content: op.content, updatedAt: nowIso });
        } else if (op.op === "invalidate" && map.has(op.id)) {
          map.delete(op.id);
        }
      }

      latest.entries = [...map.values()].slice(-maxEntriesPerGroup);
      latest.latestSummary = summaryText.slice(0, 3000);
      if (clearPendingCount > 0) {
        latest.pendingLines = latest.pendingLines.slice(clearPendingCount);
      }
      latest.updatedAt = nowIso;
      await saveGroupMemoryRecord(home, latest);
    });
  } catch (error) {
    console.error("压缩整理 QQ 群聊独立记忆失败：", error);
  } finally {
    compressingGroups.delete(key);
  }
}

// 记录一条群聊入站消息到该群独立记忆文件的待压缩缓冲；达到阈值时自动触发系统压缩提炼逻辑。
export async function appendQqGroupChatLine(options: {
  home: string;
  modelId?: string;
  identity: QqGroupIdentity;
  senderName: string;
  timeText: string;
  text: string;
}): Promise<void> {
  if (!isMemoryEnabled()) return;
  const { home, modelId, identity, senderName, timeText, text } = options;
  const clean = text.replace(/\s+/g, " ").trim();
  if (!clean || clean === "[空消息]") return;
  const line = `[${timeText}] ${senderName}: ${clean.slice(0, 500)}`;
  const key = groupMemoryKey(identity.pluginName, identity.groupId);

  let snapshotLines: string[] | undefined;
  await withGroupLock(key, async () => {
    const record = await readGroupMemoryRecord(home, identity);
    if (identity.groupName?.trim()) record.groupName = identity.groupName.trim();
    record.pendingLines = [...record.pendingLines, line].slice(-maxRecentTranscriptLines);
    record.updatedAt = new Date().toISOString();
    await saveGroupMemoryRecord(home, record);
    if (record.pendingLines.length >= autoCompressThreshold && modelId && !compressingGroups.has(key)) {
      snapshotLines = [...record.pendingLines];
    }
  });

  if (snapshotLines && modelId) {
    void extractQqGroupMemory(
      home,
      modelId,
      identity,
      snapshotLines.join("\n"),
      snapshotLines.length,
    );
  }
}

// 列出所有已保存的 QQ 群聊独立记忆档案。
export async function listQqGroupMemories(home: string): Promise<QqGroupMemoryRecord[]> {
  const dir = qqMemoriesDirectory(home);
  const files = await readdir(dir).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return [] as string[];
    throw error;
  });
  const records: QqGroupMemoryRecord[] = [];
  for (const file of files) {
    if (!file.endsWith(".json")) continue;
    try {
      const text = await readFile(join(dir, file), "utf8");
      const parsed = JSON.parse(text) as QqGroupMemoryRecord;
      if (parsed && parsed.formatVersion === 1 && parsed.groupId) {
        records.push(parsed);
      }
    } catch {}
  }
  return records.sort((left, right) => right.updatedAt.localeCompare(left.updatedAt));
}

// 按群号或群名称关键词读取指定 QQ 群聊的独立记忆（若未压缩缓冲较多且提供 modelId，可先即时压缩再返回）。
export async function readQqGroupMemory(options: {
  home: string;
  pluginName?: "qqOfficial" | "qqOnebot";
  targetId?: string;
  groupQuery?: string;
  modelId?: string;
}): Promise<{
  matched: {
    pluginName: "qqOfficial" | "qqOnebot";
    groupId: string;
    groupName: string;
    updatedAt: string;
    latestSummary: string;
    memories: QqGroupMemoryItem[];
    recentUncompressedMessages: string[];
  }[];
}> {
  const all = await listQqGroupMemories(options.home);
  const targetId = options.targetId?.trim();
  const query = options.groupQuery?.trim().toLowerCase();

  let matched = all.filter(item => {
    if (options.pluginName && item.pluginName !== options.pluginName) return false;
    if (targetId && item.groupId === targetId) return true;
    if (query) {
      return item.groupId.toLowerCase().includes(query) || item.groupName.toLowerCase().includes(query);
    }
    return !targetId && !query;
  });

  // 如果指定了 targetId 但还没有落盘记录，返回空结构提示
  if (!matched.length && targetId && options.pluginName) {
    const empty = await readGroupMemoryRecord(options.home, {
      pluginName: options.pluginName,
      groupId: targetId,
    });
    matched = [empty];
  }

  // 读取时若有较多未压缩的近期消息且提供了 modelId，先触发一次即时压缩提炼
  if (options.modelId && matched.length === 1 && matched[0]!.pendingLines.length >= 5) {
    const item = matched[0]!;
    await extractQqGroupMemory(
      options.home,
      options.modelId,
      { pluginName: item.pluginName, groupId: item.groupId, groupName: item.groupName },
      item.pendingLines.join("\n"),
      item.pendingLines.length,
    );
    const refreshed = await readGroupMemoryRecord(options.home, {
      pluginName: item.pluginName,
      groupId: item.groupId,
      groupName: item.groupName,
    });
    matched = [refreshed];
  }

  return {
    matched: matched.slice(0, 10).map(item => ({
      pluginName: item.pluginName,
      groupId: item.groupId,
      groupName: item.groupName,
      updatedAt: item.updatedAt,
      latestSummary: item.latestSummary,
      memories: item.entries,
      recentUncompressedMessages: item.pendingLines.slice(-30),
    })),
  };
}

const groupQuestionPattern = /(?:群|group)[\s\S]{0,20}(?:说了什么|聊了什么|说了啥|聊了啥|讲了什么|讲了啥|讨论了什么|发生了什么|有什么消息|有什么动向|情况|总结)|(?:说了什么|聊了什么|说了啥|聊了啥|讨论了什么)[\s\S]{0,15}(?:群|group)/i;

// 判断本轮问题是否在询问“某某群说了什么”，若是则按需匹配并格式化对应 QQ 群的独立记忆，平时绝不注入。
// onlyCurrentGroup：只给当前这个群的记忆（不是主人的人在问时），点名其他群或在私聊里问都不给。
export async function matchQqGroupMemoryForPrompt(options: {
  home: string;
  queryText: string;
  currentQqGroup?: QqGroupIdentity;
  onlyCurrentGroup?: boolean;
}): Promise<string | undefined> {
  const text = options.queryText.trim();
  if (!text) return undefined;

  const all = await listQqGroupMemories(options.home);
  if (!all.length) return undefined;

  const explicitlyNamed = all.filter(item => {
    const name = item.groupName.trim();
    return (
      (item.groupId && text.includes(item.groupId)) ||
      (name && name !== item.groupId && name.length >= 2 && text.includes(name))
    );
  });

  const isAskingGroup = groupQuestionPattern.test(text) || explicitlyNamed.length > 0;
  if (!isAskingGroup) return undefined;

  let targets = options.onlyCurrentGroup ? [] : explicitlyNamed;
  if (!targets.length && options.currentQqGroup) {
    targets = all.filter(
      item =>
        item.pluginName === options.currentQqGroup!.pluginName &&
        item.groupId === options.currentQqGroup!.groupId,
    );
  }
  if (!targets.length && !options.onlyCurrentGroup) {
    targets = all.slice(0, 3);
  }

  const sections = targets.slice(0, 3).map(record => {
    const title = record.groupName && record.groupName !== record.groupId
      ? `QQ群「${record.groupName}」（${record.groupId}）`
      : `QQ群 ${record.groupId}`;
    const memoryLines = record.entries.slice(-25).map(entry => `- ${entry.content}`);
    const recentLines = record.pendingLines.slice(-15);
    return [
      `### ${title}（更新时间：${record.updatedAt}）`,
      ...(memoryLines.length ? ["已提炼的群记忆：", ...memoryLines] : []),
      ...(record.latestSummary ? [`最近压缩摘要：${record.latestSummary}`] : []),
      ...(recentLines.length ? ["近期未归档发言：", ...recentLines] : []),
    ].join("\n");
  });

  if (!sections.length) return undefined;
  return `## 按需加载的 QQ 群聊独立记忆\n${sections.join("\n\n")}`;
}
