import { estimateTokens, getLastAssistantUsage, SessionManager } from "@earendil-works/pi-coding-agent";
import type { HostHistory, HostHistoryRow } from "@coda/agent-kernel";
import { calculateContextTokens } from "@/agent/runtime/context";

const managers = new WeakMap<HostHistory, SessionManager>();

// 压缩后先估算摘要与保留消息。只有最后一次有效用量仍属于当前投影、且之后未删除消息时才沿用它。
function contextTokens(manager: SessionManager): number {
  const branch = manager.getBranch();
  const compactionIndex = branch.findLastIndex(entry => entry.type === "compaction");
  const usage = getLastAssistantUsage(branch.slice(compactionIndex + 1));
  const { messages } = manager.buildSessionContext();
  const usageIndex = messages.findLastIndex(message => message.role === "assistant" && message.usage === usage);
  const deletedAfterReply = branch.some(entry => entry.type === "custom"
    && (entry.customType === "codaDeletedUser" || entry.customType === "codaDeletedEntry")
    && Date.parse(entry.timestamp) >= (messages[usageIndex]?.timestamp ?? 0));
  if (usage && usageIndex >= 0 && !deletedAfterReply) {
    return calculateContextTokens(usage) + messages.slice(usageIndex + 1).reduce((total, message) => total + estimateTokens(message), 0);
  }
  return messages.reduce((total, message) => total + estimateTokens(message), 0);
}

export function wrapHistory(manager: SessionManager): HostHistory {
  const history: HostHistory = {
    getSessionId: () => manager.getSessionId(),
    getSessionFile: () => manager.getSessionFile(),
    getSessionName: () => manager.getSessionName(),
    getParentSession: () => manager.getHeader()?.parentSession,
    getLeafId: () => manager.getLeafId(),
    getEntry: id => manager.getEntry(id),
    getEntries: () => manager.getEntries(),
    getBranch: () => manager.getBranch(),
    snapshot: () => [manager.getHeader()!, ...manager.getEntries()],
    selection() {
      const { model, thinkingLevel, messages } = manager.buildSessionContext();
      return { model, thinkingLevel, hasMessages: messages.length > 0 };
    },
    contextTokens: () => contextTokens(manager),
    branch: id => manager.branch(id),
    resetLeaf: () => manager.resetLeaf(),
    appendCustomEntry: (name, data) => manager.appendCustomEntry(name, data),
    appendCustomMessageEntry: (name, content, display, details) => manager.appendCustomMessageEntry(name, content, display, details),
    appendMessage: message => manager.appendMessage(message),
    appendModelChange: (provider, modelId) => manager.appendModelChange(provider, modelId),
    appendThinkingLevelChange: level => manager.appendThinkingLevelChange(level),
    appendSessionInfo: name => manager.appendSessionInfo(name),
  };
  managers.set(history, manager);
  return history;
}

// 创建运行会话时必须接回原实例，否则工具追加的记录和重发时切换的分支不会反映到正在运行的会话。
export function unwrapHistory(history: HostHistory): SessionManager {
  const manager = managers.get(history);
  if (!manager) throw new Error("历史与运行会话的内核不一致");
  return manager;
}

export const piHistory = {
  create(cwd: string, directory: string, parentSession?: string): HostHistory {
    return wrapHistory(SessionManager.create(cwd, directory, parentSession === undefined ? undefined : { parentSession }));
  },
  open(cwd: string, path: string, directory: string): HostHistory {
    return wrapHistory(SessionManager.open(path, directory, cwd));
  },
  memory(cwd: string, rows?: HostHistoryRow[]): HostHistory {
    return wrapHistory(SessionManager.inMemory(cwd, undefined, rows));
  },
  async list(cwd: string, directory: string) {
    const sessions = await SessionManager.list(cwd, directory);
    return sessions.map(({ path, name, modified, firstMessage, messageCount, parentSessionPath }) =>
      ({ path, name, modified, firstMessage, messageCount, parentSessionPath }));
  },
};
