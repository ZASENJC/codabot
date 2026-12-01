import { formatSafeErrorSummary } from "@coda/server-kit/response";
import type { SealedGatewayTask } from "./schemas";
import type { GatewayContext } from "./context";
import type { GatewayTaskQuery } from "./taskQuery";
import type { GatewayMusicSources } from "./musicSources";

// 对账：后台逐条核对状态未知的计费记录，并同步推进过期音乐直连来源清理；进程退出前停止。
export function createReconcile(
  ctx: GatewayContext,
  { resolveTaskCredential, readBoundTask }: GatewayTaskQuery,
  musicSources?: Pick<GatewayMusicSources, "cleanupExpiredSources">,
) {
  const { database, billing } = ctx;

  let stopped = false;
  let activeReconcile: Promise<void> | null = null;
  let activeAbortController: AbortController | null = null;

  async function reconcileOneUsage(usage: Awaited<ReturnType<typeof billing.dueForReconciliation>>[number], signal: AbortSignal) {
    if (!usage.sealedTask) {
      await billing.settleRequest({
        userId: usage.userId,
        requestId: usage.requestId,
        reconcileVersion: usage.reconcileVersion,
        state: "unknown",
        reconcileReason: ["text", "image"].includes(usage.mediaType) ? "sync_dispatch_unknown" : "missing_task_metadata",
        nextCheckAt: null,
      });
      return;
    }
    let meta: SealedGatewayTask;
    try {
      meta = database.unseal<SealedGatewayTask>(usage.sealedTask, `usageTask:${usage.id}:${usage.userId}`);
    } catch {
      await billing.settleRequest({
        userId: usage.userId,
        requestId: usage.requestId,
        reconcileVersion: usage.reconcileVersion,
        state: "unknown",
        reconcileReason: "corrupted_task_metadata",
        nextCheckAt: null,
      });
      return;
    }
    if (!meta.upstreamTaskId) {
      await billing.settleRequest({
        userId: usage.userId,
        requestId: usage.requestId,
        reconcileVersion: usage.reconcileVersion,
        state: "unknown",
        reconcileReason: "missing_task_id",
        nextCheckAt: null,
      });
      return;
    }

    const apiKey = await resolveTaskCredential(usage, meta);
    if (!apiKey) return;

    try {
      await readBoundTask(usage, meta, apiKey, "", 15000, signal);
    } catch (error) {
      if (signal.aborted) return;
      const err = error as { status?: number; code?: string; upstreamStatus?: number; transient?: boolean; reconcileReason?: string };
      if (err.code === "task_changed") return;
      if (err.upstreamStatus === 401 || err.upstreamStatus === 403) {
        await billing.settleRequest({
          userId: usage.userId,
          requestId: usage.requestId,
          reconcileVersion: usage.reconcileVersion,
          state: "unknown",
          reconcileReason: meta.tenant === "coda" ? "upstream_auth_failed" : "query_auth_required",
          nextCheckAt: null,
        });
        return;
      }
      if (err.reconcileReason) {
        await billing.settleRequest({
          userId: usage.userId,
          requestId: usage.requestId,
          reconcileVersion: usage.reconcileVersion,
          state: "unknown",
          reconcileReason: err.reconcileReason,
          nextCheckAt: null,
        });
        return;
      }
      if (err.transient || err.status === 503) {
        await billing.setReconciliation({
          userId: usage.userId,
          usageId: usage.id,
          reconcileVersion: usage.reconcileVersion,
          reason: "query_unavailable",
          nextCheckAt: new Date(Date.now() + 60_000),
        });
        return;
      }
      await billing.settleRequest({
        userId: usage.userId,
        requestId: usage.requestId,
        reconcileVersion: usage.reconcileVersion,
        state: "unknown",
        reconcileReason: "upstream_query_rejected",
        nextCheckAt: null,
      });
    }
  }

  async function reconcile(): Promise<void> {
    if (stopped) return;
    if (activeReconcile) return activeReconcile;
    activeReconcile = (async () => {
      const controller = new AbortController();
      activeAbortController = controller;
      try {
        const due = await billing.dueForReconciliation(20);
        for (const usage of due) {
          if (stopped || controller.signal.aborted) break;
          try {
            await reconcileOneUsage(usage, controller.signal);
          } catch (error) {
            if ((error as { code?: string }).code !== "task_changed") throw error;
          }
        }
        if (!stopped && !controller.signal.aborted && musicSources) {
          await musicSources.cleanupExpiredSources().catch(error => {
            console.error("音乐直连来源后台清理失败", formatSafeErrorSummary(error));
          });
        }
      } finally {
        if (activeAbortController === controller) {
          activeAbortController = null;
        }
        activeReconcile = null;
      }
    })();
    return activeReconcile;
  }

  async function stop(): Promise<void> {
    stopped = true;
    activeAbortController?.abort();
    if (activeReconcile) {
      await activeReconcile.catch(() => {});
    }
  }

  return {
    reconcile,
    stop,
  };
}

export type GatewayReconcile = ReturnType<typeof createReconcile>;
