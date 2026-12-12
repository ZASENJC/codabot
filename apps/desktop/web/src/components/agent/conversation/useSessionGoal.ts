import axios from "axios";
import { computed, ref, shallowRef, watch, type ComputedRef, type Ref } from "vue";
import { toast } from "@/components/ui/toast";
import { isWeb } from "@/lib/host";
import { mobileConnection } from "@/lib/mobile";
import { isMobile, isRemoteConnection } from "@/lib/platform";
import { clientId, confirmLeaseLost } from "@/lib/projectLease";
import {
  clampGoalRounds,
  isGoalTerminal,
  maxGoalObjectiveChars,
  minGoalObjectiveChars,
} from "@/components/bot/goalDisplay";
import { useAgentScope } from "../scope";
import type { AgentConversation, SessionGoalSnapshot } from "../types";

export type GoalTurnRequest =
  | { action: "start"; maxGoalRounds: number }
  | { action: "resume"; goalId: string; revision: number; maxGoalRounds?: number };

type RecoveryItem = {
  sessionId: string;
  intentId: string;
  callId: string;
  revision: string;
  toolName: string;
  summary: string;
};
type RecoveryOutcome = "applied" | "notApplied" | "unknown";
type GoalWrite =
  | { action: "cancel"; goalId: string; revision: number }
  | { action: "resolve"; decision: Omit<RecoveryItem, "toolName" | "summary"> & { outcome: RecoveryOutcome } };
type GoalResponse = {
  code: number;
  data?: { goal: SessionGoalSnapshot | null; recovery?: RecoveryItem[]; running?: boolean };
  message?: string;
};

function errorCode(error: unknown) {
  if (!axios.isAxiosError<{ code?: number | string; data?: { code?: string } }>(error)) {
    return (error as { code?: unknown } | null)?.code;
  }
  const body = error.response?.data;
  return body?.data?.code ?? body?.code;
}

