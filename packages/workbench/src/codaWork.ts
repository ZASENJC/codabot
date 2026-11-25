import { useHost } from "./host";

// 内置页使用宿主选中的内核，旧设置 ID 和 piCodingAgent 深链仍可打开它。
export const localHarnesses = [
  { id: "pi", module: "builtinHarness", label: "Coda 内置 Harness", description: "使用开发者设置选定的对话内核，在当前工程中对话与操作。" },
  { id: "dsh", module: "deepseekHarness", label: "DeepSeek Harness（DSH）", description: "使用本机安装的 DeepSeek Harness 0.2.x，通过 MCP 连接 Coda Bot。" },
] as const;
export type LocalHarness = typeof localHarnesses[number];

export function isBuiltinHarness(name: string) {
  return name === "builtinHarness" || name === "piCodingAgent";
}

export function selectedHarness(): LocalHarness {
  const id = (useHost().settings.value.codaWork as { harness?: unknown } | undefined)?.harness;
  return localHarnesses.find(item => item.id === id) ?? localHarnesses[0];
}

export async function saveSelectedHarness(harness: LocalHarness) {
  await useHost().saveSettings(current => {
    const raw = current.codaWork;
    const codaWork = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
    return { codaWork: { ...codaWork, harness: harness.id } };
  });
}

export function isCodaWorkModule(name: string) {
  return isBuiltinHarness(name) || localHarnesses.some(item => item.module === name);
}
