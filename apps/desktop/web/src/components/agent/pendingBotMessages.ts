import type { AgentMessage } from "./types";

// 标签页重新加载时按服务端实际会话 ID 恢复（配对设备使用独立会话）。只保存已上传附件的路径。
export function pendingBotMessages(historyId?: string) {
  const prefix = historyId && `coda.pendingBot.${historyId}/`;
  const pending = new Map<string, AgentMessage>();
  if (prefix) {
    try {
      for (const key of Object.keys(sessionStorage)) {
        if (!key.startsWith(prefix)) continue;
        const message = JSON.parse(sessionStorage.getItem(key) ?? "null") as AgentMessage | null;
        if (message?.role === "user" && typeof message.content === "string" && key === prefix + message.id) pending.set(message.id, message);
      }
    } catch { /* 存储不可用时本页仍保留原文。 */ }
  }
  function forget(id: string) {
    if (!pending.delete(id) || !prefix) return;
    try { sessionStorage.removeItem(prefix + id); } catch { /* 本页已核销。 */ }
  }
  return {
    get: (id: string) => pending.get(id),
    remember(id: string, source: AgentMessage) {
      const { content, attachments, mentions, directTo, at } = source;
      const message: AgentMessage = { role: "user", id, content, attachments, mentions, directTo, at, unconfirmed: true, error: "发送状态待确认" };
      pending.set(id, message);
      if (prefix) {
        try { sessionStorage.setItem(prefix + id, JSON.stringify(message)); } catch { /* 存储满时仍保留本页副本。 */ }
      }
    },
    forget,
    recover(receipts: readonly string[] = []) {
      for (const id of receipts) forget(id);
      return [...pending.values()];
    },
  };
}
