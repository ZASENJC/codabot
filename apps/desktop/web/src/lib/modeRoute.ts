import { computed, ref, watch } from "vue";
import { isNavigationFailure, loadRouteLocation } from "vue-router";
import { toast } from "@/components/ui/toast";
import router from "@/router";
import { modeChosen, workbenchAvailable, workRoute, type AppMode } from "@/lib/appMode";
import { saveSettings } from "@/stores/settings";
import { deleteWorkbench, workbenchInstalled } from "@/lib/workbenchState";
import { hostCapabilities } from "@/lib/host";
import { currentWorkspaceControl, waitForControlValue } from "@/lib/mcpControl";
import { acquireLease, releaseLease } from "@/lib/projectLease";
import { useWorkspaceStore } from "@/stores/workspace";

export const onCoda = computed(() => router.currentRoute.value.path === "/coda");
// 首次分屏选模式只在页面启动时已有可用的工作台时出现；启动后才下载或开启的，主人用左下角按钮切换，不在 Coda 上突然弹出分屏。
const chooserOffered = ref<boolean>();
router.afterEach(() => { chooserOffered.value ??= workbenchAvailable.value; });
// 分屏期间工作台被关闭或删除时，分屏随之退出，只留 Coda。
export const modeChoosing = computed(() => router.currentRoute.value.path !== "/" && !modeChosen.value && chooserOffered.value === true && workbenchAvailable.value);
// 在 Coda 时，Work 最后停在工作台则工作台留在后台（隐藏但保留布局），Work 的 Agent 与 Coda 的工作台调用都在这里执行。
export const workspaceInBackground = computed(() => onCoda.value && hostCapabilities.agent && workRoute.value?.path === "/workspace");
// Coda 自己在后台打开的工程；主人在 Work 里打开它之后就归主人。
const codaProject = ref<string>();
router.afterEach((to, _from, failure) => { if (!failure && to.path === "/workspace") codaProject.value = undefined; });
// 从 Coda 直接去 Work 的其他页面时后台工作区随之关闭：先保存并释放占用；保存失败时回到工作区，由它的离开守卫处理。
router.beforeEach(async (to, from) => {
  if (from.path !== "/coda" || !hostCapabilities.agent || workRoute.value?.path !== "/workspace" || to.path === "/workspace" || to.path === "/coda") return;
  try { await currentWorkspaceControl()?.flushSave(); } catch { return "/workspace"; }
  await releaseLease();
});

// 切换模式：去 Coda，或回到 Work 最后停留的页面。
export function enterMode(mode: AppMode) {
  return router.push(mode === "bot" ? "/coda" : workRoute.value?.fullPath ?? "/home");
}

// 工作台在后台失去占用等情况下关闭它，主人留在 Coda；在 Work 里时照常回到首页。
export function leaveWorkspace() {
  if (!onCoda.value) return router.replace("/home");
  workRoute.value = undefined;
  codaProject.value = undefined;
  useWorkspaceStore().setEditing(false);
}

// 关闭工作台前离开 Work：前台工作台按它的离开守卫保存并释放占用（主人可在确认里取消），再回到 Coda；
// 后台工作台先保存再释放占用后关闭，保存失败原样抛出。返回 false 表示主人留在了 Work。
export async function leaveWork() {
  // 首次导航前（设置刚加载）不导航，由路由守卫直接进入 Coda。
  if (router.currentRoute.value.path === "/") return true;
  if (router.currentRoute.value.path === "/workspace" && isNavigationFailure(await router.push("/home"))) return false;
  if (router.currentRoute.value.path !== "/coda" && isNavigationFailure(await router.push("/coda"))) return false;
  if (workspaceInBackground.value) {
    await currentWorkspaceControl()?.flushSave();
    await releaseLease();
    leaveWorkspace();
  }
  return true;
}

