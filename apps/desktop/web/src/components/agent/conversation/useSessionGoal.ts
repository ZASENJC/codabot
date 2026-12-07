import axios from "axios";
import { computed, ref, watch, type ComputedRef, type Ref } from "vue";
import { toast } from "@/components/ui/toast";
import { isWeb } from "@/lib/host";
import { mobileConnection } from "@/lib/mobile";
import { isMobile, isRemoteConnection } from "@/lib/platform";
import { clientId, confirmLeaseLost } from "@/lib/projectLease";
import {
  clampGoalRounds,
  isGoalTerminal,
  isSessionGoalPreviewEnabled,
  maxGoalObjectiveChars,
  minGoalObjectiveChars,
} from "@/components/bot/goalDisplay";
import { useAgentScope } from "../scope";
import type { AgentConversation, SessionGoalSnapshot } from "../types";

export type GoalTurnRequest =
  | { action: "start"; maxGoalRounds: number }
  | { action: "resume"; goalId: string; revision: number; maxGoalRounds?: number };

const goalSyncRetryDelaysMs = [120, 200, 350, 500] as const;

function sleepWithAbort(ms: number, signal: AbortSignal): Promise<boolean> {
  if (signal.aborted) return Promise.resolve(false);
  return new Promise<boolean>(resolve => {
    const onAbort = () => {
      clearTimeout(timer);
      resolve(false);
    };
    const timer = setTimeout(() => {
      signal.removeEventListener("abort", onAbort);
      resolve(!signal.aborted);
    }, ms);
    signal.addEventListener("abort", onAbort, { once: true });
  });
}

export interface SessionGoalDeps {
  initialSession: () => AgentConversation | null;
  directory: string | undefined;
  activeSessionFile: () => string | undefined;
  busy: Ref<boolean>;
  remoteRunning: Ref<boolean>;
  locked: ComputedRef<boolean>;
  editingId: Ref<string | undefined>;
  hasDirectTarget: ComputedRef<boolean>;
  hasSelectedModel: ComputedRef<boolean>;
  readDraftPrompt: () => string | undefined;
  onStartOrResume: (goalRequest: GoalTurnRequest) => void;
  onSettled: () => void;
}

