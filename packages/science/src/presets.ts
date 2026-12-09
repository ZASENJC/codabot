import { modelThinkingLevels, thinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";
import type { RoundtableOpeningMode, RoundtableWorkflowConfig } from "./api";
import { tryUseScienceHost, useScienceHost, type ScienceModelOption } from "./host";

export const maxRoundtableIterations = 5;
export const maxWorkflowInstructionsChars = 2000;

export const defaultRoundtableWorkflow: RoundtableWorkflowConfig = {
  openingMode: "parallel",
  enablePeerReview: true,
  enableSynthesis: true,
  maxIterations: 1,
  stopOnConsensus: true,
  workflowInstructions: "",
};

export function normalizeRoundtableWorkflow(
  raw?: Partial<RoundtableWorkflowConfig> | null,
): RoundtableWorkflowConfig {
  const openingMode: RoundtableOpeningMode = raw?.openingMode === "sequential" ? "sequential" : "parallel";
  const enablePeerReview = typeof raw?.enablePeerReview === "boolean" ? raw.enablePeerReview : true;
  const enableSynthesis = typeof raw?.enableSynthesis === "boolean" ? raw.enableSynthesis : true;
  const rawIter = typeof raw?.maxIterations === "number" && Number.isFinite(raw.maxIterations)
    ? Math.trunc(raw.maxIterations)
    : 1;
  const maxIterations = Math.max(1, Math.min(maxRoundtableIterations, rawIter));
  const stopOnConsensus = typeof raw?.stopOnConsensus === "boolean" ? raw.stopOnConsensus : true;
  const trimmedInstructions = typeof raw?.workflowInstructions === "string"
    ? Array.from(raw.workflowInstructions.trim()).slice(0, maxWorkflowInstructionsChars).join("")
    : "";
  return {
    openingMode,
    enablePeerReview,
    enableSynthesis,
    maxIterations,
    stopOnConsensus,
    workflowInstructions: trimmedInstructions,
  };
}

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
    openingMode: defaultRoundtableWorkflow.openingMode,
    enablePeerReview: preset.enablePeerReview,
    enableSynthesis: defaultRoundtableWorkflow.enableSynthesis,
    maxIterations: defaultRoundtableWorkflow.maxIterations,
    stopOnConsensus: defaultRoundtableWorkflow.stopOnConsensus,
    workflowInstructions: "",
    hasDuplicateModels: new Set(seats.map(s => s.modelId).filter(Boolean)).size < seats.filter(s => s.modelId).length,
  };
}

export type CustomRoundtableSeat = {
  roleName: string;
  modelId: string;
  thinkingLevel: ThinkingLevel;
};

export type CustomRoundtablePreset = {
  id: string;
  label: string;
  enablePeerReview: boolean;
  openingMode?: RoundtableOpeningMode;
  enableSynthesis?: boolean;
  maxIterations?: number;
  stopOnConsensus?: boolean;
  workflowInstructions?: string;
  seats: CustomRoundtableSeat[];
  moderator: { modelId: string; thinkingLevel: ThinkingLevel };
  updatedAt: number;
};

export const maxCustomRoundtablePresets = 20;
const legacyCustomRoundtablePresetsStorageKey = "codaScience.customRoundtablePresets.v1";

function isValidCustomSeat(raw: unknown): raw is CustomRoundtableSeat {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return false;
  const obj = raw as Record<string, unknown>;
  return (
    typeof obj.roleName === "string" &&
    typeof obj.modelId === "string" &&
    typeof obj.thinkingLevel === "string" &&
    thinkingLevels.includes(obj.thinkingLevel as ThinkingLevel)
  );
}

