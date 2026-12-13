import { computed, shallowReactive, type Ref } from "vue";
import type { BotKernel, BotKernelCatalog } from "@coda/contracts/agent/types";
import { clientApi } from "@coda/contracts/clientApi";
import type { ClientKernelAccess } from "@coda/contracts/clientPolicy";

export const kernelLabels = {
  codacli: "Coda",
  codex: "Codex",
  codexCoda: "Codex · Coda 模型",
  agy: "Antigravity",
} satisfies Record<BotKernel, string>;

export type KernelAccess = ClientKernelAccess & { kernel: Exclude<BotKernel, "codacli"> };

export async function readKernelAccess(file: string, forget?: KernelAccess, signal?: AbortSignal) {
  const endpoint = clientApi.botKernelAccess;
  const response = await fetch(endpoint.path, {
    method: endpoint.method,
    headers: { "Content-Type": "application/json", "x-coda-workspace": "1", "x-coda-desktop": "1" },
    body: JSON.stringify({ file, forget: forget?.kernel, revision: forget?.revision }),
    signal: signal ?? AbortSignal.timeout(15000),
  });
  const result = await response.json() as { data?: ClientKernelAccess[]; message?: string };
  if (!response.ok || !Array.isArray(result.data)) throw new Error(result.message || "无法读取内核授权");
  return result.data.filter((item): item is KernelAccess =>
    item.kernel === "codex" || item.kernel === "codexCoda" || item.kernel === "agy");
}

export type NativeSelection = { catalog?: BotKernelCatalog; model?: string; effort?: string };

// 只缓存本窗口实际见过的选项。宿主按当前会话重新确认可用性，原生线程自己保留模型。
const bySession = shallowReactive(new Map<string, NativeSelection>());

export function useNativeSelection(session: Ref<string>, kernel: Ref<BotKernel>) {
  const key = computed(() => session.value && (kernel.value === "codex" || kernel.value === "agy")
    ? JSON.stringify([session.value, kernel.value]) : "");
  const selection = computed<NativeSelection>({
    get: () => bySession.get(key.value) ?? {},
    set(value) { if (key.value) bySession.set(key.value, value); },
  });
  const input = computed(() => ({
    kernelModel: selection.value.model,
    kernelEffort: selection.value.effort,
  }));
  function receive(catalog: BotKernelCatalog) {
    if (catalog.kernel !== kernel.value || !key.value) return;
    selection.value = { catalog, model: catalog.model ?? undefined, effort: catalog.model && catalog.effort || undefined };
  }
  return { selection, input, receive };
}
