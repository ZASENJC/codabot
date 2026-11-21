export type AiJson = null | boolean | number | string | readonly AiJson[] | AiJsonObject;
export type AiJsonObject = { [key: string]: AiJson };
export type AiThinkingLevel = "minimal" | "low" | "medium" | "high" | "xhigh" | "max";
export type AiStopReason = "pending" | "stop" | "length" | "toolUse" | "error" | "aborted" | "deferred";

export type AiTextContent = { type: "text"; text: string; textSignature?: string };
export type AiThinkingContent = { type: "thinking"; thinking: string; thinkingSignature?: string; redacted?: boolean };
export type AiImageContent = { type: "image"; data: string; mimeType: string };
export type AiToolCall = {
  type: "toolCall";
  id: string;
  name: string;
  arguments: AiJsonObject;
  thoughtSignature?: string;
  namespace?: string;
  argumentsError?: string;
};

export type AiUsage = {
  input: number;
  output: number;
  cacheRead: number;
  cacheWrite: number;
  cacheWrite1h?: number;
  reasoning?: number;
  totalTokens: number;
  cost: {
    input: number;
    output: number;
    cacheRead: number;
    cacheWrite: number;
    total: number;
    totalFromProvider?: boolean;
  };
};

export type AiTool = {
  name: string;
  description: string;
  parameters: object;
  constrainedSampling?: false | { type: "json_schema"; strict: "prefer" | "require" }
    | { type: "grammar"; variants: { openai_lark?: string; openai_regex?: string } };
};

export type AiSystemMessage = {
  role: "system";
  content: string | AiTextContent[];
  sections?: Record<string, string | null>;
  toolsAdded?: AiTool[];
  toolsRemoved?: { name: string }[];
  timestamp: number;
};
export type AiUserMessage = { role: "user"; content: string | (AiTextContent | AiImageContent)[]; timestamp: number };
export type AiAssistantMessage = {
  role: "assistant";
  content: (AiTextContent | AiThinkingContent | AiToolCall)[];
  api: string;
  provider: string;
  model: string;
  responseModel?: string;
  responseId?: string;
  providerThinkingLevel?: string;
  thinkingLevel?: AiThinkingLevel | "off";
  usage: AiUsage;
  stopReason: AiStopReason;
  errorMessage?: string;
  rawStopReason?: string;
  endTurn?: boolean;
  timestamp: number;
  durationMs?: number;
};
export type AiToolResultMessage = {
  role: "toolResult";
  toolCallId: string;
  toolName: string;
  content: (AiTextContent | AiImageContent)[];
  details?: AiJson;
  usage?: AiUsage;
  isError: boolean;
  timestamp: number;
  durationMs?: number;
};
export type AiMessage = AiSystemMessage | AiUserMessage | AiAssistantMessage | AiToolResultMessage;
export type AiContext = { systemPrompt?: string; messages: AiMessage[]; tools?: AiTool[] };
export type AiTranscriptContext = { messages: AiMessage[] };
export type AiHttpMessage = AiUserMessage | AiAssistantMessage | AiToolResultMessage;
export type AiHttpContext = { systemPrompt?: string; messages: AiHttpMessage[]; tools?: AiTool[] };

export type AiAssistantMessageEvent = { type: "start"; partial: AiAssistantMessage }
  | { type: "text_start" | "thinking_start" | "toolcall_start"; contentIndex: number; partial: AiAssistantMessage }
  | { type: "text_delta" | "thinking_delta" | "toolcall_delta"; contentIndex: number; delta: string; partial: AiAssistantMessage }
  | { type: "text_end" | "thinking_end"; contentIndex: number; content: string; partial: AiAssistantMessage }
  | { type: "toolcall_end"; contentIndex: number; toolCall: AiToolCall; partial: AiAssistantMessage }
  | { type: "done"; reason: "stop" | "length" | "toolUse" | "deferred"; message: AiAssistantMessage }
  | { type: "error"; reason: "aborted" | "error"; error: AiAssistantMessage };

