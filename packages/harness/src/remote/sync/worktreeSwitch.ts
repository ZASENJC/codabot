import type { HarnessSyncWorktree } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { dismissWorktrees, switchWorktree } from "./syncApi";
import { useSyncAction } from "./syncActions";
import { worktreeName } from "./syncFormat";
import { useSyncStore } from "./syncStore";

// 工作树菜单与新工作树提示共用：切换同步的远端工作树、忽略新工作树提示。
export function useWorktreeSwitch() {
  const { toast } = useHost();
  const store = useSyncStore();
  const { busy, run } = useSyncAction();

  /** 切换并提示结果：文件落地数量与本机 git 的跟随情况合成一条提示；git 没能跟到同名分支时用警告。 */
  async function switchTo(bindingId: string, worktree: HarnessSyncWorktree) {
    const result = await run("switch", () => switchWorktree(bindingId, { path: worktree.path }), "切换工作树失败");
    if (!result) return false;
    store.apply(result.status);
    const files = [`拉取 ${result.pulled} 个文件`];
    if (result.deleted) files.push(`${result.deleted} 个移入回收目录`);
    const text = `已切换到工作树 ${worktreeName(worktree)} · ${files.join("，")} · ${result.git.message}`;
    if (result.git.outcome === "branch") toast.success(text);
    else toast.warning(text);
    return true;
  }

  async function dismiss(bindingId: string, paths: string[]) {
    const status = await run("dismiss", () => dismissWorktrees(bindingId, { paths }), "忽略新工作树失败");
    if (status) store.apply(status);
  }

  return { busy, switchTo, dismiss };
}
