import type { AgentSession, SessionEntry, SessionManager } from "@earendil-works/pi-coding-agent";
import type { TokenUsage } from "@/utils/usage";

type ContextMessages = Parameters<NonNullable<AgentSession["agent"]["transformContext"]>>[0];
type ContextMessage = ContextMessages[number];

const progressNoteEntry = "codaToolProgressNote";

function progressResultKey(toolCallId: string, timestamp: number) {
  return `${timestamp}:${toolCallId}`;
}

export function projectToolProgressNotes(history: SessionManager, messages: ContextMessages, nextNote: () => string | undefined): ContextMessages {
  const notes = new Map<string, string>();
  for (const entry of history.getBranch()) {
    if (entry.type !== "custom" || entry.customType !== progressNoteEntry) continue;
    const data = entry.data as { toolCallId?: unknown; timestamp?: unknown; note?: unknown } | undefined;
    if (typeof data?.toolCallId === "string" && typeof data.timestamp === "number" && typeof data.note === "string") {
      notes.set(progressResultKey(data.toolCallId, data.timestamp), data.note);
    }
  }
  const last = messages.at(-1);
  if (last?.role === "toolResult") {
    const key = progressResultKey(last.toolCallId, last.timestamp);
    if (!notes.has(key)) {
      const note = nextNote();
      if (note) {
        history.appendCustomEntry(progressNoteEntry, { toolCallId: last.toolCallId, timestamp: last.timestamp, note });
        notes.set(key, note);
      }
    }
  }
  if (!notes.size) return messages;
  return messages.map(message => {
    if (message.role !== "toolResult") return message;
    const note = notes.get(progressResultKey(message.toolCallId, message.timestamp));
    if (!note) return message;
    const text = `\n\n${note}`;
    const tail = message.content.at(-1);
    if (tail?.type === "text" && tail.text === text) return message;
    return { ...message, content: [...message.content, { type: "text", text }] };
  });
}

// 第 1 层：发给模型前裁剪较早的工具输出，会话文件里仍是全文。长度按字符计，约 4 字符一个 token。
// ACT: 阈值是常量；以后需要按模型区分时改成按窗口比例计算。
const pruneMinLength = 1200;
const pruneKeepLength = 200;
const protectRecentLength = 48000;
const minSavingWarm = 80000;
const minSavingCold = 8000;
const cacheTtlMs = 5 * 60 * 1000;
const pruneEntryType = "codaPrune";

// 第 2 层：上一次请求的上下文超过阈值时，本轮开始前先压缩。
const compactRatio = 0.75;
const keepRecentCap = 20000;

function textLength(message: ContextMessage) {
  if (message.role !== "toolResult") return 0;
  return message.content.reduce((total, part) => total + (part.type === "text" ? part.text.length : 0), 0);
}

function prune(message: ContextMessage): ContextMessage {
  if (message.role !== "toolResult") return message;
  const text = message.content.flatMap(part => part.type === "text" ? [part.text] : []).join("\n");
  const note = `${text.slice(0, pruneKeepLength)}\n[Earlier tool output: about ${text.length - pruneKeepLength} characters omitted to save context; call the tool again if you need it]`;
  return { ...message, content: [{ type: "text", text: note }, ...message.content.filter(part => part.type !== "text")] };
}

function savedBoundary(history: SessionManager) {
  const entry = history.getBranch().findLast(item => item.type === "custom" && item.customType === pruneEntryType);
  const toolCallId = entry?.type === "custom" ? (entry.data as { toolCallId?: unknown })?.toolCallId : undefined;
  return typeof toolCallId === "string" ? toolCallId : undefined;
}

// 裁剪边界只往前推、不回退：边界之前的长输出一律裁剪，所以大多数请求的前缀不变，缓存照常命中。
// 只有一次能省够多，或者距上一轮已超过缓存有效期（缓存反正已凉）时才推进，并记进会话，下次打开沿用。
// 边界所在的消息被压缩进摘要后找不到，留下的消息都比它新，不需要裁剪。
// 每次都从当前分支读取边界：重发历史消息会切换分支，旧分支上推进的边界不再适用。
export function createToolResultPruner(history: SessionManager) {
  return (messages: ContextMessages): ContextMessages => {
    let boundary = savedBoundary(history);
    const find = () => boundary ? messages.findIndex(item => item.role === "toolResult" && item.toolCallId === boundary) : -1;
    let index = find();
    const lastUser = messages.findLastIndex(item => item.role === "user");
    let kept = 0;
    let saving = 0;
    let next: string | undefined;
    for (let i = (lastUser < 0 ? messages.length : lastUser) - 1; i > index; i--) {
      const message = messages[i]!;
      if (message.role !== "toolResult") continue;
      const length = textLength(message);
      if (kept < protectRecentLength) { kept += length; continue; }
      if (length <= pruneMinLength) continue;
      saving += length - pruneKeepLength;
      next ??= message.toolCallId;
    }
    const lastAssistant = messages.findLast(item => item.role === "assistant");
    const cold = lastAssistant !== undefined && Date.now() - lastAssistant.timestamp > cacheTtlMs;
    if (next && saving >= (cold ? minSavingCold : minSavingWarm)) {
      boundary = next;
      history.appendCustomEntry(pruneEntryType, { toolCallId: next });
      index = find();
    }
    if (index < 0) return messages;
    return messages.map((message, i) => i <= index && textLength(message) > pruneMinLength ? prune(message) : message);
  };
}

export function compactionPolicy(contextWindow: number) {
  const threshold = Math.floor(contextWindow * compactRatio);
  return { threshold, keepRecentTokens: Math.min(keepRecentCap, Math.floor(threshold / 4)) };
}

export function calculateContextTokens(usage: TokenUsage & { totalTokens?: number }) {
  return usage.totalTokens || usage.input + usage.output + usage.cacheRead + usage.cacheWrite;
}

// 按上一次请求的实际上下文判断：超过阈值才压缩，刚压缩过、还没有新请求时不压缩。
// 最近两次压缩都省不到 10% 说明内容压不下去，停止主动压缩，交给 pi 在接近窗口上限时处理。
export function shouldCompactEarly(branch: SessionEntry[], threshold: number) {
  if (threshold <= 0) return false;
  const compactions: { before: number; after?: number }[] = [];
  let tokens = 0;
  for (const entry of branch) {
    if (entry.type === "compaction") {
      compactions.push({ before: entry.tokensBefore });
      tokens = 0;
      continue;
    }
    if (entry.type !== "message" || entry.message.role !== "assistant") continue;
    if (entry.message.stopReason === "error" || entry.message.stopReason === "aborted") continue;
    const used = calculateContextTokens(entry.message.usage);
    if (!used) continue;
    tokens = used;
    const last = compactions.at(-1);
    if (last && last.after === undefined) last.after = used;
  }
  if (tokens <= threshold) return false;
  const recent = compactions.slice(-2);
  return !(recent.length === 2 && recent.every(item => item.after !== undefined && item.after > item.before * 0.9));
}
