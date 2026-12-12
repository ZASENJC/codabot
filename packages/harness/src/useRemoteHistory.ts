import { computed, watch, type Ref } from "vue";
import type { HarnessProject } from "./host";
import type { AcpSessionStore } from "./acp/acpSession";
import type { CcStore, BoundWorkspaceEntry, RemoteHistoryTarget } from "./cc/ccSession";
import type { RemoteSession } from "./remote/remoteSession";
import { useSyncStore } from "./remote/sync/syncStore";

interface RemoteHistoryOptions {
  displayProjects: Ref<readonly HarnessProject[]>;
  currentDirectory: Ref<string>;
  isGuidePreview: Ref<boolean>;
  remoteSession: RemoteSession;
  ccStore: CcStore;
  allAcpStores: readonly AcpSessionStore[];
}

// 仅组织各工程的分页请求，各内核 store 继续负责缓存、请求合并与连接。
export function useRemoteHistory(options: RemoteHistoryOptions) {
  const { displayProjects, currentDirectory, isGuidePreview, remoteSession, ccStore, allAcpStores } = options;
  const syncStore = useSyncStore();

  /** 已绑定工作区条目（仅同步绑定）：连上远程主机后默认只按工作区批量读取前 10 条主会话。 */
  function boundRemoteWorkspaceEntries(): BoundWorkspaceEntry[] {
    const entries: BoundWorkspaceEntry[] = [];
    const dirs = new Set<string>(displayProjects.value.map(item => item.directory));
    if (currentDirectory.value) dirs.add(currentDirectory.value);
    for (const directory of dirs) {
      for (const item of syncStore.forProject(directory)) {
        const cwd = item.binding.remotePath?.trim();
        if (item.binding.hostId && cwd?.startsWith("/")) {
          entries.push({ project: directory, hostId: item.binding.hostId, cwd });
        }
      }
    }
    return entries;
  }

  /** 点击某工程「展开更多」时纳入的全部远端目录（绑定工作区 + 已保存执行位置 + 索引记录）。 */
  function expandedRemoteTargetsFor(directory: string): RemoteHistoryTarget[] {
    if (!directory) return [];
    const targets: RemoteHistoryTarget[] = [];
    for (const item of syncStore.forProject(directory)) {
      const cwd = item.binding.remotePath?.trim();
      if (item.binding.hostId && cwd?.startsWith("/")) {
        targets.push({ hostId: item.binding.hostId, cwd });
      }
    }
    try {
      const saved = JSON.parse(localStorage.getItem(`coda.harness.cc.location:${directory}`) ?? "{}") as { hostId?: string; cwd?: string };
      if (saved.hostId && typeof saved.cwd === "string" && saved.cwd.trim().startsWith("/")) {
        targets.push({ hostId: saved.hostId, cwd: saved.cwd.trim() });
      }
    } catch {
      // 忽略损坏的本地执行位置缓存
    }
    for (const session of ccStore.sessionsForProject(directory)) {
      if (session.hostId && session.cwd.startsWith("/")) {
        targets.push({ hostId: session.hostId, cwd: session.cwd });
      }
    }
    return targets;
  }

  function syncAllBoundRemoteHistory(force = false) {
    if (isGuidePreview.value && !currentDirectory.value) return;
    ccStore.syncBoundHistories(boundRemoteWorkspaceEntries(), {
      activeProject: currentDirectory.value,
      force,
    });
  }

  function onExpandProjectMore(directory: string) {
    if (!directory || (isGuidePreview.value && !currentDirectory.value)) return;
    for (const store of allAcpStores) void store.loadDirectorySessions(directory, { expand: true, allowUnknown: true });
    void ccStore.expandProjectHistory(directory, expandedRemoteTargetsFor(directory));
  }

  const hasMoreSessionsByDirectory = computed<Readonly<Record<string, boolean>>>(() => {
    if (!currentDirectory.value && isGuidePreview.value) return {};
    const map: Record<string, boolean> = {};
    for (const project of displayProjects.value) {
      const dir = project.directory;
      if (allAcpStores.some(store => store.hasMoreForDirectory(dir)) || ccStore.hasMoreForProject(dir)) {
        map[dir] = true;
      }
    }
    return map;
  });

  const loadingMoreSessionsByDirectory = computed<Readonly<Record<string, boolean>>>(() => {
    const map: Record<string, boolean> = {};
    for (const project of displayProjects.value) {
      const dir = project.directory;
      if (allAcpStores.some(store => store.loadingMoreByDirectory[dir]) || ccStore.loadingMoreByProject[dir]) {
        map[dir] = true;
      }
    }
    return map;
  });

  const remoteHistoryWatchKey = computed(() => {
    if (isGuidePreview.value && !currentDirectory.value) return "";
    const connected = Object.entries(remoteSession.hostStates.value)
      .filter(([, state]) => state.status === "connected")
      .map(([id]) => id)
      .sort();
    const bindings = boundRemoteWorkspaceEntries()
      .map(entry => JSON.stringify([entry.project, entry.hostId, entry.cwd.replace(/\/+$/, "") || "/"]))
      .sort();
    return JSON.stringify([connected, currentDirectory.value, bindings]);
  });

  watch(
    remoteHistoryWatchKey,
    (_key, _prev, cleanup) => {
      const timer = setTimeout(() => syncAllBoundRemoteHistory(false), 120);
      cleanup(() => clearTimeout(timer));
    },
    { immediate: true },
  );

  return { hasMoreSessionsByDirectory, loadingMoreSessionsByDirectory, onExpandProjectMore, syncAllBoundRemoteHistory };
}
