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
