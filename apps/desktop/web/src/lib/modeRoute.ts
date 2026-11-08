import { computed, ref } from "vue";
import { loadRouteLocation } from "vue-router";
import router from "@/router";
import { workRoute, type AppMode } from "@/lib/appMode";
import { hostCapabilities } from "@/lib/host";
import { currentWorkspaceControl, waitForControlValue } from "@/lib/mcpControl";
import { acquireLease, releaseLease } from "@/lib/projectLease";
import { useWorkspaceStore } from "@/stores/workspace";

export const onCoda = computed(() => router.currentRoute.value.path === "/coda");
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

// 取得目标工程的工作台：Work 正开着它就直接用；没开工程，或开着的是 Coda 自己打开的工程，就在后台打开；主人正在编辑别的工程时拒绝。
async function workbenchFor(directory: string, signal: AbortSignal) {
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
