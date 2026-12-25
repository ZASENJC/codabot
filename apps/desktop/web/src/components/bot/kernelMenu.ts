import { computed, onBeforeUnmount, ref, shallowReactive, watch, type Ref } from "vue";
import type { BotKernel, BotKernelCatalog } from "@coda/contracts/agent/types";
import { clientApi } from "@coda/contracts/clientApi";
import type { ClientKernelAccess, ClientKernelCatalog, ClientKernelChoice, ClientKernelQuery } from "@coda/contracts/clientPolicy";
import { buildNativeThinkingOptions } from "@/lib/thinkingLevel";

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

// 内核按会话单独写入，宿主返回最新的整张选择表。手机已批准设备写回的选择也一并刷新到本页。
export async function saveKernelChoice(file: string, kernel: BotKernel) {
  const response = await fetch(clientApi.botKernelSave.path, {
    method: clientApi.botKernelSave.method,
    headers: { "Content-Type": "application/json", "x-coda-workspace": "1", "x-coda-desktop": "1" },
    body: JSON.stringify({ file, kernel }),
  });
  const result = await response.json() as { data?: { botLocalKernels?: Record<string, string> }; message?: string };
  if (!response.ok || !result.data?.botLocalKernels) throw new Error(result.message || "无法保存内核选择，请稍后再试");
  return result.data.botLocalKernels;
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

export type NativeSelection = {
  catalog?: ClientKernelCatalog;
  // 记录本次预览目录是否针对指定模型查询（agy 切模型时会临时改变预览会话的当前模型）。
  catalogModelQuery?: string;
  loaded?: number;
  model?: string;
  effort?: string;
};

export function effectiveModelForSelection(selection: NativeSelection): string | undefined {
  const { catalog, model, catalogModelQuery } = selection;
  if (model === "ask") return undefined;
  if (model) return model;
  return !catalogModelQuery ? catalog?.model : undefined;
}

export function levelsForSelection(selection: NativeSelection): ClientKernelChoice[] {
  const { catalog, model } = selection;
  if (!catalog || model === "ask") return [];
  const effectiveModel = effectiveModelForSelection(selection);
  if (!effectiveModel) return [];
  if (effectiveModel === catalog.model) return catalog.efforts;
  return catalog.models.find(item => item.key === effectiveModel)?.levels ?? [];
}

// 核对不显式传 kernelEffort 时后端实际会沿用的档位：
// Codex 切模型时若新模型支持会话当前 catalog.effort 会原样沿用，agy 仅展示当前预览模型的 catalog.efforts。
function knownDefaultEffort(selection: NativeSelection): string | undefined {
  const levels = levelsForSelection(selection);
  const catalogEffort = selection.catalog?.effort;
  if (catalogEffort && levels.some(item => item.key === catalogEffort)) return catalogEffort;
  return undefined;
}

export function activeEffortForSelection(selection: NativeSelection): string {
  const levels = levelsForSelection(selection);
  if (!levels.length) return "";
  if (selection.effort && levels.some(item => item.key === selection.effort)) return selection.effort;
  return knownDefaultEffort(selection) ?? "";
}

// 只缓存本窗口实际见过的选项。宿主按当前会话重新确认可用性，原生线程自己保留模型。
const bySession = shallowReactive(new Map<string, NativeSelection>());

export function useNativeSelection(
  session: Ref<string>,
  kernel: Ref<BotKernel>,
  sessionFile: Ref<string>,
  locked: Ref<boolean>,
) {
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

  const loadingCatalog = ref(false);
  const catalogError = ref("");
  let activeRequest: { controller: AbortController; purpose: "menu" | "effort" } | undefined;

  function cancelCatalog(purpose?: "menu" | "effort") {
    if (!activeRequest) return;
    if (purpose && activeRequest.purpose !== purpose) return;
    const current = activeRequest;
    activeRequest = undefined;
    current.controller.abort();
    loadingCatalog.value = false;
  }

  onBeforeUnmount(() => cancelCatalog());
  watch([key, locked], () => {
    cancelCatalog();
    catalogError.value = "";
  });

  async function loadCatalog(options?: { force?: boolean; kernelModel?: string; purpose?: "menu" | "effort" }) {
    if (locked.value || !key.value || !sessionFile.value) return false;
    if (kernel.value !== "codex" && kernel.value !== "agy") return false;
    const requestKey = key.value;
    const requestKernel = kernel.value;
    const requestFile = sessionFile.value;
    const previous = selection.value;
    const explicitModel = requestKernel === "agy"
      ? (options?.kernelModel !== undefined
        ? (options.kernelModel || undefined)
        : (previous.model && previous.model !== "ask" ? previous.model : undefined))
      : undefined;
    const needLevels = requestKernel === "agy" && Boolean(explicitModel) && explicitModel !== previous.catalog?.model;
    const staleDefault = requestKernel === "agy" && !explicitModel && Boolean(previous.catalogModelQuery);
    if (!options?.force && !needLevels && !staleDefault && previous.catalog?.models.length && Date.now() - (previous.loaded ?? 0) < 30000) {
      catalogError.value = "";
      return true;
    }
    cancelCatalog();
    const controller = new AbortController();
    const entry = { controller, purpose: options?.purpose ?? "menu" };
    activeRequest = entry;
    catalogError.value = "";
    loadingCatalog.value = true;
    try {
      const result = await readKernelCatalog(
        { sessionFile: requestFile, localKernel: requestKernel, kernelModel: explicitModel },
        AbortSignal.any([controller.signal, AbortSignal.timeout(23000)]),
      );
      if (controller.signal.aborted || locked.value || key.value !== requestKey) return false;
      const latest = bySession.get(requestKey) ?? {};
      if (requestKernel === "agy") {
        const latestTarget = latest.model && latest.model !== "ask" ? latest.model : undefined;
        if (latestTarget !== explicitModel) return false;
      }
      const next: NativeSelection = {
        ...latest,
        catalog: result,
        catalogModelQuery: requestKernel === "agy" ? explicitModel : undefined,
        loaded: Date.now(),
      };
      const validLevels = levelsForSelection(next);
      next.effort = validLevels.find(level => level.key === latest.effort)?.key;
      bySession.set(requestKey, next);
      return true;
    } catch (err) {
      if (!controller.signal.aborted && key.value === requestKey) {
        catalogError.value = err instanceof Error ? err.message : "无法读取原生模型";
      }
      return false;
    } finally {
      if (activeRequest === entry) {
        activeRequest = undefined;
        loadingCatalog.value = false;
      }
    }
  }

  function pickModel(value: string) {
    if (locked.value || !key.value) return;
    const current = selection.value;
    const currentValue = current.model ?? "";
    if (value === currentValue) return;
    catalogError.value = "";
    const nextModel = value || undefined;
    const catalog = current.catalog;
    const nextEffort = nextModel && nextModel === catalog?.model ? catalog.effort : undefined;
    selection.value = {
      ...current,
      model: nextModel,
      effort: nextEffort,
    };
    if (kernel.value === "agy" && nextModel && nextModel !== "ask" && nextModel !== catalog?.model) {
      void loadCatalog({ force: true, kernelModel: nextModel, purpose: "effort" });
    } else if (!nextModel && current.catalogModelQuery) {
      void loadCatalog({ force: true, kernelModel: "", purpose: "effort" });
    }
  }

  function pickEffort(effortKey: string) {
    if (locked.value || !key.value) return;
    const current = selection.value;
    if (!effortKey) {
      if (current.effort !== undefined) {
        selection.value = { ...current, effort: undefined };
      }
      return;
    }
    const levels = levelsForSelection(current);
    if (!levels.some(item => item.key === effortKey)) return;
    const resolvedModel = effectiveModelForSelection(current);
    if (!resolvedModel) return;
    selection.value = {
      ...current,
      model: resolvedModel,
      effort: effortKey,
    };
  }

  const thinkingOptions = computed(() => {
    const levels = levelsForSelection(selection.value);
    const allowDefault = levels.length > 0 && !knownDefaultEffort(selection.value);
    return buildNativeThinkingOptions(levels, allowDefault);
  });
  const thinkingEffort = computed({
    get: () => activeEffortForSelection(selection.value),
    set: value => pickEffort(value),
  });
  const thinkingNeedsCatalog = computed(() => {
    if (!key.value) return false;
    const current = selection.value;
    if (current.model === "ask") return false;
    if (thinkingOptions.value.length > 0) return false;
    if (!current.catalog) return true;
    if (!current.model && Boolean(current.catalogModelQuery)) return true;
    if (kernel.value !== "agy" || !current.model) return false;
    if (!current.catalog.models.some(item => item.key === current.model)) return false;
    return current.model !== current.catalog.model && current.catalogModelQuery !== current.model;
  });

  function receive(catalog: BotKernelCatalog) {
    if (catalog.kernel !== kernel.value || !key.value) return;
    catalogError.value = "";
    selection.value = {
      catalog,
      catalogModelQuery: undefined,
      loaded: Date.now(),
      model: catalog.model ?? undefined,
      effort: catalog.model && catalog.effort || undefined,
    };
  }

  return {
    key,
    selection,
    input,
    loadingCatalog,
    catalogError,
    thinkingOptions,
    thinkingEffort,
    thinkingNeedsCatalog,
    loadCatalog,
    cancelCatalog,
    pickModel,
    pickEffort,
    receive,
  };
}