function isRecoveryConflict(error: unknown) {
  const code = errorCode(error);
  return code === "TOOL_RECOVERY_REQUIRED" || code === "TOOL_RECOVERY_CONFLICT";
}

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
  active: () => boolean;
  initialSession: () => AgentConversation | null;
  directory: string | undefined;
  activeSessionFile: () => string | undefined;
  busy: Ref<boolean>;
  remoteRunning: Ref<boolean>;
  locked: ComputedRef<boolean>;
  editingId: Ref<string | undefined>;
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
  const writingGoal = shallowRef<GoalWrite>();
  const cancellingGoal = computed(() => writingGoal.value?.action === "cancel");
  const recovery = shallowRef<RecoveryItem[]>([]);
  const recoveryStale = ref(false);
  const recoveryBlocked = computed(() => Boolean(recovery.value.length || recoveryStale.value));
  const goalMode = ref(false);
  const goalConfirmVisible = ref(false);
  const goalConfirmObjective = ref("");

  let unmounted = false;
  const goalSyncController = shallowRef<AbortController>();
  const syncingGoal = computed(() => Boolean(goalSyncController.value));
  const running = computed(() => deps.busy.value || deps.remoteRunning.value);
  const goalWriteDisabled = computed(() => deps.locked.value || !!writingGoal.value || recoveryStale.value || (recoveryBlocked.value && syncingGoal.value));

  const sessionGoalEligible = computed(() =>
    !isWeb
    && (!isMobile || mobileConnection.value.kind === "relay")
    && (!isRemoteConnection || mobileConnection.value.kind === "relay")
    && !deps.initialSession()?.parentFile
    && (scope.kind === "project" || !scope.group?.()),
  );
  const eligibleFile = computed(() => sessionGoalEligible.value && deps.directory ? deps.activeSessionFile() : undefined);
  const hasActiveGoal = computed(() => Boolean(sessionGoal.value && !isGoalTerminal(sessionGoal.value)));
  const showGoalToggle = computed(() => sessionGoalEligible.value && !hasActiveGoal.value && !recoveryBlocked.value);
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
    goalSyncController.value?.abort();
    goalSyncController.value = undefined;
  }

  function applyGoalResponse(state: NonNullable<GoalResponse["data"]>) {
    applyRefreshGoal(state.goal);
    // 旧宿主可能只返回目标。运行中隐藏的核实列表也不能当成已解决。
    if (!state.running && !state.goal?.running && Array.isArray(state.recovery)) {
      recovery.value = state.recovery;
      recoveryStale.value = false;
    } else if (recovery.value.length) {
      recoveryStale.value = true;
    }
  }

  // /get 不含核实项。普通回合也可能在终帧送达后才注销，沿用停止目标时的有限退避。
  async function syncSessionGoal() {
    const sessionFile = eligibleFile.value;
    if (unmounted || !sessionFile || running.value || writingGoal.value || syncingGoal.value) return;
    const syncController = new AbortController();
    goalSyncController.value = syncController;
    try {
      for (let attempt = 0; attempt <= goalSyncRetryDelaysMs.length; attempt++) {
        if (attempt > 0) {
          const waited = await sleepWithAbort(goalSyncRetryDelaysMs[attempt - 1]!, syncController.signal);
          if (!waited || running.value || sessionFile !== eligibleFile.value) return;
        }
        const { data } = await axios.get<GoalResponse>(
          "/api/agent/goal",
          {
            params: { directory: deps.directory, sessionFile },
            headers: { "x-coda-workspace": "1" },
            signal: syncController.signal,
          },
        );
        if (syncController.signal.aborted || running.value || sessionFile !== eligibleFile.value) return;
        if (data.code !== 200 || !data.data) return;
        if ((data.data.running || data.data.goal?.running) && attempt < goalSyncRetryDelaysMs.length) continue;
        applyGoalResponse(data.data);
        return;
      }
    } catch (error) {
      // 未建档或中止时无提示。已知冲突须保留只读摘要，等主人刷新。
      if (!syncController.signal.aborted && sessionFile === eligibleFile.value && isRecoveryConflict(error)) {
        recoveryStale.value = true;
      }
    } finally {
      if (goalSyncController.value === syncController) goalSyncController.value = undefined;
    }
  }

  function refreshOnConflict(error: unknown) {
    if (!isRecoveryConflict(error)) return false;
    if (!unmounted && eligibleFile.value) {
      recoveryStale.value = true;
      abortGoalSync();
      void syncSessionGoal();
    }
    return true;
  }

  // Bot 在两次轮询之间也可能完成短回合，只在叶子变化时补读，跳过同一快照。
  const botLeaf = computed(() => scope.kind === "bot" && !deps.initialSession()?.running ? deps.initialSession()?.leafId : undefined);
  watch([eligibleFile, deps.active, running, botLeaf], ([file, active, busy], [previous, , wasBusy]) => {
    abortGoalSync();
    if (file !== previous) {
      writingGoal.value = undefined;
      recovery.value = [];
      recoveryStale.value = false;
    }
    if (file && !busy && (active || wasBusy)) void syncSessionGoal();
  }, { immediate: true });

  watch(
    () => !showGoalToggle.value || deps.editingId.value !== undefined,
    unavailable => {
      if (!unavailable) return;
      goalMode.value = false;
      goalConfirmVisible.value = false;
    },
  );

  function openGoalStartConfirm() {
    if (deps.locked.value || deps.remoteRunning.value || recoveryBlocked.value) return;
    if (hasActiveGoal.value) {
      goalMode.value = false;
      toast.warning("当前会话已有未终结的目标，请先继续或终止");
      return;
    }
    if (deps.editingId.value !== undefined) {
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
    if (!showGoalToggle.value) return;
    deps.onStartOrResume({ action: "start", maxGoalRounds: clampGoalRounds(maxGoalRounds) });
  }

  function resumeGoal(maxGoalRounds?: number) {
    const goal = sessionGoal.value;
    if (!goal || isGoalTerminal(goal) || goal.running) return;
    if (deps.locked.value || deps.remoteRunning.value || writingGoal.value || recoveryBlocked.value) return;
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

  function cancelGoal() {
    const goal = sessionGoal.value;
    if (!goal || isGoalTerminal(goal)) return;
    if (goal.running || deps.busy.value || deps.remoteRunning.value) {
      toast.warning("目标正在运行中，请先停止后再终止");
      return;
    }
    return writeSessionGoal({ action: "cancel", goalId: goal.goalId, revision: goal.revision });
  }

  // 本机提交可能在双击间隙就已完成，下一项会移到相同位置。
  let lastDecisionAt = -Infinity;
  function resolveRecovery(item: RecoveryItem, outcome: RecoveryOutcome) {
    if (goalWriteDisabled.value || !recovery.value.includes(item)) return;
    const now = performance.now();
    if (now - lastDecisionAt < 400) return;
    lastDecisionAt = now;
    const { sessionId, intentId, callId, revision } = item;
    return writeSessionGoal({ action: "resolve", decision: { sessionId, intentId, callId, revision, outcome } });
  }

  async function writeSessionGoal(request: GoalWrite) {
    if (unmounted || !deps.active() || running.value || goalWriteDisabled.value) return;
    const sessionFile = eligibleFile.value;
    if (!sessionFile) {
      toast.error("请重新打开对话后再操作");
      return;
    }
    abortGoalSync();
    writingGoal.value = request;
    let shouldSettle = false;
    let shouldSync = false;
    const failed = request.action === "cancel" ? "终止会话目标失败" : "未能保存核实结果";
    try {
      const { data } = await axios.post<GoalResponse>(
        "/api/agent/goal",
        { directory: deps.directory, sessionFile, ...request },
        {
          headers: { "x-coda-workspace": "1", "x-coda-lease": clientId() },
        },
      );
      if (unmounted || writingGoal.value !== request || sessionFile !== eligibleFile.value || running.value) return;
      if (data.code !== 200 || !data.data) throw new Error(data.message || failed);
      if (request.action === "cancel" && !data.data.goal) throw new Error(failed);
      if (request.action === "resolve" && (!Array.isArray(data.data.recovery)
        || (request.decision.outcome === "unknown" && !data.data.recovery.length))) {
        throw new Error(data.message || failed);
      }
      applyGoalResponse(data.data);
      if (request.action === "cancel") {
        if (deps.active()) toast.success("已终止会话目标");
        shouldSettle = true;
      } else if (deps.active()) {
        if (request.decision.outcome === "unknown") toast.info("已记录为仍不确定，会话继续暂停");
        else if (!recoveryBlocked.value) toast.success("已全部核实，可手动继续");
      }
    } catch (error) {
      if (unmounted || writingGoal.value !== request || sessionFile !== eligibleFile.value) return;
      const code = errorCode(error);
      const message = axios.isAxiosError<{ message?: string }>(error)
        ? error.response?.data?.message || failed
        : error instanceof Error ? error.message : failed;
      if (code === "leaseLost") confirmLeaseLost();
      const conflict = isRecoveryConflict(error) || code === "GOAL_RUNNING" || code === "GOAL_CONFLICT";
      // 回复丢失时，决议可能已写入。只重读，不重送旧版本。
      shouldSync = conflict || request.action === "resolve";
      if (request.action === "resolve" || isRecoveryConflict(error)) recoveryStale.value = true;
      shouldSettle = conflict && request.action === "cancel";
      if (deps.active()) {
        if (conflict) toast.warning(message);
        else toast.error(message);
      }
    } finally {
      if (writingGoal.value === request) writingGoal.value = undefined;
    }
    if (shouldSync) void syncSessionGoal();
    if (shouldSettle) deps.onSettled();
  }

  function dispose() {
    unmounted = true;
    abortGoalSync();
  }

  return {
    sessionGoal,
    cancellingGoal,
    writingGoal,
    goalWriteDisabled,
    recovery,
    recoveryStale,
    recoveryBlocked,
    syncingGoal,
    resolveRecovery,
    refreshOnConflict,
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
