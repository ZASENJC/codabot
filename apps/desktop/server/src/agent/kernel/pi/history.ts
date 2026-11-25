import { estimateTokens, getLastAssistantUsage, SessionManager, SettingsManager, shouldCompact } from "@earendil-works/pi-coding-agent";
import { getCurrentSystemMessage } from "@earendil-works/pi-ai";
import type { HostHistory, HostHistoryRow } from "@coda/agent-kernel";
import { calculateContextTokens } from "@/agent/runtime/context";

const managers = new WeakMap<HostHistory, SessionManager>();

// 沿用 pi 1.5 的 estimateProjectedContextTokens。原生 usage 已在 projectSession 按助手行归并。
export function compactTokensBefore(history: HostHistory, liveSystem: () => { content: string; toolChars: number }): number {
  const manager = unwrapHistory(history);
  const branch = manager.getBranch();
  const barrier = branch.findLastIndex(entry => entry.type === "context_edit" || entry.type === "compaction");
  const usage = getLastAssistantUsage(branch.slice(barrier + 1));
  const { messages } = manager.buildSessionProjection();
  const index = usage ? messages.findLastIndex(message => message.role === "assistant" && message.usage === usage) : -1;
  if (usage && index >= 0) {
    return messages.slice(index + 1).reduce((sum, m) => sum + estimateTokens(m), calculateContextTokens(usage));
  }
  const system = getCurrentSystemMessage(messages.filter(m => m.role === "system"));
  let systemTokens: number;
  if (system) systemTokens = estimateTokens(system);
  else {
    // 纯原生分支只保存对话正文，使用宿主当前的系统提示与工具声明补全首次估算。
    const { content, toolChars } = liveSystem();
    systemTokens = Math.ceil((content.length + toolChars) / 4);
  }
  return messages.reduce((sum, m) => m.role === "system" ? sum : sum + estimateTokens(m), systemTokens);
}

// 与 createPiSession 相同，使用 SDK 内存设置；应用只覆盖 keepRecentTokens，不覆盖阈值预留。
export function needsPromptCompaction(history: HostHistory, model: { modelId: string; contextWindow: number }, liveSystem: () => { content: string; toolChars: number }): boolean {
  const manager = unwrapHistory(history);
  const last = manager.buildSessionProjection().messages.findLast(message => message.role === "assistant");
  if (!last) return false;
  const boundary = manager.getBranch().findLast(entry => entry.type === "compaction");
  if (boundary && last.timestamp <= Date.parse(boundary.timestamp)) return false;
  return exceedsCompactionThreshold(compactTokensBefore(history, liveSystem), model);
}

export function exceedsCompactionThreshold(tokens: number, model: { modelId: string; contextWindow: number }): boolean {
  const settings = SettingsManager.inMemory().getCompactionSettings({ provider: "newApi", id: model.modelId });
  return shouldCompact(tokens, model.contextWindow, settings);
}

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
  trackWrites(history: HostHistory, commit: (entry: Exclude<HostHistoryRow, { type: "session" }>, write: () => void) => void) {
    const manager = unwrapHistory(history);
    const persist = manager._persist.bind(manager);
    manager._persist = entry => commit(entry, () => persist(entry));
  },
  memory(cwd: string, rows?: HostHistoryRow[]): HostHistory {
    return wrapHistory(SessionManager.inMemory(cwd, undefined, rows));
  },
  // SDK 把 _persist 放在追加提交点，抛错会同时回滚 leaf 与索引。宿主保留同一个 HostHistory
  // 引用供工具与页面使用，原生刷新时替换内部投影。SDK 本身始终以内存模式持有 C3。
  project(history: HostHistory | undefined, cwd: string, rows: HostHistoryRow[], path: string | undefined,
    persist: (entry: Exclude<HostHistoryRow, { type: "session" }>) => void) {
    const manager = SessionManager.inMemory(cwd, undefined, rows);
    manager.getSessionFile = () => path;
    manager._persist = persist;
    const view = wrapHistory(manager);
    if (!history) return view;
    Object.assign(history, view);
    managers.set(history, manager);
    return history;
  },
};
