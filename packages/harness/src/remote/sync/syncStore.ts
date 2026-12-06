import { computed, reactive, ref } from "vue";
import type { HarnessRemoteEvent, HarnessSyncHandoffResult, HarnessSyncStatus } from "@coda/contracts/harnessRemote";
import * as api from "./syncApi";
import { pathWithin, samePath } from "./syncFormat";

export type DetailTab = "push" | "review" | "conflict" | "trash";

// 同步界面共用的响应式状态：由 `listBindings` 与事件流里的 `sync.status` / `sync.removed` 驱动；整页只有一份。
const bindings = ref<Record<string, HarnessSyncStatus>>({});
const loaded = ref(false);
const notReady = ref(false);
const loadError = ref("");
// 当前左侧工作区目录，由 Harness 页面同步进来。
const workspaceDirectory = ref("");
// 状态条或项目切换器请求打开的详情 / 设置。
const detail = ref<{ bindingId: string; tab: DetailTab } | null>(null);
const settingsId = ref("");
// 项目切换器请求「连接该主机」：远程面板挂载后消费。
const pendingConnectHostId = ref("");
// 新工作树提示请求打开工作树菜单（`path` 非空时直接进入该工作树的切换确认）：状态条上的菜单消费。
const worktreePick = ref<{ bindingId: string; path: string } | null>(null);

// 最近一次「推回远端」的结果与「同步并在本地构建」的进度，按绑定保存。
const lastHandoff = ref<Record<string, HarnessSyncHandoffResult>>({});
const buildProgress = ref<Record<string, { phase: "syncing" | "sending" | "failed" | "done"; message: string }>>({});

// 页面注入的能力：切换左侧工作区、向左侧对话发送消息。
const hooks = reactive({
  openWorkspace: undefined as ((directory: string) => Promise<boolean>) | undefined,
  send: undefined as ((text: string) => boolean) | undefined,
});

function setRecord<T>(target: { value: Record<string, T> }, bindingId: string, value: T | undefined) {
  const { [bindingId]: _old, ...rest } = target.value;
  target.value = value === undefined ? rest : { ...rest, [bindingId]: value };
}

const list = computed(() => Object.values(bindings.value));

function apply(status: HarnessSyncStatus) {
  bindings.value = { ...bindings.value, [status.binding.bindingId]: status };
}

function remove(bindingId: string) {
  const { [bindingId]: _removed, ...rest } = bindings.value;
  bindings.value = rest;
  setRecord(lastHandoff, bindingId, undefined);
  setRecord(buildProgress, bindingId, undefined);
  if (detail.value?.bindingId === bindingId) detail.value = null;
  if (settingsId.value === bindingId) settingsId.value = "";
}

async function load() {
  try {
    const items = await api.listBindings();
    bindings.value = Object.fromEntries(items.map(item => [item.binding.bindingId, item]));
    notReady.value = false;
    loadError.value = "";
  } catch (error) {
    notReady.value = api.isNotReady(error);
    loadError.value = notReady.value ? "" : api.syncErrorText(error, "读取同步绑定失败");
  } finally {
    loaded.value = true;
  }
}

/** 事件流入口：处理同步事件，返回是否已消费。 */
function handleEvent(event: HarnessRemoteEvent) {
  if (event.type === "sync.status") apply(event.status);
  else if (event.type === "sync.removed") remove(event.bindingId);
  else return false;
  return true;
}

const forHost = (hostId: string) => list.value.filter(item => item.binding.hostId === hostId);
/** 工程内的同步绑定：落在工程目录本身的在前，其次是落在工程子目录里的（按创建先后）。 */
function forProject(directory: string) {
  if (!directory) return [];
  const inside = list.value.filter(item => pathWithin(item.binding.localDirectory, directory));
  return [...inside.filter(item => samePath(item.binding.localDirectory, directory)), ...inside.filter(item => !samePath(item.binding.localDirectory, directory))];
}

// 终端状态条的绑定选择：同步按工程配置，打开了工程时只认当前工程（含其子目录）在该主机上的绑定（没有则由状态条引导为当前工程开启同步）；
// 尚未打开工程时才回退到与默认目录一致的、再到该主机的任一绑定。
function pickForHost(hostId: string, remotePath?: string) {
  if (workspaceDirectory.value) return forProject(workspaceDirectory.value).find(item => item.binding.hostId === hostId);
  const items = forHost(hostId);
  return (remotePath ? items.find(item => samePath(item.binding.remotePath, remotePath)) : undefined) ?? items[0];
}

function openDetail(bindingId: string, tab: DetailTab) {
  detail.value = { bindingId, tab };
}

export function useSyncStore() {
  return {
    bindings, list, loaded, notReady, loadError, workspaceDirectory, detail, settingsId, pendingConnectHostId, hooks, lastHandoff, buildProgress, worktreePick,
    setRecord, apply, remove, load, handleEvent, forHost, forProject, pickForHost, openDetail,
    openSettings: (bindingId: string) => { settingsId.value = bindingId; },
    pickWorktree: (bindingId: string, path = "") => { worktreePick.value = { bindingId, path }; },
  };
}

export type SyncStore = ReturnType<typeof useSyncStore>;
