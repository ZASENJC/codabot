import type { HarnessSyncWorktreeProjectRequest } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { openWorktreeProject } from "./syncApi";
import { useSyncAction } from "./syncActions";
import { baseName } from "./syncFormat";
import { useSyncStore } from "./syncStore";

// 工作树菜单与新工作树提示共用：新建或打开工作树工程（设计 §3.4），建好后把左侧工作区切过去。
export function useWorktreeProject() {
  const { toast } = useHost();
  const store = useSyncStore();
  const { busy, run } = useSyncAction();

  /** 切到已有的工程；`terminal` 为真时随后在该主机新开终端（起始目录随新工程的绑定）。 */
  async function enter(localDirectory: string, hostId: string, terminal = false) {
    const switched = (await store.hooks.openWorkspace?.(localDirectory)) ?? false;
    if (switched && terminal) store.terminalRequest.value = { hostId, directory: localDirectory };
    return switched;
  }

  /** 新建（`branch`）或打开已有（`path`）工作树工程并切换过去，首轮同步在后台进行。 */
  async function open(bindingId: string, request: HarnessSyncWorktreeProjectRequest, terminal: boolean) {
    const result = await run("project", () => openWorktreeProject(bindingId, request), "建立工作树工程失败");
    if (!result) return undefined;
    store.apply(result.status);
    const name = result.branch ?? baseName(result.remotePath);
    const switched = await enter(result.localDirectory, result.status.binding.hostId, terminal);
    const text = `已建立工作树工程 ${name}${result.createdBranch ? "（新分支）" : ""} · ${result.git.message}`;
    if (!switched) toast.warning(`${text}；左侧工程未能切换，可稍后在工程列表打开 ${baseName(result.localDirectory)}`);
    else if (result.git.outcome === "detached") toast.warning(text);
    else toast.success(text);
    return result;
  }

  return { busy, enter, open };
}
