import { modelThinkingLevels, thinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";
import type { ScienceModelOption } from "./host";

export type LiteratureSource = "arxiv" | "biorxiv" | "medrxiv" | "pubmed" | "openalex";

export const literatureSourceOptions: readonly {
  id: LiteratureSource;
  label: string;
  categoryPlaceholder: string;
  supportsKeywords: boolean;
}[] = [
  { id: "arxiv", label: "arXiv", categoryPlaceholder: "如 cs.CL、econ.EM、q-bio.GN", supportsKeywords: true },
  { id: "biorxiv", label: "bioRxiv", categoryPlaceholder: "如 bioinformatics、genomics", supportsKeywords: true },
  { id: "medrxiv", label: "medRxiv", categoryPlaceholder: "如 epidemiology、public_health", supportsKeywords: true },
  { id: "pubmed", label: "PubMed", categoryPlaceholder: "期刊名或 MeSH 主题词", supportsKeywords: true },
  { id: "openalex", label: "OpenAlex", categoryPlaceholder: "ISSN 或学科概念", supportsKeywords: true },
];

export const thinkingLevelLabels: Record<ThinkingLevel, string> = {
  off: "关闭",
  minimal: "极简",
  low: "低",
  medium: "中",
  high: "高",
  xhigh: "超高",
  max: "最大",
  ultra: "极致",
};

export const standardThinkingButtons: readonly { value: ThinkingLevel; label: string }[] = [
  { value: "off", label: "关闭" },
  { value: "low", label: "低" },
  { value: "medium", label: "中" },
  { value: "high", label: "高" },
  { value: "xhigh", label: "超高" },
];

export function resolveModelThinkingLevels(model: ScienceModelOption | undefined): readonly ThinkingLevel[] {
  if (!model) return standardThinkingButtons.map(item => item.value);
  const declared = modelThinkingLevels(model.thinkingLevels);
  return declared.length ? declared : thinkingLevels;
}

export function resolveActiveThinkingLevel(
  model: ScienceModelOption | undefined,
  preferred: string | undefined,
  hostDefault: string | undefined,
): ThinkingLevel {
  const allowed = resolveModelThinkingLevels(model);
  if (preferred && allowed.includes(preferred as ThinkingLevel)) {
    return preferred as ThinkingLevel;
  }
  if (hostDefault && allowed.includes(hostDefault as ThinkingLevel)) {
    return hostDefault as ThinkingLevel;
  }
  if (allowed.includes("medium")) return "medium";
  return allowed[0] ?? "off";
}

export const roundtableSeatColorIndices = [8, 4, 0, 10] as const;

export function roundtableSeatColorIndex(index: number): number {
  return roundtableSeatColorIndices[index] ?? ((index * 5) % 12);
}

export type RoundtableSeatTemplate = {
  roleName: string;
  tier: "flagship" | "critique" | "fast";
  thinkingLevel: ThinkingLevel;
};

export type RoundtablePreset = {
  id: string;
  label: string;
  description: string;
  enablePeerReview: boolean;
  seats: readonly RoundtableSeatTemplate[];
  moderator: { tier: "flagship" | "fast"; thinkingLevel: ThinkingLevel };
};

export const roundtablePresets: readonly RoundtablePreset[] = [
  {
    id: "socialSpeculation",
    label: "社科思辨组",
    description: "深度思辨主推演 · 理论反方审视 · 文献与概念边界校对",
    enablePeerReview: true,
    seats: [
      { roleName: "深度思辨", tier: "flagship", thinkingLevel: "high" },
      { roleName: "反方审视", tier: "critique", thinkingLevel: "high" },
      { roleName: "概念与史料", tier: "fast", thinkingLevel: "medium" },
    ],
    moderator: { tier: "flagship", thinkingLevel: "medium" },
  },
  {
    id: "methodCritique",
    label: "方法论挑刺组",
    description: "聚焦识别策略、因果推断、内生性漏洞与稳健性检验",
    enablePeerReview: true,
    seats: [
      { roleName: "方法设计", tier: "flagship", thinkingLevel: "high" },
      { roleName: "内生性挑刺", tier: "critique", thinkingLevel: "xhigh" },
      { roleName: "反例与边界", tier: "fast", thinkingLevel: "medium" },
    ],
    moderator: { tier: "flagship", thinkingLevel: "high" },
  },
  {
    id: "quantEmpirical",
    label: "定量实证组",
    description: "计量模型设定、统计假设审查与结果表格整理",
    enablePeerReview: true,
    seats: [
      { roleName: "计量建模", tier: "flagship", thinkingLevel: "high" },
      { roleName: "假设与误差审校", tier: "critique", thinkingLevel: "high" },
      { roleName: "整理与归一", tier: "fast", thinkingLevel: "low" },
    ],
    moderator: { tier: "fast", thinkingLevel: "medium" },
  },
];

function scoreModelForTier(model: ScienceModelOption, tier: "flagship" | "critique" | "fast"): number {
  const id = `${model.id} ${model.label}`.toLowerCase();
  const isFast = /flash|mini|haiku|fast|lite|turbo|nano/.test(id);
  const isReasoning = /opus|pro|reasoner|r1|o3|o4|sonnet|gpt-5|claude/.test(id);
  if (tier === "fast") return (isFast ? 10 : 0) + (model.thinkingLevels?.length ? 1 : 0);
  if (tier === "critique") return (isReasoning ? 8 : 0) + (model.vendor ? 2 : 0) + (!isFast ? 2 : 0);
  return (isReasoning ? 10 : 0) + (!isFast ? 4 : 0);
}

export function pickDistinctModelsForPreset(
  preset: RoundtablePreset,
  models: readonly ScienceModelOption[],
  defaultModelId?: string,
  defaultThinking?: string,
) {
  const used = new Set<string>();
  const usedVendors = new Set<string>();

  const pickModel = (tier: "flagship" | "critique" | "fast", preferDefault = false): ScienceModelOption | undefined => {
    if (!models.length) return undefined;
    if (preferDefault && defaultModelId) {
      const found = models.find(item => item.id === defaultModelId && !used.has(item.id));
      if (found) {
        used.add(found.id);
        if (found.vendor) usedVendors.add(found.vendor);
        return found;
      }
    }
    const candidates = models.filter(item => !used.has(item.id));
    const pool = candidates.length ? candidates : models;
    const ranked = [...pool].sort((a, b) => {
      const vendorBonusA = a.vendor && !usedVendors.has(a.vendor) ? 6 : 0;
      const vendorBonusB = b.vendor && !usedVendors.has(b.vendor) ? 6 : 0;
      return (scoreModelForTier(b, tier) + vendorBonusB) - (scoreModelForTier(a, tier) + vendorBonusA);
    });
    const picked = ranked[0];
    if (picked) {
      used.add(picked.id);
      if (picked.vendor) usedVendors.add(picked.vendor);
    }
    return picked;
  };

  const seats = preset.seats.map((template, index) => {
    const model = pickModel(template.tier, index === 0);
    return {
      seatId: `seat-${index + 1}`,
      roleName: template.roleName,
      modelId: model?.id ?? defaultModelId ?? "",
      thinkingLevel: resolveActiveThinkingLevel(model, template.thinkingLevel, defaultThinking),
    };
  });

  // 主持席位优先复用可用列表的首选旗舰/快速模型（主持允许与席位同模型或异构，这里尽量独立或回退）。
  const moderatorPool = models.filter(item => !seats.some(seat => seat.modelId === item.id));
  const moderatorModel = (moderatorPool.length ? moderatorPool : models)
    .slice()
    .sort((a, b) => scoreModelForTier(b, preset.moderator.tier) - scoreModelForTier(a, preset.moderator.tier))[0];

  return {
    seats,
    moderator: {
      modelId: moderatorModel?.id ?? seats[0]?.modelId ?? defaultModelId ?? "",
      thinkingLevel: resolveActiveThinkingLevel(moderatorModel, preset.moderator.thinkingLevel, defaultThinking),
    },
    enablePeerReview: preset.enablePeerReview,
    hasDuplicateModels: new Set(seats.map(s => s.modelId).filter(Boolean)).size < seats.filter(s => s.modelId).length,
  };
}

export type DiffLine = {
  type: "context" | "add" | "remove";
  oldLine?: number;
  newLine?: number;
  content: string;
};

// 只读源码行级 Diff（LCS）：用于后端未预计算 diff 或双版本前端兜底对照。
export function computeLineDiff(baseText: string, targetText: string): DiffLine[] {
  const a = baseText.split(/\r?\n/);
  const b = targetText.split(/\r?\n/);
  const n = a.length;
  const m = b.length;

  // 超大脚本退化为前后分块对比，防止 O(N*M) 内存占用过高。
  if (n * m > 250_000) {
    const out: DiffLine[] = [];
    a.forEach((line, idx) => out.push({ type: "remove", oldLine: idx + 1, content: line }));
    b.forEach((line, idx) => out.push({ type: "add", newLine: idx + 1, content: line }));
    return out;
  }

  const dp: Int32Array[] = Array.from({ length: n + 1 }, () => new Int32Array(m + 1));
  for (let i = n - 1; i >= 0; i--) {
    const row = dp[i]!;
    const nextRow = dp[i + 1]!;
    for (let j = m - 1; j >= 0; j--) {
      row[j] = a[i] === b[j] ? nextRow[j + 1]! + 1 : Math.max(nextRow[j]!, row[j + 1]!);
    }
  }

  const result: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (a[i] === b[j]) {
      result.push({ type: "context", oldLine: i + 1, newLine: j + 1, content: a[i]! });
      i++;
      j++;
    } else if (dp[i + 1]![j]! >= dp[i]![j + 1]!) {
      result.push({ type: "remove", oldLine: i + 1, content: a[i]! });
      i++;
    } else {
      result.push({ type: "add", newLine: j + 1, content: b[j]! });
      j++;
    }
  }
  while (i < n) {
    result.push({ type: "remove", oldLine: i + 1, content: a[i]! });
    i++;
  }
  while (j < m) {
    result.push({ type: "add", newLine: j + 1, content: b[j]! });
    j++;
  }
  return result;
}
