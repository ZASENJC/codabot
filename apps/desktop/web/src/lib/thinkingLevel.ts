import { modelThinkingLevels, thinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";

export const reasoningLabels: Record<ThinkingLevel, string> = {
  off: "关闭",
  minimal: "最小",
  low: "低",
  medium: "中",
  high: "高",
  xhigh: "极高",
  max: "最大",
  ultra: "极致",
};

export type ThinkingSliderOption = {
  value: "" | ThinkingLevel;
  label: string;
  explicit: boolean;
  isMax: boolean;
};

const thinkingOrder = new Map<ThinkingLevel, number>(
  thinkingLevels.map((level, index) => [level, index]),
);

export function sortThinkingLevels(declared?: readonly ThinkingLevel[]): ThinkingLevel[] {
  const levels = modelThinkingLevels(declared);
  const unique = new Set<ThinkingLevel>();
  for (const level of levels) {
    if (thinkingOrder.has(level)) unique.add(level);
  }
  return [...unique].sort((a, b) => (thinkingOrder.get(a) ?? 0) - (thinkingOrder.get(b) ?? 0));
}

export function supportsThinkingAdjustment(declared?: readonly ThinkingLevel[]): boolean {
  const levels = sortThinkingLevels(declared);
  return levels.length > 0 && !(levels.length === 1 && levels[0] === "off");
}

export function buildThinkingOptions(
  declared?: readonly ThinkingLevel[],
  allowDefault = false,
): ThinkingSliderOption[] {
  if (!supportsThinkingAdjustment(declared)) return [];
  const levels = sortThinkingLevels(declared);
  const highest = levels[levels.length - 1];
  const hasMax = Boolean(highest && highest !== "off");
  const items: ThinkingSliderOption[] = [];
  if (allowDefault) {
    items.push({ value: "", label: "默认", explicit: false, isMax: false });
  }
  for (const level of levels) {
    items.push({
      value: level,
      label: reasoningLabels[level],
      explicit: true,
      isMax: hasMax && level === highest,
    });
  }
  return items;
}

export function fallbackThinkingIndex(options: readonly ThinkingSliderOption[]): number {
  if (!options.length) return 0;
  const mediumIdx = options.findIndex(item => item.value === "medium");
  if (mediumIdx >= 0) return mediumIdx;
  const firstActiveIdx = options.findIndex(item => item.value !== "" && item.value !== "off");
  return firstActiveIdx >= 0 ? firstActiveIdx : 0;
}

export function isMaxThinkingLevel(
  declared: readonly ThinkingLevel[] | undefined,
  effort: string | undefined,
): boolean {
  if (!effort || effort === "off" || !supportsThinkingAdjustment(declared)) return false;
  const levels = sortThinkingLevels(declared);
  return levels[levels.length - 1] === effort;
}

export function resolveThinkingBadge(
  declared: readonly ThinkingLevel[] | undefined,
  effort: string | undefined,
): { label: string; explicit: boolean; isMax: boolean; title: string } | undefined {
  if (!supportsThinkingAdjustment(declared)) return undefined;
  const normalized = (effort ?? "") as ThinkingLevel | "";
  const explicitLabel = normalized ? reasoningLabels[normalized] : undefined;
  if (explicitLabel) {
    return {
      label: explicitLabel,
      explicit: true,
      isMax: isMaxThinkingLevel(declared, normalized),
      title: `当前思考强度：${explicitLabel}（点击调整）`,
    };
  }
  return {
    label: "默认",
    explicit: false,
    isMax: false,
    title: "当前思考强度：默认（跟随模型自身设置，点击调整）",
  };
}
