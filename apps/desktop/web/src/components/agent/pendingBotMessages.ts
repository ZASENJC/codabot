import type { AgentMessage } from "./types";

// 标签页重新加载时按服务端实际会话 ID 恢复（配对设备使用独立会话）。只保存已上传附件的路径。
export function pendingBotMessages(historyId?: string) {
  const prefix = historyId && `coda.pendingBot.${historyId}/`;
  type Pending = AgentMessage & { replacesId?: string };
  const pending = new Map<string, Pending>();
  if (prefix) {
    try {
      for (const key of Object.keys(sessionStorage)) {
        if (!key.startsWith(prefix)) continue;
        const message = JSON.parse(sessionStorage.getItem(key) ?? "null") as Pending | null;
        if (message?.role === "user" && typeof message.content === "string" && key === prefix + message.id) pending.set(message.id, message);
      }
    } catch { /* 存储不可用时本页仍保留原文。 */ }
  }
  function forget(id: string) {
    if (!pending.delete(id) || !prefix) return;
    try { sessionStorage.removeItem(prefix + id); } catch { /* 本页已核销。 */ }
  }
  // 明确失败只撤销这次尝试；确认（或主动删除）则一并核销它替代的旧记录。
  function settle(id: string) {
    let next: string | undefined = id;
    while (next && pending.has(next)) {
      const previous: string | undefined = pending.get(next)?.replacesId;
      forget(next);
      next = previous;
    }
  }
  return {
    get: (id: string) => pending.get(id),
    remember(id: string, source: AgentMessage, replacesId?: string) {
      const { content, attachments, mentions, directTo, at } = source;
      const message: Pending = { ...(replacesId ? { replacesId } : {}), role: "user", id, content, attachments, mentions, directTo, at, unconfirmed: true, error: "发送状态待确认" };
      pending.set(id, message);
      if (prefix) {
        try { sessionStorage.setItem(prefix + id, JSON.stringify(message)); } catch { /* 存储满时仍保留本页副本。 */ }
      }
    },
    forget, settle,
    recover(receipts: readonly string[] = []) {
      for (const id of receipts) settle(id);
      const replaced = new Set([...pending.values()].map(message => message.replacesId));
      return [...pending.values()].filter(message => !replaced.has(message.id));
    },
  };
}
