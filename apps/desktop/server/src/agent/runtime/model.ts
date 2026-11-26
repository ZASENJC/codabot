import type { HostModelBinding, HostModelDescription, HostKernelRoute } from "@coda/agent-kernel";
import { sessionThinkingLevel } from "@/utils/ai/modelCatalog";
import type { ModelRetryUpdate } from "@/utils/ai";
import { parseCustomModelKey } from "@coda/contracts/customModel";
import { magpieProviderId, resolveMagpieTextModel } from "@/utils/desktop/magpieBridge";
import { desktopProjectSession } from "@/utils/desktop/manifest";
import { isCloudRelayActive } from "@/utils/mobileLink/cloudRelay";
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
    requestedThinkingLevel: thinkingLevel,
    async resolveKernelRoute(signal): Promise<HostKernelRoute> {
      const projectNow = await readDesktopProject(cwd, project.projectId);
      const custom = parseCustomModelKey(modelId);
      if (custom?.providerId === magpieProviderId) {
        if (isCloudRelayActive()) throw Object.assign(new Error("接力连接仅可使用当前登录账号有权限的模型"), { status: 403 });
        const bridge = await resolveMagpieTextModel(modelId, magpieProviderId);
        signal.throwIfAborted();
        if (!bridge) throw Object.assign(new Error("Magpie 已断开或模型已移除，请重新选择"), { status: 409 });
        const current = bridge.model;
        const protocol = bridge.kernelProtocol;
        if (!protocol) {
          throw Object.assign(new Error("此 Magpie 模型未声明可用的对话协议，请重新选择模型。"), { status: 400 });
        }
        return { modelId, protocol, streaming: current.streaming, toolCalls: current.toolCalls, vision: current.vision === true,
          reasoningLevels: modelThinkingLevels(current.reasoningLevels), contextWindow: current.contextWindow, maxOutputTokens: current.maxOutputTokens,
          target: { kind: "magpie", providerId: magpieProviderId, deviceAccess: "localOwner",
            bridge: { v1BaseUrl: bridge.v1BaseUrl, apiKey: bridge.apiKey, userAgent: bridge.headers["User-Agent"]! } } };
      }
      const account = custom ? undefined : await desktopProjectSession(projectNow);
      const current = await findDesktopAiModel(projectNow, modelId, signal);
      if (!current?.streaming || current.modelId !== modelId || current.customProviderId !== custom?.providerId) {
        throw Object.assign(new Error("模型已停用或供应商发生变化，请重新选择"), { status: 409 });
      }
      if (!custom && (!account?.viaAccountVaultProxy || account.accountEpoch === undefined)) {
        throw Object.assign(new Error("模型缺少受信账号授权，请重新登录"), { status: 401 });
      }
      signal.throwIfAborted();
      return { modelId, protocol: current.protocol, streaming: current.streaming, toolCalls: current.toolCalls,
        // ACT: 账号目录没有图像输入声明，沿用 pi 的做法照常发送图片，由上游判断；目录补上声明后改为按声明。
        vision: custom ? "vision" in current && current.vision === true : true,
        reasoningLevels: modelThinkingLevels(current.reasoningLevels), contextWindow: current.contextWindow, maxOutputTokens: current.maxOutputTokens,
        target: custom ? { kind: "custom", providerId: custom.providerId, deviceAccess: isCloudRelayActive() ? "remote" : "localOwner" }
          : { kind: "online", tenant: account!.tenant, epoch: String(account!.accountEpoch) } };
    },
    effectiveThinkingLevel: sessionThinkingLevel(thinkingLevel),
    // 上游使用本轮原始档位（包括 off 与 ultra）；压缩摘要走同一条受信路由。
    stream: (context, options, purpose) => streamDesktopAi(cwd, model, context, options, thinkingLevel, purpose,
      purpose === "compaction" ? undefined : onRetry),
  };
}
