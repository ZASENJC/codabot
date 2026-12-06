import { computed, ref } from "vue";
import type { HarnessRemoteImportChange, HarnessRemoteImportEntry, HarnessRemoteImportPreview } from "@coda/contracts/harnessRemote";
import { errorMessage, importHosts, previewImport } from "./remoteApi";

/** 预览条目的处理方式：新主机可导入，已存在且与配置不一致的可更新，其余只展示。 */
export type ImportRowKind = "new" | "update" | "current" | "noUser";

export function rowKindOf(entry: HarnessRemoteImportEntry): ImportRowKind {
  if (entry.exists) return entry.changes?.length ? "update" : "current";
  return entry.username ? "new" : "noUser";
}

export const importFieldLabels: Record<HarnessRemoteImportChange["field"], string> = {
  host: "地址",
  port: "端口",
  username: "用户名",
  keyPath: "认证",
  jump: "跳板",
};

/** 差异值的显示：认证空串为 ssh-agent，跳板空串为直连。 */
export function importValueText(field: HarnessRemoteImportChange["field"], value: string) {
  if (value) return value;
  return field === "keyPath" ? "ssh-agent" : field === "jump" ? "直连" : "（空）";
}

export type ImportOutcome = { imported: number; updated: number; failures: string[] };

export function outcomeText({ imported, updated }: ImportOutcome) {
  if (imported && updated) return `已导入 ${imported} 台、更新 ${updated} 台主机`;
  return updated ? `已更新 ${updated} 台主机` : `已导入 ${imported} 台主机`;
}

// `~/.ssh/config` 导入与同步：导入对话框与首次打开远程标签时的内嵌列表共用。
export function useSshImport() {
  const preview = ref<HarnessRemoteImportPreview>();
  const selected = ref<string[]>([]);
  const loading = ref(false);
  const applying = ref(false);
  const message = ref("");
  const failures = ref<string[]>([]);

  const entries = computed(() => preview.value?.entries ?? []);
  const selectable = computed(() => entries.value.filter(item => ["new", "update"].includes(rowKindOf(item))).map(item => item.alias));
  const newCount = computed(() => entries.value.filter(item => rowKindOf(item) === "new").length);
  const updateCount = computed(() => entries.value.filter(item => rowKindOf(item) === "update").length);
  const picked = computed(() => entries.value.filter(item => selected.value.includes(item.alias)));
  const newAliases = computed(() => picked.value.filter(item => rowKindOf(item) === "new").map(item => item.alias));
  const updateAliases = computed(() => picked.value.filter(item => rowKindOf(item) === "update").map(item => item.alias));
  const pickedCount = computed(() => newAliases.value.length + updateAliases.value.length);
  // 读取已完成（成功或失败），用于判断首次打开时要不要改弹添加主机对话框。
  const ready = computed(() => !loading.value && (preview.value !== undefined || message.value !== ""));
  const actionLabel = computed(() => {
    const count = pickedCount.value;
    if (newAliases.value.length && updateAliases.value.length) return `导入并更新（${count}）`;
    return updateAliases.value.length ? `更新所选（${count}）` : `导入所选（${count}）`;
  });

  // 新主机默认勾选；更新会改写已有档案（已连接的会断开），默认不勾，由用户确认。
  function setPreview(next: HarnessRemoteImportPreview) {
    preview.value = next;
    selected.value = next.entries.filter(item => rowKindOf(item) === "new").map(item => item.alias);
  }

  async function load() {
    preview.value = undefined;
    selected.value = [];
    message.value = "";
    failures.value = [];
    loading.value = true;
    try {
      setPreview(await previewImport());
    } catch (error) {
      message.value = errorMessage(error, "读取 ~/.ssh/config 失败");
    } finally {
      loading.value = false;
    }
  }

  function toggle(alias: string, on: boolean) {
    const rest = selected.value.filter(item => item !== alias);
    selected.value = on ? [...rest, alias] : rest;
  }

  function selectAll() {
    selected.value = [...selectable.value];
  }

  function clearAll() {
    selected.value = [];
  }

  /** 导入所选新主机并更新所选已有主机；请求失败时返回 `undefined`（原因见 `message`）。 */
  async function apply(): Promise<ImportOutcome | undefined> {
    const aliases = newAliases.value;
    const updates = updateAliases.value;
    if (!aliases.length && !updates.length) return undefined;
    applying.value = true;
    message.value = "";
    try {
      const result = await importHosts({ aliases, updates });
      const after = (alias: string) => result.entries.find(item => item.alias === alias);
      failures.value = result.failures ?? [];
      setPreview(result);
      return {
        imported: aliases.filter(alias => after(alias)?.exists).length,
        updated: updates.filter(alias => !after(alias)?.changes?.length).length,
        failures: failures.value,
      };
    } catch (error) {
      message.value = errorMessage(error, "导入失败");
      return undefined;
    } finally {
      applying.value = false;
    }
  }

  return {
    preview, entries, selected, selectable, newCount, updateCount, pickedCount, loading, applying, ready, message, failures, actionLabel,
    load, toggle, selectAll, clearAll, apply,
  };
}

export type SshImport = ReturnType<typeof useSshImport>;