export function parseStoredCustomRoundtablePresets(raw: unknown): CustomRoundtablePreset[] {
  if (!Array.isArray(raw)) return [];
  const out: CustomRoundtablePreset[] = [];
  const seenIds = new Set<string>();
  const seenLabels = new Set<string>();
  for (const item of raw) {
    if (!item || typeof item !== "object" || Array.isArray(item)) continue;
    const obj = item as Record<string, unknown>;
    const id = typeof obj.id === "string" ? obj.id.trim() : "";
    const label = typeof obj.label === "string" ? obj.label.trim() : "";
    const labelKey = label.toLowerCase();
    const modRaw = obj.moderator;
    if (
      !id ||
      !label ||
      seenIds.has(id) ||
      seenLabels.has(labelKey) ||
      !Array.isArray(obj.seats) ||
      obj.seats.length < 2 ||
      obj.seats.length > 4 ||
      !obj.seats.every(isValidCustomSeat) ||
      !modRaw ||
      typeof modRaw !== "object" ||
      Array.isArray(modRaw)
    ) {
      continue;
    }
    const modObj = modRaw as Record<string, unknown>;
    if (
      typeof modObj.modelId !== "string" ||
      typeof modObj.thinkingLevel !== "string" ||
      !thinkingLevels.includes(modObj.thinkingLevel as ThinkingLevel)
    ) {
      continue;
    }
    seenIds.add(id);
    seenLabels.add(labelKey);
    const workflow = normalizeRoundtableWorkflow({
      openingMode: obj.openingMode === "sequential" ? "sequential" : "parallel",
      enablePeerReview: typeof obj.enablePeerReview === "boolean" ? obj.enablePeerReview : true,
      enableSynthesis: typeof obj.enableSynthesis === "boolean" ? obj.enableSynthesis : true,
      maxIterations: typeof obj.maxIterations === "number" ? obj.maxIterations : undefined,
      stopOnConsensus: typeof obj.stopOnConsensus === "boolean" ? obj.stopOnConsensus : true,
      workflowInstructions: typeof obj.workflowInstructions === "string" ? obj.workflowInstructions : "",
    });
    out.push({
      id,
      label,
      enablePeerReview: workflow.enablePeerReview,
      openingMode: workflow.openingMode,
      enableSynthesis: workflow.enableSynthesis,
      maxIterations: workflow.maxIterations,
      stopOnConsensus: workflow.stopOnConsensus,
      ...(workflow.workflowInstructions ? { workflowInstructions: workflow.workflowInstructions } : {}),
      seats: obj.seats.map(s => ({
        roleName: s.roleName.trim() || "席位",
        modelId: s.modelId,
        thinkingLevel: s.thinkingLevel,
      })),
      moderator: {
        modelId: modObj.modelId,
        thinkingLevel: modObj.thinkingLevel as ThinkingLevel,
      },
      updatedAt: typeof obj.updatedAt === "number" && Number.isFinite(obj.updatedAt) ? obj.updatedAt : 0,
    });
    if (out.length >= maxCustomRoundtablePresets) break;
  }
  return out;
}

function readScienceSettings(raw: Record<string, unknown> | undefined): Record<string, unknown> {
  const section = raw?.science;
  return section && typeof section === "object" && !Array.isArray(section)
    ? section as Record<string, unknown>
    : {};
}

const builtInRoundtablePresetIds = new Set(roundtablePresets.map(preset => preset.id));

export function parseHiddenBuiltInRoundtablePresets(raw: unknown): string[] {
  if (!Array.isArray(raw)) return [];
  const out: string[] = [];
  const seen = new Set<string>();
  for (const item of raw) {
    if (typeof item !== "string") continue;
    const id = item.trim();
    if (!id || !builtInRoundtablePresetIds.has(id) || seen.has(id)) continue;
    seen.add(id);
    out.push(id);
  }
  return out;
}

export function loadHiddenBuiltInRoundtablePresets(): string[] {
  const host = tryUseScienceHost();
  return parseHiddenBuiltInRoundtablePresets(
    readScienceSettings(host?.settings.value).hiddenBuiltInRoundtablePresets,
  );
}

export function visibleBuiltInRoundtablePresets(hiddenIds?: readonly string[]): RoundtablePreset[] {
  const hidden = new Set(
    hiddenIds === undefined
      ? loadHiddenBuiltInRoundtablePresets()
      : parseHiddenBuiltInRoundtablePresets(hiddenIds),
  );
  return roundtablePresets.filter(preset => !hidden.has(preset.id));
}

