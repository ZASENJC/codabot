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

/** 仅供本代私有控制通道使用。Magpie 授权含临时桥接凭据，不能记录或持久化。 */
export type HostKernelRoute = Pick<HostModelDescription, "modelId" | "protocol" | "contextWindow" | "maxOutputTokens" | "reasoningLevels"> & {
  streaming: boolean;
  toolCalls: boolean;
  vision: boolean;
  target: { kind: "online"; tenant: "coda" | "siteA" | "siteB"; epoch: string }
    | { kind: "custom"; providerId: string; deviceAccess: "localOwner" | "remote" }
    | { kind: "magpie"; providerId: "magpie"; deviceAccess: "localOwner"; bridge: { v1BaseUrl: string; apiKey: string; userAgent: string } };
};

/** 进程内由宿主绑定的传输。账号、凭据、工程和目标地址均由宿主在请求时核验。 */
export interface HostModelBinding {
  resolveKernelRoute?(signal: AbortSignal): Promise<HostKernelRoute>;
  readonly requestedThinkingLevel?: ThinkingLevel;
  readonly model: HostModelDescription;
  readonly effectiveThinkingLevel: Exclude<ThinkingLevel, "ultra">;
  stream(context: AiContext, options?: HostModelStreamOptions, purpose?: "chat" | "compaction"): Pick<AiEventStream, "result" | typeof Symbol.asyncIterator>;
}
