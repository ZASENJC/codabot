import { computed, shallowReactive, type Ref } from "vue";
import type { BotKernel, BotKernelCatalog } from "@coda/contracts/agent/types";

export const kernelLabels = {
  codacli: "Coda",
  codex: "Codex",
  codexCoda: "Codex · Coda 模型",
  agy: "Antigravity",
} satisfies Record<BotKernel, string>;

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
