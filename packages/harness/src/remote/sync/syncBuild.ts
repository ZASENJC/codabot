import type { HarnessSyncBuildPreset, HarnessSyncStatus } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { handoff, syncErrorText } from "./syncApi";
import { normalizePath, pathWithin } from "./syncFormat";
import { useSyncStore } from "./syncStore";

const sendRetries = 8;
const sendRetryMs = 350;
const wait = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms));

/** 发给左侧 Harness 对话的构建请求（命令仍经本机审批与信任门）；镜像落在工程子目录时注明在该子目录执行。 */
export function buildRequestText(preset: HarnessSyncBuildPreset, subdirectory = "") {
  const where = subdirectory ? `本机工作区的 \`${subdirectory}\` 目录下` : "本机工作区";
  return `在${where}执行构建预设「${preset.name}」：${preset.command}，并汇报输出（失败时整理关键错误）。`;
}

// 镜像目录不在左侧当前工程之内时先切到镜像目录；切换后对话视图会重建，发送失败时短暂重试。
async function deliver(status: HarnessSyncStatus, preset: HarnessSyncBuildPreset) {
  const store = useSyncStore();
  const { hooks } = store;
  if (!hooks.send) return false;
  const workspace = store.workspaceDirectory.value;
  const inside = pathWithin(status.binding.localDirectory, workspace);
  if (!inside && (!hooks.openWorkspace || !(await hooks.openWorkspace(status.binding.localDirectory)))) return false;
  // 切到镜像目录后它就是工作区根目录；本来就在当前工程内时注明相对工程根的子目录
  const subdirectory = inside ? normalizePath(status.binding.localDirectory).slice(normalizePath(workspace).length).replace(/^\//, "") : "";
  const text = buildRequestText(preset, subdirectory);
  for (let attempt = 0; attempt < sendRetries; attempt += 1) {
    if (hooks.send(text)) return true;
    await wait(sendRetryMs);
  }
  return false;
}

/** 「同步并在本地构建」：先取入远端提交，再把构建请求发给左侧 Harness 对话。 */
export async function syncAndBuild(status: HarnessSyncStatus, preset: HarnessSyncBuildPreset) {
  const store = useSyncStore();
  const { toast, confirmDialog } = useHost();
  const { remoteChanges } = status.git;
  if (remoteChanges) {
    const confirmed = await confirmDialog.confirm(`远端有 ${remoteChanges} 处未提交的改动，不会传过来，构建用的是远端已提交的代码。`, "同步并构建", { confirmButtonText: "继续构建", cancelButtonText: "取消" }).catch(() => null);
    if (!confirmed) return;
  }
  const id = status.binding.bindingId;
  const progress = (phase: "syncing" | "sending" | "failed" | "done", message: string) => store.setRecord(store.buildProgress, id, { phase, message });
  progress("syncing", "正在取入远端提交…");
  try {
    const result = await handoff(id, { to: "local" });
    if (!result.landed) {
      progress("failed", result.message);
      return;
    }
  } catch (error) {
    progress("failed", `同步失败：${syncErrorText(error, "未能取入远端提交")}`);
    return;
  }
  progress("sending", "已同步，正在发给 Harness 对话…");
  if (await deliver(status, preset)) {
    progress("done", `已发送「${preset.name}」，在对话中查看输出`);
    toast.success("已发送给左侧 Harness 对话");
  } else {
    progress("failed", "对话正忙、输入框有未发内容或对话不可用，请稍后手动发送");
  }
}
