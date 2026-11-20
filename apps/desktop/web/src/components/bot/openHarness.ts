import axios from "axios";
import { ElMessage } from "element-plus";
import { isNavigationFailure } from "vue-router";
import router from "@/router";
import { useWorkspaceStore } from "@/stores/workspace";
import { acquireLease } from "@/lib/projectLease";
import { harnessSession, workbenchAvailable } from "@/lib/appMode";
import { enterMode, workspaceInBackground } from "@/lib/modeRoute";

// 从 Coda 切到 Work：按首页同样的规则打开工程（单端占用由用户决定），再交给工程的 Agent 面板打开会话。
export async function openHarness(target: { directory: string; sessionFile?: string }) {
  if (!workbenchAvailable.value) {
    ElMessage.warning("工作台已关闭或尚未下载，可在「设置 → 独立模块」中开启或下载");
    return;
  }
  const workspaceStore = useWorkspaceStore();
  try {
    // 后台留着工作台时先回到它，之后切换工程由它的离开守卫保存并释放占用。
    if (workspaceInBackground.value && isNavigationFailure(await enterMode("harness"))) return;
    if (workspaceStore.project?.directory !== target.directory || router.currentRoute.value.path !== "/workspace") {
      // 先离开当前工作区，由其离开守卫保存并释放占用；未取得目标工程的占用时不再回到原工作区编辑。
      if (router.currentRoute.value.path === "/workspace" && isNavigationFailure(await router.push("/home"))) return;
      const opened = await workspaceStore.openProject(target.directory);
      if (!await acquireLease(opened.project.directory)) return;
      await router.push("/workspace");
    }
    const directory = workspaceStore.project?.directory;
    if (target.sessionFile && directory) harnessSession.value = { directory, file: target.sessionFile };
  } catch (error) {
    ElMessage.error(axios.isAxiosError<{ message?: string }>(error)
      ? error.response?.data?.message || "无法打开项目，请重试"
      : error instanceof Error ? error.message : "无法打开项目，请重试");
  }
}
