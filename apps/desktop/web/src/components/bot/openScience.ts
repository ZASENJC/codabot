import axios from "axios";
import { isNavigationFailure } from "vue-router";
import router from "@/router";
import { toast } from "@/components/ui/toast";
import { pendingScienceDirectory, scienceAvailable } from "@/lib/appMode";
import { forwardsElsewhere } from "@/lib/windowHandoff";

// 从 Coda 或对外 MCP 切到 Science：经 pendingScienceDirectory 传入目标论文工作区目录，由 scienceApp.vue 打开并领取占用。
export async function openScience(
  target: { directory: string },
  options?: { signal?: AbortSignal; throwOnError?: boolean },
) {
  if (!scienceAvailable.value) {
    const message = "Coda for Science 已关闭或尚未下载，可在「设置 → 模块」中开启或下载";
    if (options?.throwOnError) throw new Error(message);
    toast.warning(message);
    return false;
  }
  try {
    options?.signal?.throwIfAborted();
    pendingScienceDirectory.value = target.directory;
    if (router.currentRoute.value.path !== "/science") {
      const failure = await router.push("/science");
      // Science 在独立窗口里时导航转交给那个窗口（交接数据随之带走），本窗口的导航被中止不算失败。
      if (isNavigationFailure(failure) && !forwardsElsewhere("/science")) {
        if (pendingScienceDirectory.value === target.directory) pendingScienceDirectory.value = undefined;
        if (options?.throwOnError) throw new Error("打开 Coda for Science 被取消");
        return false;
      }
    }
    return true;
  } catch (error) {
    if (pendingScienceDirectory.value === target.directory) pendingScienceDirectory.value = undefined;
    if (options?.throwOnError) throw error;
    toast.error(axios.isAxiosError<{ message?: string }>(error)
      ? error.response?.data?.message || "无法打开论文工作区，请重试"
      : error instanceof Error ? error.message : "无法打开论文工作区，请重试");
    return false;
  }
}
