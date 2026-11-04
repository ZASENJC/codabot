type PendingRequest = { kind: "media" | "chat"; projectId: string; requestId: string; payload: Record<string, unknown> };

function key(userId: string, projectId: string, kind: PendingRequest["kind"]) { return `coda.pending:${userId}:${projectId}:${kind}`; }
export function readPending(userId: string, projectId: string, kind: PendingRequest["kind"]): PendingRequest | null {
  const value = localStorage.getItem(key(userId, projectId, kind));
  if (!value) return null;
  const record = JSON.parse(value) as PendingRequest;
  if (record.kind !== kind || record.projectId !== projectId || !/^[a-f0-9-]{36}$/i.test(record.requestId) || !record.payload || typeof record.payload !== "object") throw new Error("本机待确认请求记录无效，请保留记录并联系管理员");
  return record;
}
export function beginPending(userId: string, projectId: string, kind: PendingRequest["kind"], payload: Record<string, unknown>) {
  if (readPending(userId, projectId, kind)) throw new Error("请先查询上次提交的原请求");
  const record: PendingRequest = { kind, projectId, requestId: crypto.randomUUID(), payload };
  // 先保存原请求，再发送；本机存储不可用时不触发生成，也不保存任何供应商密钥。
  localStorage.setItem(key(userId, projectId, kind), JSON.stringify(record));
  return record;
}
export function finishPending(userId: string, projectId: string, kind: PendingRequest["kind"], requestId: string) {
  if (readPending(userId, projectId, kind)?.requestId === requestId) localStorage.removeItem(key(userId, projectId, kind));
}
