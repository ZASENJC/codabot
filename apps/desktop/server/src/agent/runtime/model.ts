import { InMemoryCredentialStore, type Provider, type SimpleStreamOptions } from "@earendil-works/pi-ai";
import { ModelRuntime } from "@earendil-works/pi-coding-agent";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import { desktopAiModel, findDesktopAiModel, readDesktopProject, streamDesktopAi } from "@/utils/desktop/ai";

export function getAgentModelConfiguration(providerId: string, modelId: string, thinkingLevel?: ThinkingLevel) {
  if (providerId !== "newApi" || !modelId) throw Object.assign(new Error("请选择当前站点开放的文本模型"), { status: 400 });
  if (thinkingLevel && thinkingLevel !== "off") {
    throw Object.assign(new Error("所选站点模型未声明推理等级"), { status: 400, code: "UNSUPPORTED_REASONING_EFFORT" });
  }
  return { effectiveThinkingLevel: "off" as const };
}

export async function createAgentModel(cwd: string, providerId: string, modelId: string, thinkingLevel?: ThinkingLevel) {
  const { effectiveThinkingLevel } = getAgentModelConfiguration(providerId, modelId, thinkingLevel);
  const project = await readDesktopProject(cwd);
  const selected = await findDesktopAiModel(project, modelId);
  if (!selected?.streaming) throw Object.assign(new Error("所选模型不存在或未开放流式生成，请重新选择"), { status: 400 });
  const model = desktopAiModel(selected);
  const provider: Provider<"openai-completions"> = {
    id: "newApi",
    name: selected.providerLabel,
    auth: { apiKey: {
      name: "桌面受限云端会话",
      resolve: async () => ({ auth: { apiKey: "" }, source: "desktop-cloud" }),
    } },
    getModels: () => [model],
    stream: (_requestModel, context, options) => streamDesktopAi(cwd, model, context, options as SimpleStreamOptions),
    streamSimple: (_requestModel, context, options) => streamDesktopAi(cwd, model, context, options),
  };
  const runtime = await ModelRuntime.create({ credentials: new InMemoryCredentialStore(), modelsPath: null, refreshOnCreate: false });
  runtime.registerNativeProvider(provider);
  return {
    provider: { apiUrl: "", apiKey: "", protocol: "openai-completions" as const },
    runtime,
    effectiveThinkingLevel,
  };
}