export default function useSessionGoal(deps: SessionGoalDeps) {
  const scope = useAgentScope();
  const sessionGoal = ref<SessionGoalSnapshot | null>(deps.initialSession()?.goal ?? null);
  // 仅展示当前分支未终结目标或本次打开期间刚进入终态的目标；历史会话已终结目标不主动打扰。
  const recentTerminalGoalId = ref<string>();
  const dismissedTerminalGoalId = ref<string>();
  const cancellingGoal = ref(false);
  const goalMode = ref(false);
  const goalConfirmVisible = ref(false);
  const goalConfirmObjective = ref("");

  let unmounted = false;
  let goalSyncController: AbortController | undefined;
  let goalSyncWaitingNotRunning = false;

  const sessionGoalEligible = computed(() =>
    isSessionGoalPreviewEnabled()
    && !isWeb
    && (!isMobile || mobileConnection.value.kind === "relay")
    && (!isRemoteConnection || mobileConnection.value.kind === "relay")
    && (
      (scope.kind === "bot" && !scope.group?.())
      || (scope.kind === "project" && !deps.initialSession()?.parentFile)
    ),
  );
  const hasActiveGoal = computed(() => Boolean(sessionGoal.value && !isGoalTerminal(sessionGoal.value)));
  const showGoalToggle = computed(() => sessionGoalEligible.value && !hasActiveGoal.value);
  const visibleSessionGoal = computed<SessionGoalSnapshot | null>(() => {
    if (!sessionGoalEligible.value) return null;
    const goal = sessionGoal.value;
    if (!goal) return null;
    if (!isGoalTerminal(goal)) return goal;
    if (recentTerminalGoalId.value === goal.goalId && dismissedTerminalGoalId.value !== goal.goalId) return goal;
    return null;
  });

  function updateSessionGoal(next: SessionGoalSnapshot | null, markRecentTerminal = false) {
    if (!next) {
      sessionGoal.value = null;
      return;
    }
    if (!isGoalTerminal(next)) {
      if (dismissedTerminalGoalId.value === next.goalId) dismissedTerminalGoalId.value = undefined;
    } else if (markRecentTerminal) {
      recentTerminalGoalId.value = next.goalId;
      if (dismissedTerminalGoalId.value === next.goalId) dismissedTerminalGoalId.value = undefined;
    }
    sessionGoal.value = next;
  }

  function applyRefreshGoal(nextGoal: SessionGoalSnapshot | null) {
    const justTerminated = Boolean(
      sessionGoal.value
      && !isGoalTerminal(sessionGoal.value)
      && nextGoal
      && isGoalTerminal(nextGoal)
      && nextGoal.goalId === sessionGoal.value.goalId,
    );
    updateSessionGoal(nextGoal, justTerminated);
  }

  function dismissSessionGoal() {
    if (sessionGoal.value) dismissedTerminalGoalId.value = sessionGoal.value.goalId;
  }

  function abortGoalSync() {
    goalSyncController?.abort();
    goalSyncController = undefined;
    goalSyncWaitingNotRunning = false;
  }

  // Work / Harness 顶层会话不会在 settled 时重拉完整会话，停止、冲突或异常断流后单独同步目标快照。
  async function syncSessionGoal(waitForNotRunning = false) {
    const sessionFile = deps.activeSessionFile();
    if (unmounted || scope.kind !== "project" || !sessionGoalEligible.value || !deps.directory || !sessionFile) return;
    if (goalSyncController && !goalSyncController.signal.aborted && (!waitForNotRunning || goalSyncWaitingNotRunning)) {
      return;
    }
    goalSyncController?.abort();
    const syncController = new AbortController();
    goalSyncController = syncController;
    goalSyncWaitingNotRunning = waitForNotRunning;
    const maxAttempts = waitForNotRunning ? goalSyncRetryDelaysMs.length + 1 : 1;
    try {
      for (let attempt = 0; attempt < maxAttempts; attempt++) {
        if (attempt > 0) {
          const waited = await sleepWithAbort(goalSyncRetryDelaysMs[attempt - 1]!, syncController.signal);
          if (!waited || unmounted || goalSyncController !== syncController) return;
        }
        const { data } = await axios.get<{ code: number; data?: { goal?: SessionGoalSnapshot | null }; message?: string }>(
          "/api/agent/goal",
          {
            params: { directory: deps.directory, sessionFile },
            headers: { "x-coda-workspace": "1" },
            signal: syncController.signal,
          },
        );
        if (syncController.signal.aborted || unmounted || goalSyncController !== syncController) return;
        if (data.code !== 200) return;
        const goal = data.data?.goal ?? null;
        if (waitForNotRunning && goal?.running && attempt + 1 < maxAttempts) continue;
        updateSessionGoal(goal, isGoalTerminal(goal));
        if (!waitForNotRunning || !goal?.running) return;
      }
    } catch {
      // 同步中止或会话尚未落盘时静默结束，不打断当前界面。
    } finally {
      if (goalSyncController === syncController) {
        goalSyncController = undefined;
        goalSyncWaitingNotRunning = false;
      }
    }
  }

  watch(
    () => hasActiveGoal.value || !sessionGoalEligible.value || deps.editingId.value !== undefined || deps.hasDirectTarget.value,
    unavailable => {
      if (!unavailable) return;
      goalMode.value = false;
      goalConfirmVisible.value = false;
    },
  );

  function openGoalStartConfirm() {
    if (deps.locked.value || deps.remoteRunning.value) return;
    if (hasActiveGoal.value) {
      goalMode.value = false;
      toast.warning("当前会话已有未终结的目标，请先继续或终止");
      return;
    }
    if (deps.editingId.value !== undefined || deps.hasDirectTarget.value) {
      goalMode.value = false;
      return;
    }
    const prompt = deps.readDraftPrompt()?.trim() ?? "";
    if (!prompt) return;
    if (prompt.length < minGoalObjectiveChars) {
      toast.warning(`会话目标描述至少需要 ${minGoalObjectiveChars} 个字`);
      return;
    }
    if (prompt.length > maxGoalObjectiveChars) {
      toast.warning(`会话目标描述不能超过 ${maxGoalObjectiveChars} 字`);
      return;
    }
    if (!deps.directory) {
      toast.warning("请先打开项目");
      return;
    }
    if (!deps.hasSelectedModel.value) {
      toast.warning("请先选择模型");
      return;
    }
    goalConfirmObjective.value = prompt;
    goalConfirmVisible.value = true;
  }

  function confirmGoalStart(maxGoalRounds: number) {
    goalConfirmVisible.value = false;
    goalMode.value = false;
    deps.onStartOrResume({ action: "start", maxGoalRounds: clampGoalRounds(maxGoalRounds) });
  }

  function resumeGoal(maxGoalRounds?: number) {
    const goal = sessionGoal.value;
    if (!goal || isGoalTerminal(goal) || goal.running) return;
    if (deps.locked.value || deps.remoteRunning.value || cancellingGoal.value) return;
    if (deps.editingId.value !== undefined) {
      toast.warning("请先结束当前消息编辑后再继续目标");
      return;
    }
    const rounds = clampGoalRounds(maxGoalRounds ?? goal.maxGoalRounds);
    deps.onStartOrResume({
      action: "resume",
      goalId: goal.goalId,
      revision: goal.revision,
      maxGoalRounds: rounds,
    });
  }

  async function cancelGoal() {
    const goal = sessionGoal.value;
    if (!goal || isGoalTerminal(goal) || cancellingGoal.value) return;
    if (goal.running || deps.busy.value || deps.remoteRunning.value) {
      toast.warning("目标正在运行中，请先停止后再终止");
      return;
    }
    const sessionFile = deps.activeSessionFile();
    if (!deps.directory || !sessionFile) {
      toast.error("请重新打开对话后再操作");
      return;
    }
    cancellingGoal.value = true;
    let shouldSettle = false;
    let shouldSyncProjectGoal = false;
    try {
      const { data } = await axios.post<{ code: number; data: { goal: SessionGoalSnapshot }; message?: string }>(
        "/api/agent/goal",
        {
          directory: deps.directory,
          sessionFile,
          goalId: goal.goalId,
          revision: goal.revision,
          action: "cancel",
        },
        {
          headers: { "x-coda-workspace": "1", "x-coda-lease": clientId() },
        },
      );
      if (data.code !== 200 || !data.data?.goal) {
        throw new Error(data.message || "终止会话目标失败");
      }
      updateSessionGoal(data.data.goal, true);
      toast.success("已终止会话目标");
      shouldSettle = true;
    } catch (error) {
      const responseData = axios.isAxiosError<{ code?: number | string; data?: { code?: string }; message?: string }>(error)
        ? error.response?.data
        : undefined;
      const errorCode = responseData?.data?.code ?? (typeof responseData?.code === "string" ? responseData.code : undefined);
      const message = responseData?.message || (error instanceof Error ? error.message : "终止会话目标失败");
      if (errorCode === "leaseLost") {
        confirmLeaseLost();
        toast.error(message);
      } else if (errorCode === "GOAL_RUNNING") {
        toast.warning(message || "目标正在运行中，请先停止后再终止");
        shouldSettle = true;
        shouldSyncProjectGoal = true;
      } else if (errorCode === "GOAL_CONFLICT") {
        toast.warning(message || "目标状态已更新，正在刷新");
        shouldSettle = true;
        shouldSyncProjectGoal = true;
      } else {
        toast.error(message);
      }
    } finally {
      cancellingGoal.value = false;
    }
    if (shouldSyncProjectGoal && scope.kind === "project") {
      void syncSessionGoal(false);
    }
    if (shouldSettle) deps.onSettled();
  }

  function dispose() {
    unmounted = true;
    abortGoalSync();
  }

  return {
    sessionGoal,
    cancellingGoal,
    goalMode,
    goalConfirmVisible,
    goalConfirmObjective,
    sessionGoalEligible,
    hasActiveGoal,
    showGoalToggle,
    visibleSessionGoal,
    updateSessionGoal,
    applyRefreshGoal,
    dismissSessionGoal,
    syncSessionGoal,
    abortGoalSync,
    openGoalStartConfirm,
    confirmGoalStart,
    resumeGoal,
    cancelGoal,
    dispose,
  };
}
