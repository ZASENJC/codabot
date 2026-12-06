import type { HarnessRemoteTerminal, HarnessRemoteTmuxSession } from "@coda/contracts/harnessRemote";
import { baseName, normalizePath, pathWithin, samePath } from "./syncFormat";
import { useSyncStore } from "./syncStore";

type Project = { directory: string };
export type WorktreeRailMark = { label: string; parentName: string; nested: boolean };

// 工作树工程（设计 §3.4）在界面上的归组：左栏把工作树工程排在主工程之后，终端标出所在的工作树工程。
export function useWorktreeGroups() {
  const store = useSyncStore();
  const statusOf = (directory: string) => store.worktreeProjects.value[normalizePath(directory)];

  /** 工作树工程所属的主工程：目录等于本机主工作树的优先，其次包含主工作树的工程。 */
  function parentOf<T extends Project>(directory: string, projects: readonly T[]) {
    const origin = statusOf(directory)?.binding.worktreeOf;
    if (!origin) return undefined;
    return projects.find(item => samePath(item.directory, origin.localMain))
      ?? projects.find(item => !samePath(item.directory, directory) && pathWithin(origin.localMain, item.directory));
  }

  /** 保持原有顺序（含置顶），把每个工作树工程挪到其主工程之后；主工程不在列表里的原地不动。 */
  function group<T extends Project>(projects: readonly T[]): readonly T[] {
    const children = new Map<string, T[]>();
    const nested = new Set<string>();
    for (const item of projects) {
      const parent = parentOf(item.directory, projects);
      if (!parent || nested.has(parent.directory)) continue;
      children.set(parent.directory, [...(children.get(parent.directory) ?? []), item]);
      nested.add(item.directory);
    }
    if (!nested.size) return projects;
    return projects.filter(item => !nested.has(item.directory)).flatMap(item => [item, ...(children.get(item.directory) ?? [])]);
  }

  /** 左栏标记：分支名（读不到时用目录名）、主工程名，主工程在列表里时缩进。 */
  function railMarks(projects: readonly Project[]) {
    const out: Record<string, WorktreeRailMark> = {};
    for (const item of projects) {
      const status = statusOf(item.directory);
      const origin = status?.binding.worktreeOf;
      if (!status || !origin) continue;
      out[item.directory] = { label: status.remoteHead?.branch ?? origin.name, parentName: baseName(origin.localMain), nested: Boolean(parentOf(item.directory, projects)) };
    }
    return out;
  }

  /** 终端所在的工作树工程：tmux 终端按受管会话报的远端当前目录，其余按新建时的起始目录。 */
  function terminalTree(item: HarnessRemoteTerminal, sessions: readonly HarnessRemoteTmuxSession[]) {
    const dir = sessions.find(entry => entry.terminalId === item.terminalId)?.cwd ?? item.cwd;
    if (!dir) return undefined;
    const status = store.forHost(item.hostId).find(entry => entry.binding.worktreeOf && pathWithin(dir, entry.binding.remotePath));
    const origin = status?.binding.worktreeOf;
    return status && origin ? { label: status.remoteHead?.branch ?? origin.name, remotePath: status.binding.remotePath, localDirectory: status.binding.localDirectory } : undefined;
  }

  return { parentOf, group, railMarks, terminalTree };
}
