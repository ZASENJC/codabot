import { anthropicMessagesApi } from "@earendil-works/pi-ai/api/anthropic-messages.lazy";
import { openAICompletionsApi } from "@earendil-works/pi-ai/api/openai-completions.lazy";
import { openAIResponsesApi } from "@earendil-works/pi-ai/api/openai-responses.lazy";
import { DEEPSEEK_MODELS } from "@earendil-works/pi-ai/providers/deepseek.models";
import { MINIMAX_MODELS } from "@earendil-works/pi-ai/providers/minimax.models";
import { MOONSHOTAI_MODELS } from "@earendil-works/pi-ai/providers/moonshotai.models";
import { OPENAI_CODEX_MODELS } from "@earendil-works/pi-ai/providers/openai-codex.models";
import { OPENAI_MODELS } from "@earendil-works/pi-ai/providers/openai.models";
import { QWEN_TOKEN_PLAN_MODELS } from "@earendil-works/pi-ai/providers/qwen-token-plan.models";
import { XAI_MODELS } from "@earendil-works/pi-ai/providers/xai.models";
import { XIAOMI_MODELS } from "@earendil-works/pi-ai/providers/xiaomi.models";
import { ZAI_MODELS } from "@earendil-works/pi-ai/providers/zai.models";
import { normalizeContext, type Model, type OpenAICompletionsCompat, type OpenAIResponsesCompat } from "@earendil-works/pi-ai";
import type { AiContext, AiEventStream, AiTranscriptContext } from "@coda/contracts/ai";
import { createAiStreams, type AiDriverRequest, type AiProtocolDrivers, type OpenAiWireProtocol } from "@coda/server-kit/ai";

// 此相容參數屬目前 pi adapter，不是 Coda HTTP wire schema。
export const openAiCompat: OpenAICompletionsCompat = {
  supportsStore: false,
  supportsDeveloperRole: true,
  supportsReasoningEffort: false,
  supportsUsageInStreaming: true,
  supportsFinishReason: true,
  maxTokensField: "max_tokens",
  requiresToolResultName: false,
  requiresAssistantAfterToolResult: false,
  requiresThinkingAsText: false,
  requiresReasoningContentOnAssistantMessages: false,
  thinkingFormat: "openai",
  openRouterRouting: {},
  vercelGatewayRouting: {},
  chatTemplateKwargs: {},
  chatTemplateArgs: {},
  zaiToolStream: false,
  supportsThinkingTokenBudget: false,
  thinkingTokenBudgetField: undefined,
  supportsStrictMode: false,
  supportsOpenAIGrammarTools: false,
  cacheControlFormat: undefined,
  sendSessionAffinityHeaders: false,
  sessionAffinityFormat: "openai",
  supportsLongCacheRetention: false,
  vllmPriority: undefined,
};

export const openAiResponsesCompat: OpenAIResponsesCompat = {
  supportsDeveloperRole: true,
  supportsMidConvoSystemMessages: false,
  sessionAffinityFormat: "openai",
  supportsLongCacheRetention: false,
  supportsStrictMode: false,
  supportsOpenAIGrammarTools: false,
  supportsAdditionalTools: false,
  supportsToolSearch: false,
  supportsExplicitPromptCacheMode: false,
  supportsMidConvoEffort: false,
  supportsMaxOutputTokens: true,
};

let officialProtocolIndex: Map<string, OpenAiWireProtocol> | undefined;

// 目錄順序與 Coda 既有協定偏好一致；未收錄時只對明確 codex 模型偏好 responses。
export function preferredOpenAiProtocol(modelId: string): OpenAiWireProtocol {
  if (!officialProtocolIndex) {
    officialProtocolIndex = new Map();
    const catalogs = [
      OPENAI_MODELS, OPENAI_CODEX_MODELS, XAI_MODELS, DEEPSEEK_MODELS,
      QWEN_TOKEN_PLAN_MODELS, MOONSHOTAI_MODELS, ZAI_MODELS, MINIMAX_MODELS, XIAOMI_MODELS,
    ] as unknown as Record<string, { id: string; api: string }>[];
    for (const catalog of catalogs) {
      for (const entry of Object.values(catalog)) {
        const key = entry.id.toLowerCase();
        if (officialProtocolIndex.has(key)) continue;
        if (entry.api.endsWith("responses")) officialProtocolIndex.set(key, "openai-responses");
        else if (entry.api === "openai-completions") officialProtocolIndex.set(key, "openai-completions");
      }
    }
  }
  const normalized = modelId.split("@")[0]!.trim().toLowerCase();
  const tail = normalized.slice(normalized.lastIndexOf("/") + 1);
  const matched = officialProtocolIndex.get(normalized) ?? officialProtocolIndex.get(tail);
  if (matched) return matched;
  if (/(?:^|\/|-)codex(?:$|\/|-)/i.test(normalized) || /^gpt-[56](?:[.-]|$)/i.test(tail)) return "openai-responses";
  return "openai-completions";
}

function modelBase(request: AiDriverRequest) {
  const { model, baseUrl } = request.configured;
  return {
    id: model.id, name: model.label, provider: "coda", baseUrl, reasoning: false, input: ["text", "image"] as ("text" | "image")[],
    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }, contextWindow: model.contextWindow, maxTokens: model.maxOutputTokens,
  };
}

export function normalizeModelContext(input: AiContext): AiTranscriptContext {
  return normalizeContext(input);
}

function context(request: AiDriverRequest) {
  return normalizeContext(request.context);
}

function onPayload(request: AiDriverRequest) {
  return request.onPayload
    ? (payload: unknown, model: Model<any>) => request.onPayload!(payload, model)
    : undefined;
}

const drivers: AiProtocolDrivers = {
  preferredOpenAiProtocol,
  anthropicMessages(request): AiEventStream {
    const model: Model<"anthropic-messages"> = { ...modelBase(request), reasoning: Boolean(request.reasoning), api: "anthropic-messages" };
    return anthropicMessagesApi().streamSimple(model, context(request), {
      apiKey: request.apiKey, reasoning: request.reasoning, signal: request.signal,
      onPayload: onPayload(request), fetch: request.fetch, maxRetries: 0,
    }) as unknown as AiEventStream;
  },
  openAiCompletions(request): AiEventStream {
    const model: Model<"openai-completions"> = { ...modelBase(request), api: "openai-completions", compat: openAiCompat };
    return openAICompletionsApi().streamSimple(model, context(request), {
      apiKey: request.apiKey, signal: request.signal, fetch: request.fetch, maxRetries: 0, onPayload: onPayload(request),
    }) as unknown as AiEventStream;
  },
  openAiResponses(request): AiEventStream {
    const rawReasoning = request.configured.model.reasoning;
    const hasReasoning = Boolean(rawReasoning);
    const model: Model<"openai-responses"> = {
      ...modelBase(request), api: "openai-responses", reasoning: hasReasoning,
      ...(hasReasoning ? { thinkingLevelMap: {
        off: "none", minimal: "minimal", low: "low", medium: "medium", high: "high", xhigh: "xhigh",
        max: rawReasoning === "ultra" ? "ultra" : "max",
      } } : {}),
      compat: openAiResponsesCompat,
    };
    return openAIResponsesApi().streamSimple(model, context(request), {
      apiKey: request.apiKey, reasoning: request.reasoning, sessionId: request.sessionId,
      signal: request.signal, fetch: request.fetch, maxRetries: 0, onPayload: onPayload(request),
    }) as unknown as AiEventStream;
  },
};

export const { streamAi, streamAnthropicAi, streamCompletionsAi, streamResponsesAi } = createAiStreams(drivers);
