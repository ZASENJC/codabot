import { modelThinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";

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

export function supportsThinkingAdjustment(declared?: readonly ThinkingLevel[]): boolean {
  const levels = modelThinkingLevels(declared);
  return levels.length > 0 && !(levels.length === 1 && levels[0] === "off");
}

export function resolveThinkingBadge(
  declared: readonly ThinkingLevel[] | undefined,
  effort: string | undefined,
): { label: string; explicit: boolean; title: string } | undefined {
  if (!supportsThinkingAdjustment(declared)) return undefined;
  const normalized = (effort ?? "") as ThinkingLevel | "";
  const explicitLabel = normalized ? reasoningLabels[normalized] : undefined;
  if (explicitLabel) {
    return {
      label: explicitLabel,
      explicit: true,
      title: `当前思考强度：${explicitLabel}（在模型列表中可切换）`,
    };
  }
  return {
    label: "默认",
    explicit: false,
    title: "当前思考强度：默认（跟随模型自身设置，在模型列表中可切换）",
  };
}
