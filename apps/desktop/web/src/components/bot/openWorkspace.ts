import axios from "axios";
import { isNavigationFailure } from "vue-router";
import router from "@/router";
import { toast } from "@/components/ui/toast";
import { pendingWorkspaceId, workbenchAvailable } from "@/lib/appMode";

// 从 Coda 对话卡片或对外 MCP 切到 Work 协作空间：经 pendingWorkspaceId 传入目标空间 ID 并跳转到 /workspace/:id。
export async function openWorkspacePage(
  target: { workspaceId: string },
  options?: { signal?: AbortSignal; throwOnError?: boolean },
) {
  if (!workbenchAvailable.value) {
    const message = "Coda for Work 已关闭或尚未下载，可在「设置 → 模块」中开启或下载";
    if (options?.throwOnError) throw new Error(message);
    toast.warning(message);
    return false;
  }
  const id = target.workspaceId.trim();
  if (!id) {
    const message = "缺少协作空间 ID";
    if (options?.throwOnError) throw new Error(message);
    toast.warning(message);
    return false;
  }
  try {
    options?.signal?.throwIfAborted();
    pendingWorkspaceId.value = id;
    const destination = `/workspace/${encodeURIComponent(id)}`;
    if (router.currentRoute.value.path !== destination) {
      const failure = await router.push(destination);
      if (isNavigationFailure(failure)) {
        if (pendingWorkspaceId.value === id) pendingWorkspaceId.value = undefined;
        if (options?.throwOnError) throw new Error("打开协作空间被取消");
        return false;
      }
    }
    return true;
  } catch (error) {
    if (pendingWorkspaceId.value === id) pendingWorkspaceId.value = undefined;
    if (options?.throwOnError) throw error;
    toast.error(axios.isAxiosError<{ message?: string }>(error)
      ? error.response?.data?.message || "无法打开协作空间，请重试"
      : error instanceof Error ? error.message : "无法打开协作空间，请重试");
    return false;
  }
}
