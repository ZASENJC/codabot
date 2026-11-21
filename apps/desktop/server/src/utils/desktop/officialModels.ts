import type { Model } from "@earendil-works/pi-ai";
import { ANTHROPIC_MODELS } from "@earendil-works/pi-ai/providers/anthropic.models";
import { DEEPSEEK_MODELS } from "@earendil-works/pi-ai/providers/deepseek.models";
import { GOOGLE_MODELS } from "@earendil-works/pi-ai/providers/google.models";
import { MINIMAX_MODELS } from "@earendil-works/pi-ai/providers/minimax.models";
import { MISTRAL_MODELS } from "@earendil-works/pi-ai/providers/mistral.models";
import { MOONSHOTAI_MODELS } from "@earendil-works/pi-ai/providers/moonshotai.models";
import { OPENAI_CODEX_MODELS } from "@earendil-works/pi-ai/providers/openai-codex.models";
import { OPENAI_MODELS } from "@earendil-works/pi-ai/providers/openai.models";
import { QWEN_TOKEN_PLAN_MODELS } from "@earendil-works/pi-ai/providers/qwen-token-plan.models";
import { XAI_MODELS } from "@earendil-works/pi-ai/providers/xai.models";
import { XIAOMI_MODELS } from "@earendil-works/pi-ai/providers/xiaomi.models";
import { ZAI_MODELS } from "@earendil-works/pi-ai/providers/zai.models";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import type { OpenAiWireProtocol } from "@coda/server-kit/ai";
import { preferredOpenAiProtocol } from "@/agent/kernel/pi/http";

// “上上游”：pi-ai 随包的官方供应商模型目录。同一模型在各聚合平台的档位与上下文常不一致，只取官方供应商，排在前面的优先。
// ACT: 按模型 ID（不区分大小写，或去掉 vendor/ 前缀后）精确匹配，不做模糊匹配；目录随 pi-ai 升级更新。
const officialCatalogs: Record<string, Model<never>>[] = [
  OPENAI_MODELS, OPENAI_CODEX_MODELS, ANTHROPIC_MODELS, GOOGLE_MODELS, DEEPSEEK_MODELS, XAI_MODELS, MISTRAL_MODELS,
  MOONSHOTAI_MODELS, ZAI_MODELS, MINIMAX_MODELS, XIAOMI_MODELS, QWEN_TOKEN_PLAN_MODELS,
] as unknown as Record<string, Model<never>>[];
const piLevels = ["off", "minimal", "low", "medium", "high", "xhigh", "max"] as const;

// 与 pi-ai 的 getSupportedThinkingLevels 同一规则：映射为 null 的档位不支持，xhigh、max 需显式映射；不支持推理的模型只有 off。
function supportedLevels(model: Model<never>): ThinkingLevel[] {
  if (!model.reasoning) return ["off"];
  return piLevels.filter(level => {
    const mapped = model.thinkingLevelMap?.[level];
    if (mapped === null) return false;
    return level === "xhigh" || level === "max" ? mapped !== undefined : true;
  });
}

let index: Map<string, Model<never>> | undefined;

function findOfficialModel(modelId: string) {
  if (!index) {
    index = new Map();
    for (const catalog of officialCatalogs) {
      for (const model of Object.values(catalog)) {
        const key = model.id.toLowerCase();
        if (!index.has(key)) index.set(key, model);
      }
    }
  }
  const id = modelId.trim().toLowerCase();
  return index.get(id) ?? index.get(id.slice(id.lastIndexOf("/") + 1));
}

// 官方目录里查不到时返回 undefined，由调用方回退到通用档位。
export function officialThinkingLevels(modelId: string): ThinkingLevel[] | undefined {
  const model = findOfficialModel(modelId);
  return model && supportedLevels(model);
}

// 官方声明的最大上下文与最大输出；查不到时返回 undefined，由调用方回退到通用默认值。
export function officialContextWindow(modelId: string): number | undefined {
  const value = findOfficialModel(modelId)?.contextWindow;
  return value && value > 0 ? value : undefined;
}

export function officialMaxOutputTokens(modelId: string): number | undefined {
  const value = findOfficialModel(modelId)?.maxTokens;
  return value && value > 0 ? value : undefined;
}

export function officialWireProtocol(modelId: string): OpenAiWireProtocol {
  return preferredOpenAiProtocol(modelId);
}
