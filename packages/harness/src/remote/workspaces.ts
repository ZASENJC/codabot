import type { HarnessRemoteHost, HarnessSyncStatus, HarnessSyncWorktree } from "@coda/contracts/harnessRemote";
import { baseName, normalizePath, samePath, worktreeName } from "./sync/syncFormat";
import { syncedTreePath } from "./terminalTree";

/** 新建终端可选的远端工作区：绑定列出的工作树、没有 Git 的同步目录、用过的文件夹与主机默认目录。 */
export type RemoteWorkspace = { path: string; name: string; meta: string; kind: "tree" | "folder" | "home" };
/** 可以新建工作树的远端仓库；`status` 是用来新建的绑定，`base` 是新分支的起点。 */
export type RemoteRepo = { key: string; name: string; base: string; status: HarnessSyncStatus };

export const isRepo = (status: HarnessSyncStatus) => status.worktrees.length > 0 || Boolean(status.binding.repoRoot);
const mainPathOf = (status: HarnessSyncStatus) => status.worktrees.find(item => item.main)?.path ?? status.binding.repoRoot ?? status.binding.remotePath;

export function workspacesOf(host: HarnessRemoteHost, bindings: readonly HarnessSyncStatus[], recent: readonly string[]): RemoteWorkspace[] {
  const out = new Map<string, RemoteWorkspace>();
  const add = (item: RemoteWorkspace) => {
    const key = normalizePath(item.path);
    if (!out.has(key)) out.set(key, item);
  };
  const tree = (path: string, item: HarnessSyncWorktree, status: HarnessSyncStatus) => add({ path, name: worktreeName(item), meta: baseName(mainPathOf(status)), kind: "tree" });
  // 先放各绑定正在同步的目录（可能是工作树的子目录），再补其余工作树
  for (const status of bindings) {
    const current = status.worktrees.find(item => item.current);
    if (current) tree(status.binding.remotePath, current, status);
    else add({ path: status.binding.remotePath, name: status.remoteHead?.branch ?? baseName(status.binding.remotePath), meta: status.remoteHead ? baseName(mainPathOf(status)) : "", kind: isRepo(status) ? "tree" : "folder" });
  }
  for (const status of bindings) {
    for (const item of status.worktrees) {
      if (!item.prunable && !bindings.some(entry => samePath(syncedTreePath(entry), item.path))) tree(item.path, item, status);
    }
  }
  // 同一仓库的工作树排在一起，仓库按首次出现的先后
  const repoOrder = [...new Set([...out.values()].map(item => item.meta))];
  const grouped = [...out.entries()].sort(([, a], [, b]) => repoOrder.indexOf(a.meta) - repoOrder.indexOf(b.meta));
  out.clear();
  for (const [key, item] of grouped) out.set(key, item);
  for (const path of recent) add({ path, name: baseName(path), meta: "", kind: "folder" });
  const home = host.defaultRemoteDir || "~";
  add({ path: home, name: home === "~" ? "家目录" : baseName(home), meta: home === "~" ? "" : "默认", kind: "home" });
  return [...out.values()];
}

/** 每个仓库取一条绑定：`preferred` 在前，其次主工程的。 */
export function reposOf(bindings: readonly HarnessSyncStatus[], preferred?: string): RemoteRepo[] {
  const rank = (status: HarnessSyncStatus) => (status.binding.bindingId === preferred ? 0 : status.binding.worktreeOf ? 2 : 1);
  const out = new Map<string, RemoteRepo>();
  for (const status of bindings.filter(isRepo).sort((a, b) => rank(a) - rank(b))) {
    const main = mainPathOf(status);
    const key = normalizePath(main);
    const current = status.worktrees.find(item => item.current);
    if (!out.has(key)) out.set(key, { key, name: baseName(main), base: current?.branch ?? status.remoteHead?.branch ?? "当前提交", status });
  }
  return [...out.values()];
}

// 用户选过的文件夹按主机记在本机，之后直接出现在列表里。
const storageKey = (hostId: string) => `coda.harness.recentDirs:${hostId}`;
const maxRecent = 5;

export function recentDirs(hostId: string): string[] {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(storageKey(hostId)) ?? "[]");
    return Array.isArray(parsed) ? parsed.filter((item): item is string => typeof item === "string").slice(0, maxRecent) : [];
  } catch {
    return [];
  }
}

export function rememberDir(hostId: string, path: string) {
  const next = [path, ...recentDirs(hostId).filter(item => !samePath(item, path))].slice(0, maxRecent);
  try {
    localStorage.setItem(storageKey(hostId), JSON.stringify(next));
  } catch {
    // 存不下只影响下次的列表
  }
  return next;
}
