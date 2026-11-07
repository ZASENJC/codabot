import { saveSettings, settings } from "@/stores/settings";

// 本地 harness 清单：内置 pi-coding-agent 与本机外部 harness 模块统一在此登记。
export const localHarnesses = [
  { id: "pi", module: "piCodingAgent", label: "Pi Coding Agent（pi-coding-agent）", description: "使用 Coda Bot 内置的 pi-coding-agent 运行时，直接在工程目录中对话与操作。" },
  { id: "dsh", module: "deepseekHarness", label: "DeepSeek Harness（DSH）", description: "使用本机安装的 DeepSeek Harness 0.2.x，通过 MCP 连接 Coda Bot。" },
] as const;
export type LocalHarness = typeof localHarnesses[number];

export function isBuiltinHarness(name: string) {
  return name === "piCodingAgent";
}

export function selectedHarness(): LocalHarness {
  const id = (settings.value.codaWork as { harness?: unknown } | undefined)?.harness;
  return localHarnesses.find(item => item.id === id) ?? localHarnesses[0];
}

export async function saveSelectedHarness(harness: LocalHarness) {
  await saveSettings(current => {
    const raw = current.codaWork;
    const codaWork = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
    return { codaWork: { ...codaWork, harness: harness.id } };
  });
}

export function isCodaWorkModule(name: string) {
  return localHarnesses.some(item => item.module === name);
}
