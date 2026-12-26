import type {
  AgentContext,
  BotKernel,
  AgentGoalRound,
  AgentMention,
  AgentStats,
  AgentSubAgent,
  AgentToolCall,
  GoalEventKind,
  GoalPauseReason,
  GoalStatus,
  SessionGoalSnapshot,
} from "@coda/contracts/agent/types";

export type {
  AgentGoalRound,
  GoalEventKind,
  GoalPauseReason,
  GoalStatus,
  SessionGoalSnapshot,
};

export type AgentAttachment = { name: string; path: string; mimeType: string; file?: File };

export type AgentMessagePart =
  | { id: string; type: "text"; content: string }
  | { id: string; type: "thinking"; content: string; collapsed?: boolean; duration?: number; startedAt?: number; durationMs?: number }
  | { id: string; type: "tool"; tool: AgentToolCall; collapsed?: boolean; startedAt?: number; durationMs?: number };

export type GroupMessageReplyTo = {
  id: string;
  seq: number;
  speakerName: string;
  preview: string;
  batchSeqs?: number[];
  deleted?: boolean;
};

export type GroupMessageMeta = {
  seq: number;
  kind: "owner" | "memberAck" | "memberMidReply" | "memberReply" | "memberInterrupt" | "memberError" | "memberAborted";
  runId?: string;
  segmentId?: string;
  clientRequestId?: string;
  replyTo?: GroupMessageReplyTo;
  target?: { file: string; name: string; storeId?: string };
  interruptedBy?: { file: string; name: string; storeId?: string };
  mentions?: string[];
  tainted?: boolean;
  cascadeRootId?: string;
  cascadeDepth?: number;
  interrupted?: boolean;
  modelFallback?: { configuredModelId: string; effectiveModelId: string; reason: string };
};

export type AgentMessage = {
  kernel?: BotKernel;
  id: string;
  entryId?: string;
  replyTo?: string;
  role: "user" | "assistant";
  content: string;
  attachments?: AgentAttachment[];
  mentions?: AgentMention[];
  parts?: AgentMessagePart[];
  streaming?: boolean;
  statusReply?: boolean;
  memberSpeaker?: { file: string; name: string; storeId?: string };
  groupMessage?: GroupMessageMeta;
  error?: string;
  cancelled?: boolean;
  report?: { file: string; name: string; kind?: "group" };
  // bot：不是主人亲自发送的消息（其他 bot、群聊主持、例行任务）的来源。
  relay?: { kind: "bot" | "group" | "timer"; name: string; file?: string };
  // 会话目标自动续跑轮次的宿主标注，前端渲染为居中分隔条，不显示为主人气泡。
  goalRound?: AgentGoalRound;
  // 群聊：主人右键 @ 某位成员单独传话，不经主持。
  directTo?: { file: string; name: string };
  // Harness 远程联调：远端终端经 coda-local ask / tell 发来的消息（不是主人亲自发送）。
  link?: { kind: "ask" | "tell"; source: string; hostId?: string; messageId?: string };
  // bot：主人在回复中追加、还在排队等送达的消息（服务端读取会话时附在末尾，还没有会话条目）。
  queued?: boolean;
  unconfirmed?: true;
  at?: string;
};

// bot 会话开场：按名称生成的开场白与启动推荐，生成中或失败时只带状态。
export type AgentIntro = { greeting?: string; suggestions?: string[]; loading?: boolean; error?: string };

export type AgentHistory = { file: string; name: string; modified: string; messageCount: number; archived?: boolean };

/** 页面里的子代理：比会话记录多一项运行中的当前动作。 */
export type LiveSubAgent = AgentSubAgent & { activity?: string };

export type AgentConversation = {
  modelRetry?: number;
  historyId?: string;
  leafId?: string | null;
  requestReceipts?: string[];
  file: string;
  name: string;
  messages: AgentMessage[];
  providerId?: string;
  modelId?: string;
  thinkingLevel?: string;
  // 本会话自选的上下文窗口与最大输出；未设置时按模型上限。
  contextWindow?: number;
  maxOutputTokens?: number;
  stats?: AgentStats;
  contextUsage?: AgentContext;
  parentFile?: string;
  subAgents?: LiveSubAgent[];
  goal?: SessionGoalSnapshot | null;
  running?: boolean;
  archived?: boolean;
};
