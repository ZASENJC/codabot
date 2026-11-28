import type { AiAssistantMessage, AiAssistantMessageEvent, AiUsage } from "@coda/contracts/ai";
import type { ToolResult } from "@coda/contracts/agent/toolCalls";
import type { KernelMediaContent } from "@coda/contracts/kernelEvent";
import type { HostHistory, HostHistoryMessage } from "./history";

/** 当前宿主在流式回合中使用的通知。与持久文件格式、C3 线协议分别演进。 */
export type HostSessionEvent =
  | { type: "message_start" | "message_end"; message: HostHistoryMessage }
  | { type: "message_update"; assistantMessageEvent: AiAssistantMessageEvent }
  | { type: "tool_execution_start"; toolName: string; toolCallId: string; args: Record<string, unknown> }
  | { type: "tool_execution_update"; toolName: string; toolCallId: string; partialResult: ToolResult }
  | { type: "tool_execution_end"; toolName: string; toolCallId: string; result: ToolResult; isError: boolean }
  | { type: "model_retry"; attempt: number; code: string }
  | { type: "compaction_start"; reason?: "manual" | "threshold" | "overflow" }
  | { type: "compaction_end"; reason: "manual" | "threshold" | "overflow"; result?: { summary: string }; errorMessage?: string };

export interface HostPromptContext {
  systemPrompt(): string;
  runtimeContext(): string[];
  summarize?(request: { systemPrompt: string; prompt: string; signal: AbortSignal }): Promise<{ text: string; usage?: AiUsage }>;
}

/** 进程内产品会话。历史、授权、工具可见性与模型选择由调用者提供。 */
export type QueuedInput = { text: string } | { customType: string; content: string; display: boolean; details?: unknown };
type QueueResult = { steering: string[]; followUp: string[]; ordered?: QueuedInput[] };
export interface HostAgentSession {
  readonly contextWindow?: number;
  readonly lastAssistant?: AiAssistantMessage;
  readonly streamingMessage?: HostHistoryMessage;
  subscribe(listener: (event: HostSessionEvent) => void): () => void;
  /** `media`：随这条用户消息发送的 codaKernel/1.1 音视频与资源引用（工作区相对路径）。 */
  prompt(text: string, options?: { expandPromptTemplates?: boolean; media?: readonly KernelMediaContent[] }): Promise<void>;
  steer(text: string): Promise<void>;
  hasQueuedCustomMessage(type: string): boolean | Promise<boolean>;
  sendCustomMessage(message: { customType: string; content: string; display: boolean; details?: unknown }, options: { deliverAs: "steer" }): Promise<void>;
  getSteeringMessages(): readonly string[] | Promise<readonly string[]>;
  clearQueue(): QueueResult | Promise<QueueResult>;
  refreshContext(): void;
  setActiveTools(names: string[]): void | Promise<void>;
  reloadResources(): Promise<void>;
  setKeepRecentTokens(tokens: number): void;
  transformMessages(transform: (messages: HostHistoryMessage[], projectionHistory?: HostHistory) => HostHistoryMessage[]): void;
  transformPayload(transform: (payload: unknown, protocol: string) => Promise<unknown>, assertNativeProjection?: () => void): void;
  compact(): Promise<unknown>;
  abort(): Promise<void>;
  abortCompaction(): void;
  dispose(): void;
}
