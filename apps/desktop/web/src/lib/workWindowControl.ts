import { watch } from "vue";
import type { WorkbenchControlCall } from "@coda/workbench";
import router from "@/router";
import { currentWorkspaceControl, waitForControlValue } from "@/lib/mcpControl";
import { acquireLease, releaseLease } from "@/lib/projectLease";
import { useWorkspaceStore } from "@/stores/workspace";
import { generalSettings } from "@/stores/settings";
import { handleWindowCall, onWindowMessage, postWindowMessage } from "@/lib/windowBus";

// Work 独立窗口一侧的工作台控制（docs/moduleSplitDesign.md MS3）：把本窗口挂着的工作台状态推给主窗口，
// 并执行主窗口 Coda / MCP 发来的工作台调用、打开工程。只在 window=work 的独立窗口里由 lib/moduleWindows.ts 载入。

watch(() => {
  const control = currentWorkspaceControl();
  return control ? JSON.stringify(control.getState()) : "";
}, state => {
  void postWindowMessage("main", { type: "workControl.state", state: state ? JSON.parse(state) : null }).catch(() => {});
}, { immediate: true, flush: "post" });

handleWindowCall("workControl.call", (args, signal) => {
  const control = currentWorkspaceControl();
  if (!control) throw new Error("请先打开工作区");
  return control.call(args.request as WorkbenchControlCall, signal);
});
handleWindowCall("workControl.flushSave", async () => {
  await currentWorkspaceControl()?.flushSave();
  return true;
});
onWindowMessage("workControl.stopAgents", () => currentWorkspaceControl()?.stopAgents?.());

function controlFor(directory: string, signal: AbortSignal) {
  return waitForControlValue(() => {
    const control = currentWorkspaceControl();
    return control?.getState().directory === directory ? control : undefined;
  }, signal);
}

// 在本窗口打开工程并进入画布工作台：先离开当前画布（由离开守卫保存并释放占用），再领取目标工程的占用。
async function openHere(directory: string, signal: AbortSignal, ask: boolean) {
  if (!generalSettings.value.workCanvasVisible) throw new Error("画布显示已关闭，请在设置中开启后再打开工程");
  const store = useWorkspaceStore();
  if (store.project?.directory === directory && router.currentRoute.value.path === "/workbench") return controlFor(directory, signal);
  if (router.currentRoute.value.path === "/workbench" && (await router.push("/work").then(failure => Boolean(failure)))) {
    throw new Error("Work 窗口里的工程没有关闭，请主人先处理后再试");
  }
  signal.throwIfAborted();
  // 其他客户端正在编辑时：ask=false 不替主人接管，原样报错。
  if (!(await acquireLease(directory, ask))) throw new Error("没有取得这个工程的占用");
  try {
    await store.openProject(directory, directory, signal);
    signal.throwIfAborted();
    if (await router.push("/workbench")) throw new Error("工作区打开已取消");
  } catch (error) {
    await releaseLease();
    throw error;
  }
  return controlFor(directory, signal);
}

handleWindowCall("workbench.openProject", async (args, signal) => {
  const directory = typeof args.directory === "string" ? args.directory : "";
  if (!directory.trim()) throw new Error("缺少工作目录");
  await openHere(directory, signal, true);
  return true;
});

// Coda 本轮对话发来的工作台调用：本窗口正开着目标工程就直接执行；主人正在画布里编辑别的工程时拒绝；否则在本窗口打开它。
handleWindowCall("workbench.run", async (args, signal) => {
  const request = args.request as { directory: string; name: string; args: Record<string, unknown> } | undefined;
  if (!request?.directory) throw new Error("缺少工作目录");
  const current = currentWorkspaceControl();
  let control = current?.getState().directory === request.directory ? current : undefined;
  if (!control) {
    if (current && router.currentRoute.value.path === "/workbench") throw new Error("主人正在 Work 窗口里编辑另一个工程，请主人先关闭它再操作这个工程");
    control = await openHere(request.directory, signal, false);
  }
  return control.call({ type: "call", callId: crypto.randomUUID(), name: request.name, args: request.args, directory: request.directory }, signal);
});
