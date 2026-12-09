import axios from "axios";
import { shellRiskCodeLabels } from "@coda/bot";

// 权限连接器（docs/imConnectorDesign.md §4–§6）的前端数据形状，与 crates/codaRuntime/src/permissionConnector.rs 的视图一致。
export type GrantScope =
  | { kind: "connector"; connector: string }
  | { kind: "routine"; coda: string; routineId: string }
  | { kind: "memory"; store: string; memoryId: string };

export type GrantView = {
  id: string;
  scope: GrantScope;
  scopeKind: "connector" | "routine" | "memory";
  scopeTitle: string;
  tool: string;
  label: string;
  codes: string[];
  createdAt: number;
  createdVia: "pending" | "conversation";
  lastUsedAt?: number | null;
  useCount: number;
};

export type PendingSource =
  | { kind: "connector"; connector: string; chatType: string; targetId: string; senderName: string; messageId?: string; text: string }
  | { kind: "routine"; routineId: string; title?: string };

export type PendingView = {
  id: string;
  createdAt: number;
  status: "pending" | "approved" | "denied" | "expired";
  resolvedAt?: number | null;
  resolution?: "tool" | "task" | "once" | "deny" | null;
  note?: string | null;
  source: PendingSource;
  sourceTitle: string;
  coda: string;
  file: string;
  tool: string;
  label: string;
  preview: string;
  reason: string;
  codes: string[];
  memoryCards: { store: string; memoryId: string; title: string }[];
};

export type OwnerGroupView = { connector: string; groupId: string; member: string; claimedAt: number };

export type ConnectorState = {
  enabled: boolean;
  connectors: { id: string; name: string }[];
  owners: OwnerGroupView[];
  unionOwners: string[];
  grants: GrantView[];
  pending: PendingView[];
  claim?: {
    connector: string;
    expiresAt: number;
    wrongAttempts?: number;
    voided?: boolean;
    ownerMissing?: boolean;
    candidate?: { groupId: string; member: string; senderName: string; at: number } | null;
  } | null;
};

export type ResolveChoice = { decision: "tool" | "task" | "once" | "deny"; scope?: string; label: string };

export type CallAction = (action: string, input?: Record<string, unknown>) => Promise<unknown>;

const connectorNames: Record<string, string> = { qqOfficial: "QQ" };
const extraCodeLabels: Record<string, string> = { "vps.exec": "运行远端命令", "connector.change": "更改 IM 连接" };

export function connectorName(id: string) {
  return connectorNames[id] ?? id;
}

export function riskCodeLabel(code: string) {
  if (code === "*") return "全部";
  return shellRiskCodeLabels[code] ?? extraCodeLabels[code] ?? code;
}

function scopeKey(scope: GrantScope) {
  switch (scope.kind) {
    case "connector": return `connector:${scope.connector}`;
    case "routine": return `routine:${scope.coda}:${scope.routineId}`;
    case "memory": return `memory:${scope.store}:${scope.memoryId}`;
  }
}

/** 不能长期授权、只能逐次允许的编码：改 IM 连接，以及藏住路径的间接命令写法。 */
const onceOnlyCodes = new Set(["connector.change", "shell.opaque"]);

/** 一条待批请求可选的处理方式：工具授权只给 IM 来源；改连接、间接命令写法只能允许这一次。 */
export function resolveChoices(item: PendingView): ResolveChoice[] {
  const grantable = item.codes.length > 0 && !item.codes.some(code => onceOnlyCodes.has(code));
  const choices: ResolveChoice[] = [{ decision: "once", label: "允许这一次" }];
  if (grantable && item.source.kind === "connector") {
    choices.push({ decision: "tool", label: `以后在 ${connectorName(item.source.connector)} 上都允许` });
  }
  if (grantable && item.source.kind === "routine") {
    const title = item.source.title || "这条例行任务";
    choices.push({ decision: "task", scope: scopeKey({ kind: "routine", coda: item.coda, routineId: item.source.routineId }), label: `以后「${title}」里都允许` });
  }
  if (grantable) {
    for (const card of item.memoryCards) {
      choices.push({ decision: "task", scope: scopeKey({ kind: "memory", store: card.store, memoryId: card.memoryId }), label: `以后按记忆卡「${card.title || "未命名"}」执行时允许` });
    }
  }
  choices.push({ decision: "deny", label: "拒绝" });
  return choices;
}

export function statusText(item: PendingView) {
  const base = {
    pending: "等待批准",
    approved: { once: "已允许这一次", tool: "已长期允许", task: "已按任务卡允许", deny: "已拒绝" }[item.resolution ?? "once"],
    denied: "已拒绝",
    expired: "已过期（7 天未处理）",
  }[item.status];
  return item.note ? `${base} · ${item.note}` : base;
}

export function formatTime(ms?: number | null) {
  if (!ms) return "";
  const date = new Date(ms);
  const now = new Date();
  const sameDay = date.toDateString() === now.toDateString();
  return sameDay
    ? date.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" })
    : date.toLocaleDateString(undefined, { month: "numeric", day: "numeric" });
}

/** 会话里的授权卡直接调管理动作（设置面板经 pluginConfigForm 传入的 callAction 走同一接口）。 */
export async function permissionAction<T>(action: string, input: Record<string, unknown> = {}): Promise<T> {
  try {
    const { data } = await axios.post("/api/tools/action", { name: "permissionConnector", action, input }, { headers: { "x-coda-workspace": "1" } });
    if (data.code !== 200) throw new Error(data.message || "权限连接器暂时不可用");
    return data.data as T;
  } catch (error) {
    if (axios.isAxiosError<{ message?: string }>(error)) throw new Error(error.response?.data?.message || error.message || "权限连接器暂时不可用");
    throw error;
  }
}
