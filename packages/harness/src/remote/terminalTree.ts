import { ref } from "vue";
import type { HarnessRemoteTerminal, HarnessRemoteTmuxSession, HarnessSyncStatus, HarnessSyncWorktree } from "@coda/contracts/harnessRemote";
import { baseName, normalizePath, pathWithin, samePath, worktreeName } from "./sync/syncFormat";
import { useSyncStore } from "./sync/syncStore";

/**
 * 终端实际所在的远端工作树（设计 §3.4）。终端的当前目录依次取：
 * CLI Agent 会话记录里最近的工作目录（Agent 用自己的工具进出工作树时进程目录不变，只有这里准）、
 * tmux 受管会话报的窗格目录、新建时的起始目录；再对到同步绑定列出的工作树里（取包含它的最深的一个）。
 */
export type TerminalTree = {
  /** 终端的当前目录。 */
  dir: string;
  /** 所在的工作树；目录不在任何已列出的工作树里时缺省。 */
  worktree?: HarnessSyncWorktree;
  /** 分支名（分离 HEAD 时为提交号）；对不上工作树时用 Agent 报的分支，再不行用目录名。 */
  label: string;
};

// 受管会话列表（含各会话的窗格目录），由远程面板随探针刷新写入，按主机存。
const sessionsByHost = ref<Record<string, readonly HarnessRemoteTmuxSession[]>>({});

export function setManagedSessions(hostId: string, sessions: readonly HarnessRemoteTmuxSession[]) {
  if (hostId) sessionsByHost.value = { ...sessionsByHost.value, [hostId]: sessions };
}

/** 绑定同步的那个工作树的根目录（绑定落在工作树子目录时取工作树根）。 */
export function syncedTreePath(status: HarnessSyncStatus) {
  return status.worktrees.find(item => item.current)?.path ?? status.binding.remotePath;
}

/** 终端用过的各个目录（去重，按 [`TerminalTree`] 里的优先顺序）：解析终端输出里的相对路径时依次尝试。 */
export function dirsOf(item: HarnessRemoteTerminal) {
  const pane = sessionsByHost.value[item.hostId]?.find(entry => entry.terminalId === item.terminalId)?.cwd;
  return [...new Set([item.workDir, pane, item.cwd].filter((dir): dir is string => Boolean(dir)))];
}

export function useTerminalTrees() {
  const store = useSyncStore();

  function dirOf(item: HarnessRemoteTerminal) {
    return dirsOf(item)[0];
  }

  /** 该主机上各同步绑定列出的工作树（按目录去重，跳过目录已删除的）。 */
  function worktreesOf(hostId: string) {
    const seen = new Map<string, HarnessSyncWorktree>();
    for (const status of store.forHost(hostId)) {
      for (const item of status.worktrees) {
        const key = normalizePath(item.path);
        if (!item.prunable && !seen.has(key)) seen.set(key, item);
      }
    }
    return [...seen.values()];
  }

  function treeOf(item: HarnessRemoteTerminal): TerminalTree | undefined {
    const dir = dirOf(item);
    if (!dir) return undefined;
    const worktree = worktreesOf(item.hostId)
      .filter(entry => pathWithin(dir, entry.path))
      .sort((a, b) => normalizePath(b.path).length - normalizePath(a.path).length)[0];
    const label = worktree ? worktreeName(worktree) : item.workBranch ?? baseName(dir);
    return { dir, worktree, label };
  }

  /** 终端是否就在该绑定同步的工作树里；对不上工作树时看目录是否落在同步目录之内。 */
  function inSynced(tree: TerminalTree, status: HarnessSyncStatus) {
    return tree.worktree ? samePath(tree.worktree.path, syncedTreePath(status)) : pathWithin(tree.dir, status.binding.remotePath);
  }

  /** 已开成工程、同步的正是这个工作树的绑定（同步整个工作树的优先）；不含 `except` 及与它同一个本机文件夹的绑定。 */
  function projectOf(hostId: string, worktree: HarnessSyncWorktree, except?: HarnessSyncStatus) {
    const found = store.list.value.filter(entry => entry.binding.hostId === hostId
      && samePath(syncedTreePath(entry), worktree.path)
      && !(except && (entry.binding.bindingId === except.binding.bindingId || samePath(entry.binding.localDirectory, except.binding.localDirectory))));
    return found.find(entry => samePath(entry.binding.remotePath, worktree.path)) ?? found[0];
  }

  /**
   * 点终端标签时左侧工程与底部工作树跟去哪里（终端就在 `synced` 同步的地方、或对不上任何绑定时缺省）：
   * 1. 工作树已开成工程（`projectOf`）：切到那个工程，它同步的就是这个工作树；
   * 2. 工作树还没开成工程：取列得出它的绑定（当前工程的优先，其次主工程的），切到该工程并让它改为同步这个工作树；
   * 3. 不在任何列出的工作树里：取同步目录包含终端目录的绑定（最深的），切到该工程。
   */
  function followOf(tree: TerminalTree, hostId: string, synced?: HarnessSyncStatus): TerminalFollow | undefined {
    if (synced && inSynced(tree, synced)) return undefined;
    const { worktree } = tree;
    if (worktree) {
      const own = projectOf(hostId, worktree, synced);
      if (own) return { status: own };
      const listing = store.forHost(hostId).filter(entry => entry.worktrees.some(item => samePath(item.path, worktree.path)));
      const status = listing.find(entry => entry.binding.bindingId === synced?.binding.bindingId)
        ?? listing.find(entry => !entry.binding.worktreeOf)
        ?? listing[0];
      return status && { status, worktree };
    }
    const status = store.forHost(hostId)
      .filter(entry => pathWithin(tree.dir, entry.binding.remotePath))
      .sort((a, b) => normalizePath(b.binding.remotePath).length - normalizePath(a.binding.remotePath).length)[0];
    return status && { status };
  }

  return { dirOf, treeOf, inSynced, projectOf, followOf };
}

/** 点终端标签的跟随目标：切到 `status` 所属的工程；带 `worktree` 时还要让该绑定改为同步这个工作树。 */
export type TerminalFollow = { status: HarnessSyncStatus; worktree?: HarnessSyncWorktree };
