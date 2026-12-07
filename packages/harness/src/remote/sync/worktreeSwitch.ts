import type { HarnessSyncStatus, HarnessSyncWorktree } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { dismissWorktrees, switchWorktree } from "./syncApi";
import { useSyncAction } from "./syncActions";
import { worktreeName } from "./syncFormat";
import { useSyncStore } from "./syncStore";

/**
 * 不能切换工作树的原因（后端同样会拦，这里提前说明）：还有本机改动未推回、冲突或待审改动；可以切换时为空串。
 * 当前工作树已被删除时没有地方可推，后端不拦，这里也不拦。
 */
export function switchBlocked(status: HarnessSyncStatus) {
  if (!status.worktrees.some(item => item.current)) return "";
  const { counts, binding } = status;
  const parts: string[] = [];
  if (counts.pendingPush && binding.delivery !== "live") parts.push(`${counts.pendingPush} 个本机改动未推回远端`);
  if (counts.conflicts) parts.push(`${counts.conflicts} 个冲突未解决`);
  if (counts.pendingReview) parts.push(`${counts.pendingReview} 个待审改动`);
  return parts.length ? `还有 ${parts.join("、")}，请先处理再切换。` : "";
}

// 工作树菜单、新工作树提示与终端标签共用：切换同步的远端工作树、忽略新工作树提示。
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
