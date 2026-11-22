import { InMemoryCredentialStore, type Context, type Provider, type SimpleStreamOptions } from "@earendil-works/pi-ai";
import type { AiRequestPurpose, ModelRetryUpdate } from "@/utils/ai";
import { ModelRuntime } from "@earendil-works/pi-coding-agent";
import { modelThinkingLevels, sdkThinkingLevel, type ThinkingLevel } from "@coda/contracts/modelReasoning";
import { desktopAiModel, findDesktopAiModel, readDesktopProject, streamDesktopAi } from "@/utils/desktop/ai";

// 会话自选的上下文窗口与最大输出，只能在模型声明的上限以内调小。
export type AgentModelLimits = { contextWindow?: number; maxOutputTokens?: number };

// 档位是否受支持要查到模型目录后才知道，在 createAgentModel 里校验；这里只校验模型来源。
export function getAgentModelConfiguration(providerId: string, modelId: string) {
  if (providerId !== "newApi" || !modelId) throw Object.assign(new Error("请选择当前站点开放的文本模型"), { status: 400 });
}

export async function createAgentModel(cwd: string, providerId: string, modelId: string, thinkingLevel?: ThinkingLevel, limits: AgentModelLimits = {}, onRetry?: ModelRetryUpdate, signal?: AbortSignal) {
  getAgentModelConfiguration(providerId, modelId);
  const project = await readDesktopProject(cwd);
  signal?.throwIfAborted();
  const selected = await findDesktopAiModel(project, modelId, signal);
  signal?.throwIfAborted();
  if (!selected?.streaming) throw Object.assign(new Error("所选模型不存在或未开放流式生成，请重新选择"), { status: 400 });
  // 模型声明了档位只认声明的，没声明时认通用档位；不选为模型默认，不带推理参数。
  const levels = modelThinkingLevels(selected.reasoningLevels);
  if (thinkingLevel && !levels.includes(thinkingLevel)) {
    throw Object.assign(new Error("所选模型不支持这一档思考强度，请重新选择"), { status: 400, code: "UNSUPPORTED_REASONING_EFFORT" });
  }
  const model = desktopAiModel({
    ...selected,
    reasoningLevels: levels,
    contextWindow: Math.min(limits.contextWindow || selected.contextWindow, selected.contextWindow),
    maxOutputTokens: Math.min(limits.maxOutputTokens || selected.maxOutputTokens, selected.maxOutputTokens),
  });
  const provider: Provider<"openai-completions" | "openai-responses" | "anthropic-messages"> = {
    id: "newApi",
    name: selected.providerLabel,
    auth: { apiKey: {
      name: "桌面受限云端会话",
      resolve: async () => ({ auth: { apiKey: "" }, source: "desktop-cloud" }),
    } },
    getModels: () => [model],
    // ACT: 档位按主人本轮所选显式传入（SDK 不会把“关闭”传过来）；子 Agent 等沿用同一模型对象时也带同一档位。
    stream: (_requestModel, context, options) => streamDesktopAi(cwd, model, context, options as SimpleStreamOptions, thinkingLevel, undefined, onRetry),
    streamSimple: (_requestModel, context, options) => streamDesktopAi(cwd, model, context, options, thinkingLevel, undefined, onRetry),
  };
  const runtime = await ModelRuntime.create({ credentials: new InMemoryCredentialStore(), modelsPath: null, refreshOnCreate: false });
  runtime.registerNativeProvider(provider);
  return {
    provider: { apiUrl: "", apiKey: "", protocol: selected.protocol },
    runtime,
    // 会话之外的辅助请求（如压缩摘要）走同一模型与档位，并标明请求用途。
    stream: (context: Context, options: SimpleStreamOptions, purpose: AiRequestPurpose) => streamDesktopAi(cwd, model, context, options, thinkingLevel, purpose),
    // SDK 只认到 max；请求里实际发送的档位由上面的 stream 显式传入，不受这里影响。
    effectiveThinkingLevel: sdkThinkingLevel(thinkingLevel ?? "off"),
  };
}
