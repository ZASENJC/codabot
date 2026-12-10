// ultra 是部分上游（如 GPT-6.x）在 max 之上的一档；pi-ai 不认识它，交给 SDK 时按 max 处理。
export const thinkingLevels = ["off", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"] as const;
export const defaultThinkingLevels = ["low", "medium", "high"] as const;

export type ThinkingLevel = typeof thinkingLevels[number];
export type ReasoningEfforts = false | Partial<Record<ThinkingLevel, string | null>>;

// 档位的中文显示名：思考滑块、模型弹层与外部内核（dsh）的强度选项共用同一份。
export const thinkingLevelLabels: Record<ThinkingLevel, string> = {
  off: "关闭",
  minimal: "最小",
  low: "低",
  medium: "中",
  high: "高",
  xhigh: "极高",
  max: "最大",
  ultra: "极致",
};

// 模型目录给出的档位已按“手动声明 → 上游声明 → 官方目录”取好；都没有时用通用档位。页面展示与服务端校验共用这一条规则。
// 只有 ["off"] 表示已知不支持思考，不能调节。
export function modelThinkingLevels(declared?: readonly ThinkingLevel[]): readonly ThinkingLevel[] {
  return declared?.length ? declared : defaultThinkingLevels;
}

// 交给 pi-ai / SDK 的档位：它们没有 ultra，按最接近的 max 处理；我们自己发请求时仍原样发送 ultra。
export function sdkThinkingLevel(level: ThinkingLevel): Exclude<ThinkingLevel, "ultra"> {
  return level === "ultra" ? "max" : level;
}
