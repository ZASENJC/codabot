import { getSupportedThinkingLevels, type Api, type Model } from "@earendil-works/pi-ai";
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
import { sdkThinkingLevel, type ThinkingLevel } from "@coda/contracts/modelReasoning";

// “上上游”：pi-ai 随包的官方供应商模型目录。同一模型在各聚合平台的档位与上下文常不一致，只取官方供应商，排在前面的优先。
// ACT: 按模型 ID（不区分大小写，或去掉 vendor/ 前缀后）精确匹配，不做模糊匹配；目录随 pi-ai 升级更新。
const officialCatalogs: Record<string, Model<Api>>[] = [
  OPENAI_MODELS, OPENAI_CODEX_MODELS, ANTHROPIC_MODELS, GOOGLE_MODELS, DEEPSEEK_MODELS, XAI_MODELS, MISTRAL_MODELS,
  MOONSHOTAI_MODELS, ZAI_MODELS, MINIMAX_MODELS, XIAOMI_MODELS, QWEN_TOKEN_PLAN_MODELS,
];
type OfficialModelInfo = { contextWindow: number; maxOutputTokens: number; reasoningLevels: ThinkingLevel[] };
let index: Map<string, OfficialModelInfo> | undefined;

export function lookupOfficialModel(modelId: string): OfficialModelInfo | undefined {
  if (!index) {
    index = new Map();
    for (const catalog of officialCatalogs) {
      for (const model of Object.values(catalog)) {
        const key = model.id.toLowerCase();
        if (!index.has(key)) index.set(key, {
          contextWindow: model.contextWindow, maxOutputTokens: model.maxTokens, reasoningLevels: getSupportedThinkingLevels(model),
        });
      }
    }
  }
  const id = modelId.trim().toLowerCase();
  return index.get(id) ?? index.get(id.slice(id.lastIndexOf("/") + 1));
}

// 历史档位受当前内核可表示范围约束。宿主发送给上游的档位仍取用户原始选择。
export function sessionThinkingLevel(level?: ThinkingLevel): Exclude<ThinkingLevel, "ultra"> {
  return sdkThinkingLevel(level ?? "off");
}
