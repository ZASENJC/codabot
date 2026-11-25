import type { HostModelBinding, HostModelDescription } from "@coda/agent-kernel";
import { sessionThinkingLevel } from "@/agent/kernel/modelTransport";
import type { ModelRetryUpdate } from "@/utils/ai";
import { modelThinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";
import { findDesktopAiModel, readDesktopProject, streamDesktopAi } from "@/utils/desktop/ai";

// 会话自选的上下文窗口与最大输出，只能在模型声明的上限以内调小。
export type AgentModelLimits = { contextWindow?: number; maxOutputTokens?: number };

// 档位是否受支持要查到模型目录后才知道，在 createAgentModel 里校验；这里只校验模型来源。
export function getAgentModelConfiguration(providerId: string, modelId: string) {
  if (providerId !== "newApi" || !modelId) throw Object.assign(new Error("请选择当前站点开放的文本模型"), { status: 400 });
}

export async function createAgentModel(cwd: string, providerId: string, modelId: string, thinkingLevel?: ThinkingLevel, limits: AgentModelLimits = {}, onRetry?: ModelRetryUpdate, signal?: AbortSignal): Promise<HostModelBinding> {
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
  const model: HostModelDescription = {
    modelId: selected.modelId, label: selected.label, providerLabel: selected.providerLabel, protocol: selected.protocol,
    reasoningLevels: levels,
    contextWindow: Math.min(limits.contextWindow || selected.contextWindow, selected.contextWindow),
    maxOutputTokens: Math.min(limits.maxOutputTokens || selected.maxOutputTokens, selected.maxOutputTokens),
  };
  return {
    model,
    effectiveThinkingLevel: sessionThinkingLevel(thinkingLevel),
    // 上游使用本轮原始档位（包括 off 与 ultra）；压缩摘要走同一条受信路由。
    stream: (context, options, purpose) => streamDesktopAi(cwd, model, context, options, thinkingLevel, purpose,
      purpose === "compaction" ? undefined : onRetry),
  };
}
