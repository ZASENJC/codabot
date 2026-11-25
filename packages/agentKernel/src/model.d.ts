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

/** 受信模型目录与本轮工程、设备派生。私有控制通道只转发这组公开元数据。 */
export type HostKernelRoute = Pick<HostModelDescription, "modelId" | "protocol" | "contextWindow" | "maxOutputTokens" | "reasoningLevels"> & {
  streaming: boolean;
  toolCalls: boolean;
  target: { kind: "online"; tenant: "coda" | "siteA" | "siteB"; epoch: string }
    | { kind: "custom"; providerId: string; deviceAccess: "localOwner" | "remote" };
};

/** 进程内由宿主绑定的传输。账号、凭据、工程和目标地址均由宿主在请求时核验。 */
export interface HostModelBinding {
  resolveKernelRoute?(signal: AbortSignal): Promise<HostKernelRoute>;
  readonly requestedThinkingLevel?: ThinkingLevel;
  readonly model: HostModelDescription;
  readonly effectiveThinkingLevel: Exclude<ThinkingLevel, "ultra">;
  stream(context: AiContext, options?: HostModelStreamOptions, purpose?: "chat" | "compaction"): Pick<AiEventStream, "result" | typeof Symbol.asyncIterator>;
}
