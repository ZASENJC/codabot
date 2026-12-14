import { modelThinkingLevels, thinkingLevelLabels, thinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";

export const reasoningLabels = thinkingLevelLabels;

export type ThinkingSliderOption = {
  value: string;
  label: string;
  explicit: boolean;
  isMax: boolean;
  isOff?: boolean;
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
      isOff: level === "off",
    });
  }
  return items;
}

const nativeEffortAliases: Record<string, ThinkingLevel> = {
  off: "off",
  none: "off",
  disabled: "off",
  false: "off",
  关闭: "off",
  minimal: "minimal",
  min: "minimal",
  最小: "minimal",
  low: "low",
  低: "low",
  medium: "medium",
  med: "medium",
  normal: "medium",
  中: "medium",
  high: "high",
  高: "high",
  xhigh: "xhigh",
  extra_high: "xhigh",
  very_high: "xhigh",
  极高: "xhigh",
  max: "max",
  最大: "max",
  ultra: "ultra",
  极致: "ultra",
};

function matchNativeThinkingLevel(name: string): ThinkingLevel | undefined {
  const normalized = name.trim().toLowerCase().replace(/[\s-]+/g, "_");
  return nativeEffortAliases[normalized];
}

// 将外部原生内核返回的推理档位列表规范为与 codacli 一致的滑块选项：
// 保留原始不透明 key 作为 value，优先映射中文短标并在全部命中标准档位时按弱到强排序。
export function buildNativeThinkingOptions(
  choices: readonly { key: string; name: string }[],
  allowDefault = false,
): ThinkingSliderOption[] {
  const seenKeys = new Set<string>();
  const parsed: { key: string; label: string; level?: ThinkingLevel }[] = [];
  for (const item of choices) {
    const label = item.name.trim();
    if (!item.key || !label || seenKeys.has(item.key)) continue;
    seenKeys.add(item.key);
    const level = matchNativeThinkingLevel(label);
    parsed.push({ key: item.key, label: level ? reasoningLabels[level] : label, level });
  }
  if (!parsed.length) return [];
  const uniqueLevels = new Set(parsed.map(item => item.level).filter((level): level is ThinkingLevel => Boolean(level)));
  const ordered = uniqueLevels.size === parsed.length
    ? [...parsed].sort((a, b) => (thinkingOrder.get(a.level!) ?? 0) - (thinkingOrder.get(b.level!) ?? 0))
    : parsed;
  if (ordered.length === 1 && ordered[0]!.level === "off") return [];
  let maxIdx = -1;
  for (let i = ordered.length - 1; i >= 0; i--) {
    if (ordered[i]!.level !== "off") {
      maxIdx = i;
      break;
    }
  }
  if (maxIdx < 0) return [];
  const items: ThinkingSliderOption[] = [];
  if (allowDefault) {
    items.push({ value: "", label: "默认", explicit: false, isMax: false });
  }
  for (let index = 0; index < ordered.length; index++) {
    const item = ordered[index]!;
    items.push({
      value: item.key,
      label: item.label,
      explicit: true,
      isMax: index === maxIdx,
      isOff: item.level === "off",
    });
  }
  return items;
}

export function fallbackThinkingIndex(options: readonly ThinkingSliderOption[]): number {
  if (!options.length) return 0;
  const mediumIdx = options.findIndex(item => item.value === "medium" || item.label === reasoningLabels.medium);
  if (mediumIdx >= 0) return mediumIdx;
  const firstActiveIdx = options.findIndex(item => item.value !== "" && !item.isOff && item.value !== "off");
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
