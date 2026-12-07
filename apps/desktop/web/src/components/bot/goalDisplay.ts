import type { GoalPauseReason, SessionGoalSnapshot } from "@/components/agent/types";

export const defaultMaxGoalRounds = 8;
export const defaultMaxGoalRequests = 128;
export const minGoalObjectiveChars = 4;
export const maxGoalObjectiveChars = 2000;

// 持久化会话目标实机验收前仅在前端开关开启时展示入口，绝不向后端发送预览标志。
export function isSessionGoalPreviewEnabled(): boolean {
  try {
    return globalThis.localStorage?.getItem("codaSessionGoalPreview") === "1";
  } catch {
    return false;
  }
}

export function isGoalTerminal(goal: SessionGoalSnapshot | null | undefined): boolean {
  return Boolean(goal && (goal.status === "completed" || goal.status === "blocked" || goal.status === "cancelled"));
}

export function clampGoalRounds(value: number | undefined): number {
  const numeric = Number(value);
  if (!Number.isFinite(numeric)) return defaultMaxGoalRounds;
  return Math.min(30, Math.max(1, Math.round(numeric)));
}

const goalPauseShortLabels: Record<GoalPauseReason, string> = {
  maxRoundsReached: "目标已暂停 · 已达轮数上限",
  requestBudgetReached: "目标已暂停 · 已达请求上限",
  noProgress: "目标已暂停 · 连续空转",
  turnError: "目标已暂停 · 本轮出错",
  ownerDenied: "目标已暂停 · 已拒绝授权",
  userStopped: "目标已暂停 · 已手动停止",
  pageDetached: "目标已暂停 · 页面已离开",
  interrupted: "上次运行已中断",
};

export const goalPauseDescriptions: Record<GoalPauseReason, string> = {
  maxRoundsReached: "本段续跑已达到设定的轮数上限，如需继续推进可点击「继续」开启下一段。",
  requestBudgetReached: "本段续跑已达到模型请求次数上限，如需继续推进可点击「继续」开启下一段。",
  noProgress: "连续 3 轮未执行有效变更，已自动熔断暂停以避免空转消耗。",
  turnError: "本轮执行遇到错误，已暂停推进，不会自动重试。",
  ownerDenied: "本轮授权请求已被拒绝，当前轮收尾后已暂停。",
  userStopped: "已按你的操作停止推进，可随时继续或终止该目标。",
  pageDetached: "页面已断开，当前目标已暂停。",
  interrupted: "上次运行在应用关闭或重启时中断，不会自动续跑；可手动继续或终止。",
};

export function goalStatusLabel(goal: SessionGoalSnapshot): string {
  if (goal.running) {
    return goal.segmentRounds > 0
      ? `目标推进中 · 第 ${goal.segmentRounds}/${goal.maxGoalRounds} 轮`
      : "目标推进中";
  }
  if (goal.status === "completed") return "目标已完成";
  if (goal.status === "blocked") return "目标受阻";
  if (goal.status === "cancelled") return "目标已终止";
  if (goal.pauseReason) return goalPauseShortLabels[goal.pauseReason];
  return "目标已暂停";
}

export function goalSummaryHeading(goal: SessionGoalSnapshot): string {
  if (goal.status === "completed") return "完成说明";
  if (goal.status === "blocked") return "受阻说明";
  if (goal.status === "cancelled") return "终止说明";
  return "暂停说明";
}
