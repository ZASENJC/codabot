import type { HarnessSyncStatus, HarnessSyncWorktree } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { dismissWorktrees, switchWorktree } from "./syncApi";
import { useSyncAction } from "./syncActions";
import { worktreeName } from "./syncFormat";
import { useSyncStore } from "./syncStore";

/** 不能切换工作树的原因（后端同样会拦，这里提前说明）；可以切换时为空串。 */
export function switchBlocked(status: HarnessSyncStatus) {
  if (status.git.localOperation) return `本机正在${status.git.localOperation}，请先完成或中止它再切换。`;
  return status.counts.conflicts ? `还有 ${status.counts.conflicts} 个冲突未解决，请先处理再切换。` : "";
}

// 工作树菜单、新工作树提示与终端标签共用：切换同步的远端工作树、忽略新工作树提示。
export function useWorktreeSwitch() {
  const { toast } = useHost();
  const store = useSyncStore();
  const { busy, run } = useSyncAction();

  /** 切换并提示结果。 */
  async function switchTo(bindingId: string, worktree: HarnessSyncWorktree) {
    const result = await run("switch", () => switchWorktree(bindingId, { path: worktree.path }), "切换工作树失败");
    if (!result) return false;
    store.apply(result.status);
    toast.success(`已切换到工作树 ${worktreeName(worktree)} · 更新 ${result.files} 个文件`);
    return true;
  }

  async function dismiss(bindingId: string, paths: string[]) {
    const status = await run("dismiss", () => dismissWorktrees(bindingId, { paths }), "忽略新工作树失败");
    if (status) store.apply(status);
  }

  return { busy, switchTo, dismiss };
}
