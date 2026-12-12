import { computed, nextTick, onBeforeUnmount, shallowRef, watch } from "vue";
import type { HarnessAgentState, HarnessToast } from "./host";

export type ProjectAction =
  | { kind: "select"; directory: string; file: string }
  | { kind: "newChat" | "remove"; directory: string }
  | { kind: "open"; directory: string; silent: boolean };

export type NavigationResult = "done" | "busy" | "cancelled" | "failed";

// 每页只接受一个切换。持有请求直到选中目标会话，避免确认、历史加载或外部预取期间被覆盖。
export function useProjectNavigation(
  run: (action: ProjectAction, signal: AbortSignal) => Promise<NavigationResult>,
  toast: HarnessToast,
) {
  const pending = shallowRef<ProjectAction>();
  const switchingDirectory = computed(() => Boolean(pending.value));
  const lifetime = new AbortController();
  let result: Promise<NavigationResult>;

  function navigate(action: ProjectAction): Promise<NavigationResult> {
    if (lifetime.signal.aborted || !action.directory) return Promise.resolve("cancelled");
    const active = pending.value;
    if (active) {
      if (active.kind === action.kind && active.directory === action.directory
        && (active.kind !== "open" || (action.kind === "open" && active.silent === action.silent))
        && (active.kind !== "select" || (action.kind === "select" && active.file === action.file))) return result;
      toast.info("正在打开工程或会话，请稍后重试");
      return Promise.resolve("busy");
    }
    result = Promise.resolve().then(() => lifetime.signal.aborted ? "cancelled" as const : run(action, lifetime.signal))
      .catch(error => {
        if (lifetime.signal.aborted) return "cancelled" as const;
        toast.error(error instanceof Error ? error.message : "打开工程或会话失败");
        return "failed" as const;
      })
      .finally(() => {
        if (pending.value === action) pending.value = undefined;
      });
    pending.value = action;
    return result;
  }

  onBeforeUnmount(() => {
    lifetime.abort();
    pending.value = undefined;
  });
  return { navigate, pending, switchingDirectory };
}

export async function waitForHistory(signal: AbortSignal, agentState: HarnessAgentState) {
  // 等子组件先切到新工程并发布 loading。载入失败也会结束 loading，但 initialized 仍为 false。
  await nextTick();
  if (signal.aborted) return false;
  const loading = () => agentState.loading || agentState.historyLoading;
  if (loading()) {
    await new Promise<void>(resolve => {
      const finish = () => {
        stop();
        signal.removeEventListener("abort", finish);
        resolve();
      };
      const stop = watch(loading, busy => { if (!busy) finish(); }, { flush: "post" });
      signal.addEventListener("abort", finish, { once: true });
    });
  }
  return !signal.aborted && agentState.initialized;
}