export interface AiEventStream extends AsyncIterable<AiAssistantMessageEvent> {
  push(event: AiAssistantMessageEvent): void;
  end(result?: AiAssistantMessage): void;
  result(): Promise<AiAssistantMessage>;
}

export type AiModelCost = {
  input: number;
  output: number;
  cacheRead: number;
  cacheWrite: number;
  tiers?: { input: number; output: number; cacheRead: number; cacheWrite: number; inputTokensAbove: number }[];
};
export type AiOpenAiCompletionsCompat = {
  supportsStore?: boolean;
  supportsDeveloperRole?: boolean;
  supportsReasoningEffort?: boolean;
  supportsUsageInStreaming?: boolean;
  supportsFinishReason?: boolean;
  maxTokensField?: "max_completion_tokens" | "max_tokens";
  requiresToolResultName?: boolean;
  requiresAssistantAfterToolResult?: boolean;
  requiresThinkingAsText?: boolean;
  requiresReasoningContentOnAssistantMessages?: boolean;
  thinkingFormat?: "ant-ling" | "baseten" | "chat-template" | "deepseek" | "openai" | "openrouter" | "qwen" | "qwen-chat-template" | "string-thinking" | "together" | "zai";
  chatTemplateKwargs?: Record<string, any>;
  chatTemplateArgs?: Record<string, any>;
  openRouterRouting?: Record<string, any>;
  vercelGatewayRouting?: { only?: string[]; order?: string[] };
  zaiToolStream?: boolean;
  thinkingTokenBudgetField?: "thinking_budget" | "thinking_budget_tokens" | "thinking_token_budget";
  supportsThinkingTokenBudget?: boolean;
  supportsOpenAIGrammarTools?: boolean;
  supportsMidConvoSystemMessages?: boolean;
  supportsMidConvoToolAdditions?: boolean;
  supportsStrictMode?: boolean;
  cacheControlFormat?: "anthropic";
  sendSessionAffinityHeaders?: boolean;
  sessionAffinityFormat?: "openai" | "openai-nosession" | "openrouter";
  supportsLongCacheRetention?: boolean;
  vllmPriority?: number;
};
export type AiOpenAiResponsesCompat = {
  supportsDeveloperRole?: boolean;
  supportsMidConvoSystemMessages?: boolean;
  sessionAffinityFormat?: "openai" | "openai-nosession" | "openrouter";
  supportsLongCacheRetention?: boolean;
  supportsStrictMode?: boolean;
  supportsOpenAIGrammarTools?: boolean;
  supportsAdditionalTools?: boolean;
  supportsToolSearch?: boolean;
  supportsExplicitPromptCacheMode?: boolean;
  supportsMidConvoEffort?: boolean;
  supportsMaxOutputTokens?: boolean;
};
export type AiModel<TApi extends string = string> = {
  id: string;
  name: string;
  api: TApi;
  provider: string;
  baseUrl: string;
  input: ("text" | "image")[];
  cost: AiModelCost;
  headers?: Record<string, string>;
  type?: "chat";
  reasoning: boolean;
  thinkingLevelMap?: Partial<Record<AiThinkingLevel | "off", string | null>>;
  contextWindow: number;
  maxTokens: number;
  samplingParams?: Record<string, unknown>;
  samplingParamsByThinkingLevel?: Partial<Record<AiThinkingLevel | "off", Record<string, unknown>>>;
  compat?: TApi extends "openai-completions" ? AiOpenAiCompletionsCompat
    : TApi extends "openai-responses" | "azure-openai-responses" | "openai-codex-responses" ? AiOpenAiResponsesCompat
      : TApi extends "anthropic-messages" ? Record<string, unknown> : never;
};

export type AiSimpleStreamOptions = {
  onPayload?: (payload: unknown, model: AiModel<any>) => unknown | undefined | Promise<unknown | undefined>;
};
