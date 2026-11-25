import type { AiContext, AiEventStream, AiSimpleStreamOptions } from "@coda/contracts/ai";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";

export interface HostModelDescription {
  modelId: string;
  label: string;
  providerLabel: string;
  protocol: "openai-completions" | "openai-responses" | "anthropic-messages";
  contextWindow: number;
  maxOutputTokens: number;
  reasoningLevels: readonly ThinkingLevel[];
}

export interface HostModelStreamOptions extends AiSimpleStreamOptions {
  signal?: AbortSignal;
  maxTokens?: number;
  sessionId?: string;
  reasoning?: ThinkingLevel;
}

/** 进程内由宿主绑定的传输。账号、凭据、工程和目标地址均由宿主在请求时核验。 */
export interface HostModelBinding {
  readonly model: HostModelDescription;
  readonly effectiveThinkingLevel: Exclude<ThinkingLevel, "ultra">;
  stream(context: AiContext, options?: HostModelStreamOptions, purpose?: "chat" | "compaction"): Pick<AiEventStream, "result" | typeof Symbol.asyncIterator>;
}