export async function hideBuiltInRoundtablePreset(presetId: string): Promise<string[]> {
  const host = useScienceHost();
  const targetId = presetId.trim();
  if (!targetId || !builtInRoundtablePresetIds.has(targetId)) {
    return loadHiddenBuiltInRoundtablePresets();
  }
  let savedList: string[] = [];
  await host.saveSettings(current => {
    const science = readScienceSettings(current);
    const stored = parseHiddenBuiltInRoundtablePresets(science.hiddenBuiltInRoundtablePresets);
    const alreadyHidden = stored.includes(targetId);
    savedList = alreadyHidden ? stored : parseHiddenBuiltInRoundtablePresets([...stored, targetId]);
    if (
      alreadyHidden &&
      Array.isArray(science.hiddenBuiltInRoundtablePresets) &&
      science.hiddenBuiltInRoundtablePresets.length === savedList.length
    ) {
      return undefined;
    }
    return {
      science: {
        ...science,
        hiddenBuiltInRoundtablePresets: savedList,
      },
    };
  });
  return savedList;
}

export async function restoreBuiltInRoundtablePresets(): Promise<string[]> {
  const host = useScienceHost();
  await host.saveSettings(current => {
    const science = readScienceSettings(current);
    const raw = science.hiddenBuiltInRoundtablePresets;
    if (raw === undefined || (Array.isArray(raw) && raw.length === 0)) {
      return undefined;
    }
    return {
      science: {
        ...science,
        hiddenBuiltInRoundtablePresets: [],
      },
    };
  });
  return [];
}

export function loadLastRoundtablePresetId(): string {
  const host = tryUseScienceHost();
  const raw = readScienceSettings(host?.settings.value).lastRoundtablePresetId;
  return typeof raw === "string" ? raw.trim() : "";
}

export async function saveLastRoundtablePresetId(presetId: string): Promise<void> {
  const host = tryUseScienceHost();
  if (!host) return;
  const targetId = presetId.trim();
  try {
    await host.saveSettings(current => {
      const science = readScienceSettings(current);
      const currentId = typeof science.lastRoundtablePresetId === "string" ? science.lastRoundtablePresetId.trim() : "";
      if (currentId === targetId) return undefined;
      return {
        science: {
          ...science,
          lastRoundtablePresetId: targetId,
        },
      };
    });
  } catch {
    // 记住上次所选预设属于轻量偏好，保存失败不阻塞主流程。
  }
}

export function roundtableConfigSignature(
  seatList: readonly { roleName: string; modelId: string; thinkingLevel: ThinkingLevel }[],
  mod: { modelId: string; thinkingLevel: ThinkingLevel },
  workflow: boolean | Partial<RoundtableWorkflowConfig>,
): string {
  const normalized = normalizeRoundtableWorkflow(
    typeof workflow === "boolean" ? { enablePeerReview: workflow } : workflow,
  );
  return JSON.stringify({
    seats: seatList.map(s => [s.roleName.trim(), s.modelId, s.thinkingLevel]),
    moderator: normalized.enableSynthesis ? [mod.modelId, mod.thinkingLevel] : null,
    openingMode: normalized.openingMode,
    enablePeerReview: normalized.enablePeerReview,
    enableSynthesis: normalized.enableSynthesis,
    maxIterations: normalized.maxIterations,
    stopOnConsensus: normalized.maxIterations > 1 && normalized.enablePeerReview ? normalized.stopOnConsensus : true,
    workflowInstructions: normalized.workflowInstructions ?? "",
  });
}

function readLegacyCustomRoundtablePresets(): { hasKey: boolean; presets: CustomRoundtablePreset[] } {
  if (typeof localStorage === "undefined") return { hasKey: false, presets: [] };
  let raw: string | null;
  try {
    raw = localStorage.getItem(legacyCustomRoundtablePresetsStorageKey);
  } catch {
    return { hasKey: false, presets: [] };
  }
  if (raw === null) return { hasKey: false, presets: [] };
  try {
    return { hasKey: true, presets: parseStoredCustomRoundtablePresets(JSON.parse(raw)) };
  } catch {
    return { hasKey: false, presets: [] };
  }
}

function clearLegacyCustomRoundtablePresets() {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.removeItem(legacyCustomRoundtablePresetsStorageKey);
  } catch {
    // 忽略受限存储环境的清理异常
  }
}

