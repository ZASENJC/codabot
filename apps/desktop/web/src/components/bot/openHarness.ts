import axios from "axios";
import { isNavigationFailure } from "vue-router";
import router from "@/router";
import { toast } from "@/components/ui/toast";
import { useWorkspaceStore } from "@/stores/workspace";
import { generalSettings } from "@/stores/settings";
import { acquireLease } from "@/lib/projectLease";
import { harnessSession, workbenchAvailable } from "@/lib/appMode";
import { hostCapabilities } from "@/lib/host";
import { enterMode, workspaceInBackground } from "@/lib/modeRoute";
import { callWindow, focusWindow } from "@/lib/windowBus";
import { inWindow } from "@/lib/windowHandoff";

const workSettingsPath = hostCapabilities.modules ? "设置 → 模块 → Coda for Work 设置" : "设置 → 通用 → Coda for Work";

// 从 Coda 切到 Work：按首页同样的规则打开工程（单端占用由用户决定），再交给工程的 Agent 面板打开会话。
export async function openHarness(target: { directory: string; sessionFile?: string }) {
  if (!workbenchAvailable.value) {
    toast.warning("工作台已关闭或尚未下载，可在「设置 → 模块」中开启或下载");
    return;
  }
  if (!generalSettings.value.workCanvasVisible) {
    toast.warning(`画布显示已关闭，可在「${workSettingsPath}」中开启`);
    return;
  }
  const workspaceStore = useWorkspaceStore();
  try {
    // Work 在独立窗口里（docs/moduleSplitDesign.md MS3）：交给窗口打开工程（领取占用用窗口自己的客户端身份）与会话，并把它带到前台。
    if (inWindow("work")) {
      // 先带到前台：占用被别的客户端持有时，接管确认弹在 Work 窗口里。
      await focusWindow("work").catch(() => {});
      await callWindow("work", "workbench.openProject", { directory: target.directory, sessionFile: target.sessionFile });
      return;
    }
    // 后台留着工作台时先回到它，之后切换工程由它的离开守卫保存并释放占用。
    if (workspaceInBackground.value && isNavigationFailure(await enterMode("work"))) return;
    if (workspaceStore.project?.directory !== target.directory || router.currentRoute.value.path !== "/workbench") {
      // 先离开当前工作区，由其离开守卫保存并释放占用；未取得目标工程的占用时不再回到原工作区编辑。
      if (router.currentRoute.value.path === "/workbench" && isNavigationFailure(await router.push("/work"))) return;
      const opened = await workspaceStore.openProject(target.directory);
      if (!await acquireLease(opened.project.directory)) return;
      await router.push("/workbench");
    }
    const directory = workspaceStore.project?.directory;
    if (target.sessionFile && directory) harnessSession.value = { directory, file: target.sessionFile };
  } catch (error) {
    toast.error(axios.isAxiosError<{ message?: string }>(error)
      ? error.response?.data?.message || "无法打开项目，请重试"
      : error instanceof Error ? error.message : "无法打开项目，请重试");
  }
}
