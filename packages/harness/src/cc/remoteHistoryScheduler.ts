// 远端历史会话的自适应并发调度器：按远程主机与工作区分组批量验证，结合主机实时 RTT、通道余量与历史请求耗时（EWMA）
// 动态调节单机并发度、跨主机并发度与单批工作区数；高优先级任务（当前工程 / 用户点击展开）优先于后台绑定工作区执行。
import type {
  HarnessCcAdapter,
  HarnessCcHistoryBatch,
  HarnessRemoteHostState,
} from "@coda/contracts/harnessRemote";
import * as api from "../remote/remoteApi";

export interface ScheduledWorkspaceTask {
  hostId: string;
  cwd: string;
  project: string;
  limit: number;
  /** `0` 为高优先级（当前激活工程或用户主动点展开），`1` 为后台已绑定工作区。 */
  priority: 0 | 1;
  epoch: number;
  onSettled?: () => void;
}

interface QueuedTask {
  hostId: string;
  cwd: string;
  project: string;
  limit: number;
  priority: 0 | 1;
  epoch: number;
  retried: boolean;
  callbacks: Array<() => void>;
}

interface HostHealth {
  ewmaMs?: number;
  consecutiveErrors: number;
  cooldownUntil: number;
  active: number;
}

export interface HostAdaptiveBudget {
  concurrency: number;
  chunkSize: number;
  degraded: boolean;
}

const defaultAdapters: HarnessCcAdapter[] = ["claudeCode", "agy", "codex"];
const ewmaAlpha = 0.35;
const maxBackoffMs = 4_000;
const baseBackoffMs = 350;

