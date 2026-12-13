import { onBeforeUnmount } from "vue";
import { clientApi } from "@coda/contracts/clientApi";
import type { AgentEvent } from "@coda/contracts/agent/types";
import { locale, translate } from "@coda/i18n/vue";
import { clientId } from "./projectLease";
import { runWorkbenchCall } from "./modeRoute";
import { callWindow, onWindowMessage } from "./windowBus";
import { inWindow } from "./windowHandoff";

type WorkbenchRequest = Extract<AgentEvent, { type: "workbenchCall" }>;
type RunWorkbench = (request: WorkbenchRequest, signal: AbortSignal) => Promise<unknown>;

function headers(primary: boolean, lease: string) {
  return {
    "Accept-Language": locale.value,
    "Content-Type": "application/json",
    "x-coda-workspace": "1",
    "x-coda-lease": lease,
    ...(primary ? { "x-coda-desktop": "1" } : {}),
  };
}

// 本机与手机签名回合都在同一后台工作台执行。用户切换工程、窗口释放和回合撤权均停止调用。
export async function sendWorkbenchResult(event: WorkbenchRequest, signal: AbortSignal, primaryLease?: string, run: RunWorkbench = runWorkbenchCall) {
  let body: string;
  try {
    signal.throwIfAborted();
    const result = await run(event, signal);
    body = JSON.stringify({ callId: event.callId, result: result ?? null });
  } catch (error) {
    body = JSON.stringify({ callId: event.callId, error: (error instanceof Error && error.message ? error.message : translate("工作台操作失败")).slice(0, 8000) });
  }
  const cancelled = signal.aborted;
  if (cancelled) body = JSON.stringify({ callId: event.callId, error: translate("工作台操作已取消") });
  const response = await fetch(clientApi.botWorkbenchResult.path, {
    method: clientApi.botWorkbenchResult.method,
    headers: headers(Boolean(primaryLease), primaryLease ?? clientId()),
    body,
    keepalive: cancelled,
    signal: cancelled ? AbortSignal.timeout(5000) : signal,
  });
  if (!response.ok) {
    const error = await response.json().catch(() => null);
    throw new Error(error?.message || "工作台操作结果回传失败");
  }
}

export async function claimBotWorkbench(callId: string, signal: AbortSignal, run: RunWorkbench) {
  const lease = clientId();
  const response = await fetch(clientApi.botWorkbenchClaim.path, {
    method: clientApi.botWorkbenchClaim.method,
    headers: headers(true, lease),
    body: JSON.stringify({ callId }),
    signal,
  });
  if (!response.ok) return;
  const { data } = await response.json() as { data?: WorkbenchRequest };
  if (data?.type !== "workbenchCall" || data.callId !== callId) return;
  try {
    if (clientId() !== lease) throw new Error("窗口已变化");
    await sendWorkbenchResult(data, signal, lease, run);
  } catch {
    if (signal.aborted) return;
    // 不重试操作。只补交一次中断通知，宿主按未知结果处理。
    await fetch(clientApi.botWorkbenchResult.path, {
      method: clientApi.botWorkbenchResult.method,
      headers: headers(true, lease),
      body: JSON.stringify({ callId, error: "工作台回执中断，请在电脑上核对执行结果", interrupted: true }),
      signal: AbortSignal.timeout(5000),
    });
  }
}

// 窗口通知没有执行权限。宿主只在签名回合有效且尚未领取时返回原始操作。
export function useBotWorkbench() {
  const pending = new Map<string, AbortController>();
  const remove = onWindowMessage("botWorkbench", ({ callId, cancel }) => {
    if (typeof callId !== "string" || !/^[0-9a-f-]{36}$/.test(callId)) return;
    if (cancel === true) {
      pending.get(callId)?.abort();
      return;
    }
    if (cancel !== false || pending.has(callId)) return;
    const controller = new AbortController();
    pending.set(callId, controller);
    // 工作台独立时只转交编号。领取与回传在实际持有工程的窗口发生。
    const operation = inWindow("work")
      ? callWindow("work", "workbench.claim", { callId }, controller.signal)
      : claimBotWorkbench(callId, controller.signal, async (request, signal) => {
          if (inWindow("work")) throw new Error("Work 已转到独立窗口，请重新操作");
          return runWorkbenchCall(request, signal);
        });
    void operation.catch(() => {
      if (!controller.signal.aborted) console.warn("主工作机的工作台调用中断，请核对结果");
    }).finally(() => pending.delete(callId));
  });
  onBeforeUnmount(() => {
    remove();
    for (const controller of pending.values()) controller.abort();
    pending.clear();
  });
}
