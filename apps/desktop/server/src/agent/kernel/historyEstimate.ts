import type { HostHistory, HostHistoryEntry, HostHistoryMessage } from "@coda/agent-kernel";
import type { AiSystemMessage, AiTool } from "@coda/contracts/ai";
import { isKernelMediaContent } from "@coda/contracts/kernelEvent";
import { calculateContextTokens } from "@/agent/runtime/context";
import { projectedMessages } from "./historyProjection";

// pi 1.5.0 的 compaction.reserveTokens 缺省值。Coda 仅覆盖 keepRecentTokens。
const reserveTokens = 16_384;
const imageChars = 4_800;
type ModelWindow = { contextWindow: number; modelId: string };
type LiveSystem = () => { content: string; toolChars: number };

// 与 Rust 内核传输的估算相同（s6 estimate_message_tokens）：音频 1600、视频 3200、资源 128 + 路径长度。
function mediaChars(block: { type: string }) {
  if (!isKernelMediaContent(block)) return;
  return block.type === "audio" ? 1_600 : block.type === "video" ? 3_200 : 128 + block.path.length;
}

function messageChars(message: HostHistoryMessage): number {
  switch (message.role) {
    case "branchSummary": case "compactionSummary": return message.summary.length;
    case "bashExecution": return message.command.length + message.output.length;
    case "assistant": return message.content.reduce((sum, block) => {
      if (block.type === "thinking") return sum + block.thinking.length;
      if (block.type === "toolCall") return sum + block.name.length + JSON.stringify(block.arguments).length;
      return sum + (mediaChars(block) ?? block.text.length);
    }, 0);
    default: {
      const content = typeof message.content === "string" ? message.content.length
        : message.content.reduce((sum, block) => sum + (block.type === "text" ? block.text.length : mediaChars(block) ?? imageChars), 0);
      if (message.role !== "system") return content;
      return content + Object.values(message.sections ?? {}).reduce((sum, text) => sum + (text?.length ?? 0), 0)
        + (message.toolsAdded ? JSON.stringify(message.toolsAdded).length : 0);
    }
  }
}

function estimated(messages: HostHistoryMessage[]) {
  return messages.reduce((sum, message) => sum + Math.ceil(messageChars(message) / 4), 0);
}

function systemTokens(messages: AiSystemMessage[], liveSystem: LiveSystem) {
  if (!messages.length) {
    const { content, toolChars } = liveSystem();
    return Math.ceil((content.length + toolChars) / 4);
  }
  const parts: string[] = [], sections = new Map<string, string>(), tools = new Map<string, AiTool>();
  for (const message of messages) {
    const part = typeof message.content === "string" ? message.content : message.content.map(block => block.text).join("\n");
    if (part) parts.push(part);
    for (const [name, text] of Object.entries(message.sections ?? {})) {
      if (text === null) sections.delete(name);
      else sections.set(name, text);
    }
    for (const tool of message.toolsRemoved ?? []) tools.delete(tool.name);
    for (const tool of message.toolsAdded ?? []) tools.set(tool.name, tool);
  }
  return estimated([{ role: "system", content: parts.join("\n\n"), timestamp: 0, sections: Object.fromEntries(sections),
    ...(tools.size ? { toolsAdded: [...tools.values()] } : {}) }]);
}

function lastUsage(branch: HostHistoryEntry[], editsInvalidate: boolean) {
  for (let i = branch.length - 1; i >= 0; i--) {
    const entry = branch[i]!;
    if (entry.type === "compaction" || (editsInvalidate && entry.type === "context_edit")) break;
    if (entry.type !== "message" || entry.message.role !== "assistant") continue;
    const { stopReason, usage } = entry.message;
    if (stopReason !== "error" && stopReason !== "aborted" && usage && calculateContextTokens(usage) > 0) return usage;
  }
}

function historyTokens(history: HostHistory, liveSystem?: LiveSystem): number {
  const branch = history.getBranch(), messages = projectedMessages(history);
  const usage = lastUsage(branch, !!liveSystem);
  const index = usage ? messages.findLastIndex(message => message.role === "assistant" && message.usage === usage) : -1;
  if (usage && index >= 0) {
    const time = messages[index]!.timestamp;
    const deleted = !liveSystem && branch.some(entry => entry.type === "custom" && Date.parse(entry.timestamp) >= time
      && (entry.customType === "codaDeletedUser" || entry.customType === "codaDeletedEntry"));
    if (!deleted) return calculateContextTokens(usage) + estimated(messages.slice(index + 1));
  }
  if (!liveSystem) return estimated(messages);
  return systemTokens(messages.filter(m => m.role === "system"), liveSystem) + estimated(messages.filter(m => m.role !== "system"));
}

export function contextTokens(history: HostHistory): number { return historyTokens(history); }
export function compactTokensBefore(history: HostHistory, liveSystem: LiveSystem): number { return historyTokens(history, liveSystem); }

export function exceedsCompactionThreshold(tokens: number, model: ModelWindow): boolean {
  return tokens > model.contextWindow - reserveTokens;
}

export function needsPromptCompaction(history: HostHistory, model: ModelWindow, liveSystem: LiveSystem): boolean {
  const last = projectedMessages(history).findLast(message => message.role === "assistant");
  if (!last) return false;
  const boundary = history.getBranch().findLast(entry => entry.type === "compaction");
  return (!boundary || last.timestamp > Date.parse(boundary.timestamp)) && exceedsCompactionThreshold(compactTokensBefore(history, liveSystem), model);
}