export function createRemoteHistoryScheduler(options: {
  getHostState: (hostId: string) => HarnessRemoteHostState | undefined;
  onBatchResult: (
    hostId: string,
    limit: number,
    epoch: number,
    batch: HarnessCcHistoryBatch,
    cwdProjects: ReadonlyMap<string, readonly string[]>,
  ) => void;
}) {
  const queue: QueuedTask[] = [];
  const healthByHost = new Map<string, HostHealth>();
  const cancelGenByHost = new Map<string, number>();
  let totalActive = 0;
  let wakeupTimer: ReturnType<typeof setTimeout> | undefined;

  function healthOf(hostId: string): HostHealth {
    let entry = healthByHost.get(hostId);
    if (!entry) {
      entry = { consecutiveErrors: 0, cooldownUntil: 0, active: 0 };
      healthByHost.set(hostId, entry);
    }
    return entry;
  }

  function budgetForHost(hostId: string): HostAdaptiveBudget {
    const state = options.getHostState(hostId);
    const health = healthOf(hostId);
    const rtt = state?.rttMs ?? 0;
    // sessionsLimit 为 0 表示未观测到服务端上限（客户端不设终端硬顶），不据此人为降级。
    const headroom = state && state.sessionsLimit > 0 ? Math.max(0, state.sessionsLimit - state.sessionsUsed) : undefined;
    const ewma = health.ewmaMs ?? 0;

    if (health.consecutiveErrors > 0 || (headroom !== undefined && headroom <= 2) || rtt >= 350 || ewma >= 3_000) {
      return { concurrency: 1, chunkSize: 2, degraded: true };
    }
    if ((headroom !== undefined && headroom <= 4) || rtt >= 120 || ewma >= 1_200) {
      return { concurrency: 1, chunkSize: 4, degraded: false };
    }
    return { concurrency: 2, chunkSize: 6, degraded: false };
  }

  function globalConcurrencyLimit(): number {
    let degradedCount = 0;
    let ewmaSum = 0;
    let ewmaCount = 0;
    for (const [hostId, health] of healthByHost) {
      if (options.getHostState(hostId)?.status !== "connected") continue;
      if (budgetForHost(hostId).degraded) degradedCount += 1;
      if (health.ewmaMs !== undefined) {
        ewmaSum += health.ewmaMs;
        ewmaCount += 1;
      }
    }
    const avgEwma = ewmaCount > 0 ? ewmaSum / ewmaCount : 0;
    return degradedCount >= 2 || avgEwma >= 2_500 ? 2 : 4;
  }

  function scheduleWakeup(delayMs: number) {
    if (wakeupTimer !== undefined) return;
    wakeupTimer = setTimeout(() => {
      wakeupTimer = undefined;
      pump();
    }, Math.max(20, delayMs));
  }

  function settleCallbacks(tasks: readonly QueuedTask[]) {
    for (const task of tasks) {
      for (const cb of task.callbacks) cb();
    }
  }

  function enqueue(task: ScheduledWorkspaceTask) {
    const existing = queue.find(
      item => item.hostId === task.hostId && item.cwd === task.cwd && item.project === task.project,
    );
    if (existing) {
      existing.limit = Math.max(existing.limit, task.limit);
      if (task.priority < existing.priority) existing.priority = task.priority;
      existing.epoch = Math.max(existing.epoch, task.epoch);
      if (task.onSettled) existing.callbacks.push(task.onSettled);
    } else {
      queue.push({
        hostId: task.hostId,
        cwd: task.cwd,
        project: task.project,
        limit: task.limit,
        priority: task.priority,
        epoch: task.epoch,
        retried: false,
        callbacks: task.onSettled ? [task.onSettled] : [],
      });
    }
    pump();
  }

  function cancelHost(hostId: string) {
    cancelGenByHost.set(hostId, (cancelGenByHost.get(hostId) ?? 0) + 1);
    const removed: QueuedTask[] = [];
    for (let i = queue.length - 1; i >= 0; i--) {
      if (queue[i]!.hostId === hostId) {
        removed.push(queue.splice(i, 1)[0]!);
      }
    }
    const health = healthByHost.get(hostId);
    if (health) {
      health.consecutiveErrors = 0;
      health.cooldownUntil = 0;
    }
    settleCallbacks(removed);
  }

  function pickNextBatch(now: number): { hostId: string; limit: number; epoch: number; tasks: QueuedTask[] } | null {
    // 先清理已断开主机的排队任务，避免占用队列或悬空回调。
    for (let i = queue.length - 1; i >= 0; i--) {
      const item = queue[i]!;
      if (options.getHostState(item.hostId)?.status !== "connected") {
        const [dropped] = queue.splice(i, 1);
        if (dropped) settleCallbacks([dropped]);
      }
    }
    if (!queue.length) return null;

    // 按优先级升序找到第一个当前可发出的主机（未在退避冷却期且未满单机并发）。
    let bestIndex = -1;
    let soonestCooldown = Infinity;
    for (let i = 0; i < queue.length; i++) {
      const item = queue[i]!;
      const health = healthOf(item.hostId);
      const budget = budgetForHost(item.hostId);
      if (health.active >= budget.concurrency) continue;
      if (health.cooldownUntil > now) {
        soonestCooldown = Math.min(soonestCooldown, health.cooldownUntil - now);
        continue;
      }
      if (bestIndex < 0 || item.priority < queue[bestIndex]!.priority) {
        bestIndex = i;
        if (item.priority === 0) break;
      }
    }

    if (bestIndex < 0) {
      if (Number.isFinite(soonestCooldown)) scheduleWakeup(soonestCooldown);
      return null;
    }

    const seed = queue[bestIndex]!;
    const budget = budgetForHost(seed.hostId);
    const selected: QueuedTask[] = [];
    const selectedCwds = new Set<string>();

    // 同主机、同 limit 的工作区合并进单次批量请求（优先挑选高优先级工作区，直到凑满 chunkSize 个不同目录）。
    for (const passPriority of [0, 1] as const) {
      for (let i = 0; i < queue.length; ) {
        const item = queue[i]!;
        if (item.hostId !== seed.hostId || item.limit !== seed.limit || item.priority !== passPriority) {
          i += 1;
          continue;
        }
        const alreadyIncluded = selectedCwds.has(item.cwd);
        if (!alreadyIncluded && selectedCwds.size >= budget.chunkSize) {
          i += 1;
          continue;
        }
        selectedCwds.add(item.cwd);
        selected.push(queue.splice(i, 1)[0]!);
      }
    }

    const epoch = selected.reduce((max, item) => Math.max(max, item.epoch), seed.epoch);
    return { hostId: seed.hostId, limit: seed.limit, epoch, tasks: selected };
  }

  function isOverloadError(error: unknown): boolean {
    const code = api.errorCode(error);
    if (code === "SESSION_LIMIT" || code === "EXEC_TIMEOUT" || code === "CONNECT_FAILED") return true;
    const status = (error as { status?: number } | null)?.status;
    return status === 409 || status === 502 || status === 504;
  }

  function runBatch(hostId: string, limit: number, epoch: number, tasks: QueuedTask[]) {
    const health = healthOf(hostId);
    const cancelGen = cancelGenByHost.get(hostId) ?? 0;
    const cwdProjects = new Map<string, string[]>();
    for (const task of tasks) {
      let list = cwdProjects.get(task.cwd);
      if (!list) {
        list = [];
        cwdProjects.set(task.cwd, list);
      }
      if (!list.includes(task.project)) list.push(task.project);
    }
    const workspaces = Array.from(cwdProjects.keys());

    health.active += 1;
    totalActive += 1;
    const startedAt = performance.now();

    void api
      .ccHistoryBatch(hostId, { workspaces, adapters: defaultAdapters, limit })
      .then(batch => {
        const measured = Math.max(1, batch.durationMs || Math.round(performance.now() - startedAt));
        health.ewmaMs = health.ewmaMs === undefined ? measured : health.ewmaMs * (1 - ewmaAlpha) + measured * ewmaAlpha;
        health.consecutiveErrors = 0;
        health.cooldownUntil = 0;
        if ((cancelGenByHost.get(hostId) ?? 0) === cancelGen && options.getHostState(hostId)?.status === "connected") {
          options.onBatchResult(hostId, limit, epoch, batch, cwdProjects);
        }
        settleCallbacks(tasks);
      })
      .catch(error => {
        const stillLive = (cancelGenByHost.get(hostId) ?? 0) === cancelGen && options.getHostState(hostId)?.status === "connected";
        if (stillLive && isOverloadError(error)) {
          health.consecutiveErrors = Math.min(6, health.consecutiveErrors + 1);
          const delay = Math.min(maxBackoffMs, baseBackoffMs * 2 ** (health.consecutiveErrors - 1));
          health.cooldownUntil = Date.now() + delay;
          // 单批含多个工作区且尚未重试过时，降级拆小后自动重试一次。
          if (workspaces.length > 1 && tasks.some(item => !item.retried)) {
            for (const item of tasks) {
              queue.push({ ...item, retried: true });
            }
            scheduleWakeup(delay);
            return;
          }
        }
        settleCallbacks(tasks);
      })
      .finally(() => {
        health.active = Math.max(0, health.active - 1);
        totalActive = Math.max(0, totalActive - 1);
        pump();
      });
  }

  function pump() {
    const now = Date.now();
    const globalMax = globalConcurrencyLimit();
    while (totalActive < globalMax) {
      const next = pickNextBatch(now);
      if (!next) break;
      runBatch(next.hostId, next.limit, next.epoch, next.tasks);
    }
  }

  function dispose() {
    if (wakeupTimer !== undefined) {
      clearTimeout(wakeupTimer);
      wakeupTimer = undefined;
    }
    const pending = queue.splice(0, queue.length);
    settleCallbacks(pending);
  }

  return {
    enqueue,
    cancelHost,
    budgetForHost,
    dispose,
  };
}
