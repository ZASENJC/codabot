import type { ClientKernelCatalog } from "../clientPolicy";
import type { CanvasToolCall, QuestionRequest, ToolCall, TrajectoryLane } from "./toolCalls";
import type { ThinkingLevel } from "../modelReasoning";

export type { TrajectoryLane };

// 宿主提供给会话输入框的本地动作，仅在当前页面执行。
export type SlashActionItem = {
  name: string;
  title: string;
  description: string;
  keywords: string;
  run(): void;
};

// answered：提问已提交回答或已结束等待（如选人/授权后工具仍在执行）；skipped：页面本次取消了选择。
// permissionAnswer 保存服务端接受的权限选项，null 表示等待被中止。
export type AgentQuestion = QuestionRequest & { callId: string; answered?: boolean; skipped?: boolean; permissionAnswer?: string | null };
export type AgentToolCall = ToolCall & { question?: AgentQuestion };

export type AgentMention = {
  id: string;
  label: string;
  source:
    | { kind: "canvas"; canvasId: string; canvasName: string; nodeId: string; nodeName: string; outputId: string; outputName: string }
    // 全局素材库已于 2026-12-08 移除：新消息不再产生 asset 来源，只在旧会话记录里出现。
    | { kind: "asset"; path: string };
  dataType: string;
  value: unknown;
};

export type AgentStats = {
  tokens: { input: number; output: number; cacheRead: number; cacheWrite: number; total: number };
  tokensPerSecond?: number;
};

export type AgentContext = { tokens: number | null; contextWindow: number; percent: number | null };

export type AgentSubAgent = {
  file: string;
  parentFile: string;
  name: string;
  task: string;
  status: "running" | "completed" | "error" | "limited" | "cancelled" | "inputRequired";
  result?: string;
  providerId?: string;
  modelId?: string;
  thinkingLevel?: ThinkingLevel;
  context?: "fresh" | "fork";
  forkedFrom?: { file: string; leafId?: string };
};

export type AgentGoalRound = {
  goalId: string;
  roundIndex: number;
  maxGoalRounds: number;
};

export type GoalStatus = "active" | "paused" | "completed" | "blocked" | "cancelled";

export type GoalEventKind = "created" | "resumed" | "roundStarted" | "paused" | "completed" | "blocked" | "cancelled";

export type GoalPauseReason =
  | "maxRoundsReached"
  | "requestBudgetReached"
  | "noProgress"
  | "turnError"
  | "ownerDenied"
  | "userStopped"
  | "pageDetached"
  | "interrupted";

export type SessionGoalSnapshot = {
  goalId: string;
  revision: number;
  status: GoalStatus;
  objective: string;
  maxGoalRounds: number;
  maxGoalRequests: number;
  segmentRounds: number;
  segmentRequests: number;
  totalRounds: number;
  createdAt: string;
  updatedAt: string;
  pauseReason: GoalPauseReason | null;
  summary: string | null;
  running: boolean;
};

// 原生菜单由本轮 CLI 权威提供，只暴露显示名和不透明选项标识，不含登录信息或权限档位。
export type BotKernel = "codacli" | "codex" | "codexCoda" | "agy";
export type BotKernelCatalog = ClientKernelCatalog & { type: "kernelCatalog"; kernel: "codex" | "agy" };

export type AgentEvent =
  | BotKernelCatalog
  | { type: "text" | "thinking"; blockId: string; delta?: string; content?: string; done?: boolean; startedAt?: number; durationMs?: number }
  | { type: "modelRetry"; attempt: number; code: string }
  | { type: "compaction"; active: boolean }
  | { type: "tool"; blockId: string; tool: AgentToolCall }
  | ({ type: "canvasCall"; callId: string } & CanvasToolCall)
  // Coda 操作 Work 工作台：由发起这轮对话的页面在后台工作台执行，directory 为目标工程。
  | ({ type: "workbenchCall"; callId: string; directory: string } & CanvasToolCall)
  | ({ type: "question"; toolCallId: string } & AgentQuestion)
  | { type: "questionSettled"; callId: string; toolCallId?: string; reason: "answered" | "skipped" | "cancelled" | "timedOut" | "interrupted" | "closed"; interruptedBy?: string; taskId?: string }
  | { type: "error"; message: string; code?: string; noCharge?: boolean }
  | { type: "session"; file: string }
  | { type: "userMessage"; id: string; content?: string; attachments?: { name: string; path: string; mimeType: string }[]; mentions?: AgentMention[]; link?: { kind: "ask" | "tell"; source: string; hostId?: string }; goalRound?: AgentGoalRound }
  | { type: "statusReply"; id: string; content: string; stepBlockPrefix?: string; speaker?: string; speakerFile?: string; at: string }
  | { type: "goalEvent"; event: GoalEventKind; goal: SessionGoalSnapshot }
  | { type: "subAgent"; agent: AgentSubAgent }
  | { type: "subAgentEvent"; file: string; event: AgentEvent }
  | { type: "report"; parentFile: string; file: string; name: string; content: string; id: string }
  | { type: "accepted" }
  | { type: "stats"; stats: AgentStats; contextUsage?: AgentContext }
  | { type: "done"; cancelled?: boolean };
