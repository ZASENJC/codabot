import { saveSettings, settings } from "@/stores/settings";

// 本地 harness 清单：目前只有 DSH 兼容；新增 harness 时在此登记对应的宿主模块。
export const localHarnesses = [
  { id: "dsh", module: "deepseekHarness", label: "DeepSeek Harness（DSH）", description: "使用本机安装的 DeepSeek Harness 0.2.x，通过 MCP 连接 Coda Bot。" },
] as const;
export type LocalHarness = typeof localHarnesses[number];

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
