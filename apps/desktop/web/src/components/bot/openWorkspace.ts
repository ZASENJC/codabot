import axios from "axios";
import { isNavigationFailure } from "vue-router";
import router from "@/router";
import { forwardsElsewhere } from "@/lib/windowHandoff";
import { toast } from "@/components/ui/toast";
import { pendingWorkspaceId, workbenchAvailable } from "@/lib/appMode";
import { hostCapabilities } from "@/lib/host";
import { generalSettings } from "@/stores/settings";

const workSettingsPath = hostCapabilities.modules ? "设置 → 模块 → Coda for Work 设置" : "设置 → 通用 → Coda for Work";

// 从 Coda 对话卡片或对外 MCP 切到 Work 协作空间：经 pendingWorkspaceId 传入目标空间 ID 并跳转到 /workspace/:id。
export async function openWorkspacePage(
  target: { workspaceId: string; docId?: string; section?: string },
  options?: { signal?: AbortSignal; throwOnError?: boolean },
) {
  if (!workbenchAvailable.value) {
    const message = "Coda for Work 已关闭或尚未下载，可在「设置 → 模块」中开启或下载";
    if (options?.throwOnError) throw new Error(message);
    toast.warning(message);
    return false;
  }
  if (!generalSettings.value.workCollabVisible) {
    const message = `协作空间显示已关闭，可在「${workSettingsPath}」中开启`;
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
    const path = `/workspace/${encodeURIComponent(id)}`;
    const query: Record<string, string> = {};
    if (typeof target.section === "string" && target.section.trim()) query.section = target.section.trim();
    if (typeof target.docId === "string" && target.docId.trim()) query.docId = target.docId.trim();
    const hasQuery = Object.keys(query).length > 0;
    if (router.currentRoute.value.path !== path || hasQuery) {
      const failure = await router.push(hasQuery ? { path, query } : path);
      // Work 在独立窗口里时导航转交给那个窗口（交接数据随之带走），本窗口的导航被中止不算失败。
      if (isNavigationFailure(failure) && !forwardsElsewhere(path)) {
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