function mergeCustomRoundtablePresets(
  primary: readonly CustomRoundtablePreset[],
  legacy: readonly CustomRoundtablePreset[],
): { merged: CustomRoundtablePreset[]; addedCount: number; unmergedLegacyCount: number } {
  const merged = parseStoredCustomRoundtablePresets(primary);
  const seenIds = new Set(merged.map(item => item.id));
  const seenLabels = new Set(merged.map(item => item.label.toLowerCase()));
  let addedCount = 0;
  let unmergedLegacyCount = 0;
  for (const item of parseStoredCustomRoundtablePresets(legacy)) {
    const labelKey = item.label.toLowerCase();
    if (seenIds.has(item.id) || seenLabels.has(labelKey)) continue;
    if (merged.length >= maxCustomRoundtablePresets) {
      unmergedLegacyCount += 1;
      continue;
    }
    seenIds.add(item.id);
    seenLabels.add(labelKey);
    merged.push(item);
    addedCount += 1;
  }
  return { merged, addedCount, unmergedLegacyCount };
}

let legacyMigrationTask: Promise<void> | undefined;

function scheduleLegacyCustomRoundtablePresetsMigration() {
  if (legacyMigrationTask) return;
  const host = tryUseScienceHost();
  if (!host) return;
  const task = (async () => {
    let shouldClearLegacy = false;
    await host.saveSettings(current => {
      const legacy = readLegacyCustomRoundtablePresets();
      if (!legacy.hasKey) return undefined;
      const science = readScienceSettings(current);
      const stored = parseStoredCustomRoundtablePresets(science.roundtablePresets);
      const { merged, addedCount, unmergedLegacyCount } = mergeCustomRoundtablePresets(stored, legacy.presets);
      shouldClearLegacy = unmergedLegacyCount === 0;
      if (addedCount === 0) return undefined;
      return {
        science: {
          ...science,
          roundtablePresets: merged,
        },
      };
    });
    if (shouldClearLegacy) {
      clearLegacyCustomRoundtablePresets();
    }
  })()
    .catch(() => {
      // 迁移写入失败时保留旧 localStorage 键，避免丢数据。
    })
    .finally(() => {
      if (legacyMigrationTask === task) {
        legacyMigrationTask = undefined;
      }
    });
  legacyMigrationTask = task;
}

export function loadCustomRoundtablePresets(): CustomRoundtablePreset[] {
  const host = tryUseScienceHost();
  const stored = parseStoredCustomRoundtablePresets(readScienceSettings(host?.settings.value).roundtablePresets);
  const legacy = readLegacyCustomRoundtablePresets();
  const { merged, addedCount, unmergedLegacyCount } = mergeCustomRoundtablePresets(stored, legacy.presets);
  if (host && legacy.hasKey) {
    if (addedCount > 0) {
      scheduleLegacyCustomRoundtablePresetsMigration();
    } else if (unmergedLegacyCount === 0 && !legacyMigrationTask) {
      clearLegacyCustomRoundtablePresets();
    }
  }
  return merged;
}

export async function saveCustomRoundtablePresets(
  presets: readonly CustomRoundtablePreset[],
): Promise<CustomRoundtablePreset[]> {
  const host = useScienceHost();
  const normalized = parseStoredCustomRoundtablePresets(presets);
  await host.saveSettings(current => ({
    science: {
      ...readScienceSettings(current),
      roundtablePresets: normalized,
    },
  }));
  clearLegacyCustomRoundtablePresets();
  return normalized;
}

export async function saveCustomRoundtablePreset(
  preset: CustomRoundtablePreset,
): Promise<CustomRoundtablePreset[]> {
  const host = useScienceHost();
  const normalized = parseStoredCustomRoundtablePresets([preset])[0];
  if (!normalized) {
    throw new Error("自定义圆桌预设配置无效");
  }
  let savedList: CustomRoundtablePreset[] = [];
  let shouldClearLegacy = false;
  await host.saveSettings(current => {
    const science = readScienceSettings(current);
    const stored = parseStoredCustomRoundtablePresets(science.roundtablePresets);
    const legacy = readLegacyCustomRoundtablePresets();
    const { merged, unmergedLegacyCount } = mergeCustomRoundtablePresets(stored, legacy.presets);
    const labelKey = normalized.label.toLowerCase();
    const existingIdx = merged.findIndex(
      item => item.id === normalized.id || item.label.toLowerCase() === labelKey,
    );
    const nextList = [...merged];
    if (existingIdx >= 0) {
      const existing = nextList[existingIdx]!;
      const updated: CustomRoundtablePreset = {
        ...normalized,
        id: existing.id,
      };
      nextList[existingIdx] = updated;
      for (let i = nextList.length - 1; i >= 0; i--) {
        if (i === existingIdx) continue;
        const item = nextList[i]!;
        if (item.id === updated.id || item.label.toLowerCase() === labelKey) {
          nextList.splice(i, 1);
        }
      }
    } else {
      if (nextList.length >= maxCustomRoundtablePresets) {
        throw new Error(`最多可保存 ${maxCustomRoundtablePresets} 个自定义预设，请先删除不常用的预设`);
      }
      nextList.push(normalized);
    }
    savedList = parseStoredCustomRoundtablePresets(nextList);
    shouldClearLegacy = legacy.hasKey && unmergedLegacyCount === 0;
    return {
      science: {
        ...science,
        roundtablePresets: savedList,
      },
    };
  });
  if (shouldClearLegacy) {
    clearLegacyCustomRoundtablePresets();
  }
  return savedList;
}

