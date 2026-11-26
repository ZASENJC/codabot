import type { HostHistory, HostHistoryEntry, HostHistoryMessage } from "@coda/agent-kernel";

type Edit = Extract<HostHistoryEntry, { type: "context_edit" }>;

function selectedEntries(branch: HostHistoryEntry[]) {
  const boundary = branch.findLastIndex(entry => entry.type === "compaction");
  const checkpoint = branch[boundary];
  if (checkpoint?.type !== "compaction") return branch;
  const first = branch.findIndex(entry => entry.id === checkpoint.firstKeptEntryId);
  const kept = first < 0 ? [] : branch.slice(first, boundary).filter(entry => entry.type !== "compaction"
    && !(entry.type === "message" && entry.message.role === "system"));
  return [checkpoint, ...kept, ...branch.slice(boundary + 1)];
}

function entryMessages(entry: HostHistoryEntry): HostHistoryMessage[] {
  const timestamp = Date.parse(entry.timestamp);
  switch (entry.type) {
    case "message": {
      const message = entry.message;
      if (message.role === "system" && message.content == null) return [{ ...message, content: "" }];
      if ((message.role === "user" || message.role === "assistant" || message.role === "toolResult") && message.content == null) return [{ ...message, content: [] }];
      return [message];
    }
    case "custom_message": return [{ role: "custom", customType: entry.customType, details: entry.details,
      display: entry.display, content: entry.content ?? [], timestamp }];
    case "branch_summary": return entry.summary ? [{ role: "branchSummary", summary: entry.summary, fromId: entry.fromId, timestamp }] : [];
    case "compaction": return [...(entry.systemMessage ? [entry.systemMessage] : []),
      { role: "compactionSummary", summary: entry.summary, tokensBefore: entry.tokensBefore, timestamp }];
    default: return [];
  }
}

export function projectedEntries(history: HostHistory) {
  const entries = selectedEntries(history.getBranch());
  const edits = new Map<string, Edit["replacement"]>();
  for (const entry of entries) if (entry.type === "context_edit") edits.set(entry.targetId, entry.replacement);
  return entries.flatMap(entry => {
    const edit = edits.get(entry.id);
    if (edit === null) return [];
    return entryMessages(entry).map(message => {
      if (!edit || (message.role !== "user" && message.role !== "assistant" && message.role !== "toolResult" && message.role !== "custom")) return { entry, message };
      // 目标行决定正文的联合类型；历史映射已按目标角色校验替换块。
      const content = typeof edit.content === "string" && (message.role === "assistant" || message.role === "toolResult")
        ? [{ type: "text", text: edit.content }] : edit.content;
      return { entry, message: { ...message, content } as HostHistoryMessage };
    });
  });
}

export function projectedMessages(history: HostHistory): HostHistoryMessage[] {
  return projectedEntries(history).map(({ message }) => message);
}

export function historySelection(history: HostHistory): ReturnType<HostHistory["selection"]> {
  let model: { provider: string; modelId: string } | null = null;
  let thinkingLevel = "off";
  for (const entry of history.getBranch()) {
    if (entry.type === "thinking_level_change") thinkingLevel = entry.thinkingLevel;
    if (entry.type === "model_change") model = { provider: entry.provider, modelId: entry.modelId };
    if (entry.type === "message" && entry.message.role === "assistant") model = { provider: entry.message.provider, modelId: entry.message.model };
  }
  return { model, thinkingLevel, hasMessages: projectedMessages(history).length > 0 };
}
