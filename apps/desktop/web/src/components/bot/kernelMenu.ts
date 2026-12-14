import { computed, shallowReactive, type Ref } from "vue";
import type { BotKernel, BotKernelCatalog } from "@coda/contracts/agent/types";
import { clientApi } from "@coda/contracts/clientApi";
import type { ClientKernelAccess, ClientKernelCatalog, ClientKernelQuery } from "@coda/contracts/clientPolicy";

export const kernelLabels = {
  codacli: "Coda",
  codex: "Codex",
  codexCoda: "Codex · Coda 模型",
  agy: "Antigravity",
} satisfies Record<BotKernel, string>;

export type KernelAccess = ClientKernelAccess & { kernel: Exclude<BotKernel, "codacli"> };

async function kernelRequest<T>(
  endpoint: typeof clientApi.botKernelAccess | typeof clientApi.botKernelCatalog,
  input: object,
  signal: AbortSignal,
) {
  const response = await fetch(endpoint.path, {
    method: endpoint.method,
    headers: { "Content-Type": "application/json", "x-coda-workspace": "1", "x-coda-desktop": "1" },
    body: JSON.stringify(input),
    signal,
  });
  const result = await response.json() as { data?: T; message?: string };
  if (!response.ok || !result.data) throw new Error(result.message || "无法读取本机内核信息");
  return result.data;
}

export async function readKernelAccess(file: string, forget?: KernelAccess, signal?: AbortSignal) {
  const data = await kernelRequest<ClientKernelAccess[]>(clientApi.botKernelAccess, {
    file, forget: forget?.kernel, revision: forget?.revision,
  }, signal ?? AbortSignal.timeout(15000));
  if (!Array.isArray(data)) throw new Error("无法读取内核授权");
  return data.filter((item): item is KernelAccess =>
    item.kernel === "codex" || item.kernel === "codexCoda" || item.kernel === "agy");
}

export async function readKernelCatalog(query: ClientKernelQuery, signal: AbortSignal) {
  const catalog = await kernelRequest<ClientKernelCatalog>(clientApi.botKernelCatalog, query, signal);
  if (catalog.kernel !== query.localKernel || !Array.isArray(catalog.models) || !Array.isArray(catalog.efforts)) {
    throw new Error("原生模型列表无效，请重新打开");
  }
  return catalog;
}

export type NativeSelection = { catalog?: ClientKernelCatalog; loaded?: number; model?: string; effort?: string };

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
    selection.value = { catalog, loaded: Date.now(), model: catalog.model ?? undefined, effort: catalog.model && catalog.effort || undefined };
  }
  return { key, selection, input, receive };
}
