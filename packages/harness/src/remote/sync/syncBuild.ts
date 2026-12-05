import type { HarnessSyncBuildPreset, HarnessSyncStatus } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { handoff, syncErrorText } from "./syncApi";
import { samePath } from "./syncFormat";
import { useSyncStore } from "./syncStore";

const sendRetries = 8;
const sendRetryMs = 350;
const wait = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms));

/** 发给左侧 Harness 对话的构建请求（命令仍经本机审批与信任门）。 */
export function buildRequestText(preset: HarnessSyncBuildPreset) {
  return `在本机工作区执行构建预设「${preset.name}」：${preset.command}，并汇报输出（失败时整理关键错误）。`;
}

// 左侧工作区不是该镜像目录时先切过去；切换后对话视图会重建，发送失败时短暂重试。
async function deliver(status: HarnessSyncStatus, text: string) {
  const store = useSyncStore();
  const { hooks } = store;
  if (!hooks.send) return false;
  if (!samePath(store.workspaceDirectory.value, status.binding.localDirectory)) {
    if (!hooks.openWorkspace || !(await hooks.openWorkspace(status.binding.localDirectory))) return false;
  }
  for (let attempt = 0; attempt < sendRetries; attempt += 1) {
    if (hooks.send(text)) return true;
    await wait(sendRetryMs);
  }
  return false;
}

/** 「同步并在本地构建」：先拉齐远端并核对一致，再把构建请求发给左侧 Harness 对话。 */
export async function syncAndBuild(status: HarnessSyncStatus, preset: HarnessSyncBuildPreset) {
  const store = useSyncStore();
  const { toast } = useHost();
  const id = status.binding.bindingId;
  const progress = (phase: "syncing" | "sending" | "failed" | "done", message: string) => store.setRecord(store.buildProgress, id, { phase, message });
  progress("syncing", "正在拉齐远端最新改动并核对一致…");
  try {
    const result = await handoff(id, { to: "local" });
    store.setRecord(store.lastHandoff, id, result);
    if (result.conflicts.length) {
      progress("failed", `有 ${result.conflicts.length} 个冲突尚未处理，已停止构建。`);
      store.openDetail(id, "conflict");
      return;
    }
    if (!result.verified) {
      progress("failed", "两端未能核对一致，已停止构建；请稍后重试。");
      return;
    }
  } catch (error) {
    progress("failed", `同步失败：${syncErrorText(error, "未能拉齐远端改动")}`);
    return;
  }
  progress("sending", "已同步，正在发送给左侧 Harness 对话…");
  if (await deliver(status, buildRequestText(preset))) {
    progress("done", `已发送构建预设「${preset.name}」，请在左侧对话查看执行与输出。`);
    toast.success("已发送给左侧 Harness 对话");
  } else {
    progress("failed", "左侧对话正忙、输入框里有未发送的内容或对话不可用，请稍后在对话中手动发送构建请求。");
  }
}