export async function deleteCustomRoundtablePreset(
  presetId: string,
): Promise<CustomRoundtablePreset[]> {
  const host = useScienceHost();
  const targetId = presetId.trim();
  if (!targetId) {
    return loadCustomRoundtablePresets();
  }
  let savedList: CustomRoundtablePreset[] = [];
  let shouldClearLegacy = false;
  await host.saveSettings(current => {
    const science = readScienceSettings(current);
    const stored = parseStoredCustomRoundtablePresets(science.roundtablePresets);
    const legacy = readLegacyCustomRoundtablePresets();
    const { merged, unmergedLegacyCount } = mergeCustomRoundtablePresets(stored, legacy.presets);
    savedList = merged.filter(item => item.id !== targetId);
    shouldClearLegacy = legacy.hasKey && unmergedLegacyCount === 0;
    return {
      science: {
        ...science,
        roundtablePresets: savedList,
      },
    };
  });
  if (shouldClearLegacy) {
    clearLegacyCustomRoundtablePresets();
  }
  return savedList;
}

export function resolveCustomRoundtablePreset(
  preset: CustomRoundtablePreset,
  models: readonly ScienceModelOption[],
  defaultModelId?: string,
  defaultThinking?: string,
) {
  let hasFallbackModels = false;
  const used = new Set<string>();
  const pickFallback = () =>
    models.find(m => !used.has(m.id)) ??
    (defaultModelId ? models.find(m => m.id === defaultModelId) : undefined) ??
    models[0];

  const seats = preset.seats.map((saved, idx) => {
    const exact = models.find(m => m.id === saved.modelId);
    const chosen = exact ?? pickFallback();
    if (!exact && models.length) hasFallbackModels = true;
    if (chosen) used.add(chosen.id);
    return {
      seatId: `seat-${idx + 1}`,
      roleName: saved.roleName.trim() || `席位${idx + 1}`,
      modelId: chosen?.id ?? defaultModelId ?? "",
      thinkingLevel: resolveActiveThinkingLevel(chosen, saved.thinkingLevel, defaultThinking),
    };
  });

  const workflow = normalizeRoundtableWorkflow(preset);
  const exactMod = preset.moderator.modelId
    ? models.find(m => m.id === preset.moderator.modelId)
    : undefined;
  const modChosen = exactMod ?? models.find(m => m.id === defaultModelId) ?? models[0];
  if (workflow.enableSynthesis && !exactMod && models.length) hasFallbackModels = true;

  return {
    seats,
    moderator: {
      modelId: modChosen?.id ?? seats[0]?.modelId ?? defaultModelId ?? "",
      thinkingLevel: resolveActiveThinkingLevel(modChosen, preset.moderator.thinkingLevel, defaultThinking),
    },
    openingMode: workflow.openingMode,
    enablePeerReview: workflow.enablePeerReview,
    enableSynthesis: workflow.enableSynthesis,
    maxIterations: workflow.maxIterations,
    stopOnConsensus: workflow.stopOnConsensus,
    workflowInstructions: workflow.workflowInstructions ?? "",
    hasDuplicateModels: new Set(seats.map(s => s.modelId).filter(Boolean)).size < seats.filter(s => s.modelId).length,
    hasFallbackModels,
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