// 设置里的工作台开关。关闭时先离开 Work，离开成功后才保存；保存失败原样抛出。
export async function setWorkbenchEnabled(enabled: boolean) {
  if (!enabled && !await leaveWork()) return false;
  await saveSettings(current => {
    const raw = current.workbench;
    const workbench = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
    return { workbench: { ...workbench, enabled } };
  });
  return true;
}

// Work 界面不可用（关闭或删除）后从前台工作台回到 Coda 时不留在后台：离开守卫已保存并释放占用，这里关掉它。
// Coda 自己在后台打开的工作台不经过这里，照常留在后台。
router.afterEach((to, from, failure) => {
  if (!failure && from.path === "/workspace" && to.path === "/coda" && !workbenchAvailable.value && workRoute.value?.path === "/workspace") leaveWorkspace();
});

// 开关在其他页面或设备上被关闭、或工作台被删除时，本页同样离开 Work；离开失败时留在原处，之后的导航都只能回到 Coda。
watch(workbenchAvailable, enabled => {
  if (!enabled) void leaveWork().catch(error => toast.error(error instanceof Error ? `工作台未能关闭：${error.message}` : "工作台未能关闭，请重试"));
});

// 删除本机下载的工作台：与关闭相同，先离开 Work，离开成功后才删除；删除失败原样抛出。
export async function removeWorkbench() {
  if (!await leaveWork()) return false;
  await deleteWorkbench();
  return true;
}

// 取得目标工程的工作台：Work 正开着它就直接用；没开工程，或开着的是 Coda 自己打开的工程，就在后台打开；主人正在编辑别的工程时拒绝。
async function workbenchFor(directory: string, signal: AbortSignal) {
  // 开关只管 Work 界面，关闭后 Coda 仍在后台用已下载的工作台；服务端在未下载或已删除时不提供工具，这里拦下删除前已开始的回合。
  if (!workbenchInstalled.value) throw new Error("工作台尚未下载或已删除，请主人在「设置 → 独立模块」下载后再操作");
  const workspaceStore = useWorkspaceStore();
  const current = workspaceStore.project?.directory;
  const mounted = router.currentRoute.value.path === "/workspace" || workspaceInBackground.value;
  if (!mounted || current !== directory) {
    if (mounted && router.currentRoute.value.path === "/workspace") throw new Error("主人正在 Work 里编辑另一个工程，请主人先关闭它再操作这个工程");
    if (mounted && codaProject.value !== current) throw new Error("Work 里还开着主人编辑的另一个工程，请主人先在 Work 里关闭它再操作这个工程");
    if (!onCoda.value) throw new Error("主人已离开 Coda，请回到 Coda 后再操作工作台");
    if (mounted) {
      await currentWorkspaceControl()?.flushSave();
      await releaseLease();
    }
    try {
      signal.throwIfAborted();
      // 其他客户端正在编辑时不替主人接管，原样报错。
      await acquireLease(directory, false);
      try {
        const opened = await workspaceStore.openProject(directory, directory, signal);
        codaProject.value = opened.project.directory;
        workRoute.value = await loadRouteLocation(router.resolve("/workspace"));
      } catch (error) {
        await releaseLease();
        throw error;
      }
    } catch (error) {
      // 原工程的占用已经释放，不能把它留在后台继续编辑；关掉后台工作台，下次需要时重新打开并领取占用。
      if (mounted) leaveWorkspace();
      throw error;
    }
  }
  return waitForControlValue(() => {
    const control = currentWorkspaceControl();
    return control?.getState().directory === directory ? control : undefined;
  }, signal);
}

// 执行 Coda 本轮对话发来的工作台调用；工作区切换或页面关闭时停止。
export async function runWorkbenchCall(request: { directory: string; name: string; args: Record<string, unknown> }, signal: AbortSignal) {
  const control = await workbenchFor(request.directory, signal);
  return control.call({ type: "call", callId: crypto.randomUUID(), name: request.name, args: request.args, directory: request.directory }, signal);
}
