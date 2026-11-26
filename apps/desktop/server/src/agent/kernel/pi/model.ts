import { createAssistantMessageEventStream, InMemoryCredentialStore, type AssistantMessage, type Context, type Model, type Provider, type SimpleStreamOptions } from "@earendil-works/pi-ai";
import { ModelRuntime } from "@earendil-works/pi-coding-agent";
import type { HostModelBinding, HostModelDescription } from "@coda/agent-kernel";
import { sdkThinkingLevel } from "@coda/contracts/modelReasoning";
import { openAiCompat, openAiResponsesCompat } from "@/utils/ai/modelCompat";

type Protocol = HostModelDescription["protocol"];

function toPiModel(model: HostModelDescription): Model<Protocol> {
  const levels = model.reasoningLevels;
  return {
    id: model.modelId, name: model.label, api: model.protocol, provider: "newApi", baseUrl: "",
    ...(model.protocol === "openai-responses" ? { compat: openAiResponsesCompat }
      : model.protocol === "openai-completions" ? { compat: openAiCompat } : {}),
    input: ["text", "image"], reasoning: levels.length > 0, contextWindow: model.contextWindow, maxTokens: model.maxOutputTokens,
    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
    ...(levels.length ? { thinkingLevelMap: Object.fromEntries(levels.map(level => [sdkThinkingLevel(level), level])) } : {}),
  };
}

// SDK 要求具体事件流类，宿主只提供自有只读流。只转交本次允许的请求选项，凭据与路由始终留在宿主。
export function streamPiBinding(binding: HostModelBinding, context: Context, options?: SimpleStreamOptions, purpose?: "compaction") {
  const output = createAssistantMessageEventStream();
  const source = binding.stream(context, {
    signal: options?.signal, reasoning: options?.reasoning, maxTokens: options?.maxTokens, sessionId: options?.sessionId,
    onPayload: options?.onPayload,
  }, purpose);
  void (async () => {
    let partial: AssistantMessage | undefined;
    try {
      for await (const event of source) {
        if ("partial" in event) partial = event.partial;
        output.push(event);
        if (event.type === "error" || event.type === "done") return;
      }
      throw new Error("文本数据流提前结束，结果待确认");
    } catch (error) {
      const reason = options?.signal?.aborted ? "aborted" : "error";
      output.push({ type: "error", reason, error: {
        role: "assistant", api: binding.model.protocol, provider: "newApi", model: binding.model.modelId,
        content: [], timestamp: Date.now(), usage: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0,
          cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } },
        ...partial, stopReason: reason, errorMessage: error instanceof Error ? error.message : String(error),
      } });
    } finally { output.end(); }
  })();
  return output;
}

export async function unwrapPiModel(binding: HostModelBinding) {
  const model = toPiModel(binding.model);
  const provider: Provider<Protocol> = {
    id: "newApi", name: binding.model.providerLabel,
    auth: { apiKey: { name: "桌面受限云端会话", resolve: async () => ({ auth: { apiKey: "" }, source: "desktop-cloud" }) } },
    getModels: () => [model],
    stream: (_model, context, options) => streamPiBinding(binding, context, options as SimpleStreamOptions),
    streamSimple: (_model, context, options) => streamPiBinding(binding, context, options),
  };
  const modelRuntime = await ModelRuntime.create({ credentials: new InMemoryCredentialStore(), modelsPath: null, refreshOnCreate: false });
  modelRuntime.registerNativeProvider(provider);
  const registered = modelRuntime.getModel(provider.id, model.id);
  if (!registered) throw new Error("model_unavailable");
  return { modelRuntime, model: registered, thinkingLevel: binding.effectiveThinkingLevel };
}
