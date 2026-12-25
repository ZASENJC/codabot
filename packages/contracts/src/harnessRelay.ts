/** 只给设备本机主人的管理视图。接力调用方不能读取列表或批准自己。 */
export type { HarnessDevice, HarnessPairRequest, HarnessHandback, HarnessRelayState } from "./clientPolicy";

export type HarnessRelayDecision =
  | { action: "approve" | "reject"; id: string }
  | { action: "revoke"; key: string }
  | { action: "reclaim"; epoch: string };

export type HarnessRelayEvent =
  | { type: "snapshot"; seq: number; session: Record<string, unknown> }
  | { type: "sessionDelta"; seq: number; preserve: number; session: Record<string, unknown> }
  | { type: "term.snapshot"; terminalId: string; seq: number; cols: number; rows: number; data: string }
  | { type: "term.output"; terminalId: string; seq: number; data: string }
  | { type: "term.removed"; terminalId: string }
  | { type: "state"; status: string };

/**
 * Bot 接力观看流。`session` 只带最后若干条消息，`offset` 是它们在完整历史里的起点；
 * `reset` 表示历史被改写，手机需重新补齐更早的部分。`sessionDelta` 的 `preserve` 是完整历史里的绝对位置。
 * `list` 只通知角色列表修订变化，列表本身另行请求。
 */
export type BotRelayEvent =
  | { type: "session"; seq: number; offset: number; total: number; reset: boolean; session: Record<string, unknown> }
  | { type: "sessionDelta"; seq: number; preserve: number; session: Record<string, unknown> }
  | { type: "list"; revision: string };
