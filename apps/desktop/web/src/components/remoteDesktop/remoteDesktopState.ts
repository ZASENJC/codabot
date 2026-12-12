import { readonly, ref } from "vue";
import { toast } from "@/components/ui/toast";
import { isStandaloneApp } from "@/lib/appProduct";
import { openExternalUrl } from "@/lib/externalLinks";
import { mobileConnection } from "@/lib/mobile";
import { isCloudRelay, isDesktop, isRemoteConnection } from "@/lib/platform";
import {
  fetchRemoteDesktopSettings,
  subscribeHostSettingsEvents,
  type ActiveSessionSummary,
  type HostSettingsEvent,
  type PendingConfirmation,
  type RemoteDesktopSettingsView,
  type SessionMode,
} from "./remoteDesktopApi";

export type RemoteDesktopViewerTarget = {
  hostKey: string;
  hostName: string;
  initialMode?: SessionMode;
};

export const isRemoteDesktopHostClient = !isStandaloneApp && isDesktop && !isRemoteConnection && !isCloudRelay;

const viewerOpenRef = ref(false);
const viewerTargetRef = ref<RemoteDesktopViewerTarget>({
  hostKey: "default",
  hostName: "宿主机桌面",
});

export const remoteDesktopViewerOpen = readonly(viewerOpenRef);
export const remoteDesktopViewerTarget = readonly(viewerTargetRef);

function inferDefaultTarget(): RemoteDesktopViewerTarget {
  if (isRemoteConnection) {
    const conn = mobileConnection.value;
    return {
      hostKey: conn.deviceId || conn.url || "remoteHost",
      hostName: conn.name || "宿主机桌面",
    };
  }
  if (isCloudRelay) {
    return {
      hostKey: `relay:${window.location.origin}`,
      hostName: "宿主机桌面",
    };
  }
  return {
    hostKey: "localHost",
    hostName: "本机桌面",
  };
}

export function resolveAuthoritativeHostKey(
  hostDeviceId: string | null | undefined,
  fallbackHostKey: string,
): string {
  const trimmedId = hostDeviceId?.trim();
  if (trimmedId) return `host:${trimmedId}`;
  return fallbackHostKey.trim() || "default";
}

export function updateRemoteDesktopViewerHostKey(hostKey: string) {
  const trimmed = hostKey.trim();
  if (!trimmed || viewerTargetRef.value.hostKey === trimmed) return;
  viewerTargetRef.value = {
    ...viewerTargetRef.value,
    hostKey: trimmed,
  };
}

// Linux 外壳的页面地址只在 WebView 内有效。浏览器经线上 Web 自己的登录态重新进入接力。
export function openBrowserRelay() {
  const origin = import.meta.env.VITE_CODA_RELAY_WEB_ORIGIN;
  if (!origin || !openExternalUrl(origin)) {
    toast.warning("接力页面地址不可用");
    return;
  }
  toast.info("请在浏览器登录同一账号，从「接力」选择目标电脑，再点击「远程桌面」");
}

export function openRemoteDesktopViewer(options?: Partial<RemoteDesktopViewerTarget>) {
  if (isStandaloneApp) return;
  const defaults = inferDefaultTarget();
  viewerTargetRef.value = {
    hostKey: options?.hostKey?.trim() || defaults.hostKey,
    hostName: options?.hostName?.trim() || defaults.hostName,
    initialMode: options?.initialMode ?? "control",
  };
  viewerOpenRef.value = true;
}

export function closeRemoteDesktopViewer() {
  viewerOpenRef.value = false;
}

// ---------------------------------------------------------------------------
// 宿主机本机状态订阅（单一 NDJSON 流，由 hostConfirmModal / hostActiveBanner / deviceLink 共享）
// ---------------------------------------------------------------------------

export type HostRemoteDesktopSnapshot = {
  enabled: boolean;
  trustDays: number;
  pending: PendingConfirmation | null;
  activeSession: ActiveSessionSummary | null;
};

const hostStateRef = ref<HostRemoteDesktopSnapshot>({
  enabled: false,
  trustDays: 30,
  pending: null,
  activeSession: null,
});
const hostEventsRevisionRef = ref(0);

export const hostRemoteDesktopState = readonly(hostStateRef);
export const hostEventsRevision = readonly(hostEventsRevisionRef);

let hostSubscriptionRefs = 0;
let hostInitController: AbortController | null = null;
let hostStreamController: AbortController | null = null;
let hostStateRevision = 0;

function shouldKeepHostStream(): boolean {
  if (!isRemoteDesktopHostClient || hostSubscriptionRefs <= 0) return false;
  const current = hostStateRef.value;
  return current.enabled || current.pending !== null || current.activeSession !== null;
}

function reconcileHostStream() {
  if (shouldKeepHostStream()) {
    startHostStream();
  } else {
    stopHostStream();
  }
}

function bumpHostRevision() {
  hostStateRevision += 1;
  hostEventsRevisionRef.value += 1;
}

function handleHostSettingsEvent(event: HostSettingsEvent) {
  if (event.type === "heartbeat") return;
  if (event.type === "warning") {
    toast.warning(event.message || "远程桌面配置告警");
    return;
  }
  const current = hostStateRef.value;
  if (event.type === "snapshot") {
    hostStateRef.value = {
      ...current,
      enabled: Boolean(event.enabled),
      pending: event.pending ?? null,
      activeSession: event.activeSession ?? null,
    };
    bumpHostRevision();
    reconcileHostStream();
    return;
  }
  if (event.type === "pending") {
    hostStateRef.value = {
      ...current,
      pending: event.pending,
    };
    bumpHostRevision();
    return;
  }
  if (event.type === "pendingCleared") {
    if (!event.sessionId || current.pending?.sessionId === event.sessionId) {
      hostStateRef.value = {
        ...current,
        pending: null,
      };
      bumpHostRevision();
      reconcileHostStream();
    }
    return;
  }
  if (event.type === "sessionUpdated") {
    const nextPending = current.pending?.sessionId === event.activeSession.sessionId ? null : current.pending;
    hostStateRef.value = {
      ...current,
      pending: nextPending,
      activeSession: event.activeSession,
    };
    bumpHostRevision();
    return;
  }
  if (event.type === "sessionClosed") {
    if (!event.sessionId || current.activeSession?.sessionId === event.sessionId) {
      hostStateRef.value = {
        ...current,
        activeSession: null,
      };
      bumpHostRevision();
      reconcileHostStream();
    }
  }
}

export function applyHostSettingsView(view: RemoteDesktopSettingsView) {
  hostStateRevision += 1;
  hostStateRef.value = {
    enabled: view.enabled,
    trustDays: view.trustDays || 30,
    pending: view.pending ?? null,
    activeSession: view.activeSession ?? null,
  };
  reconcileHostStream();
}

export function clearLocalPending(sessionId?: string) {
  const current = hostStateRef.value;
  if (!current.pending) return;
  if (sessionId && current.pending.sessionId !== sessionId) return;
  hostStateRef.value = { ...current, pending: null };
  bumpHostRevision();
  reconcileHostStream();
}

export function clearLocalActiveSession(sessionId?: string) {
  const current = hostStateRef.value;
  if (!current.activeSession) return;
  if (sessionId && current.activeSession.sessionId !== sessionId) return;
  hostStateRef.value = { ...current, activeSession: null };
  bumpHostRevision();
  reconcileHostStream();
}

export function updateLocalActiveSession(summary: ActiveSessionSummary) {
  const current = hostStateRef.value;
  hostStateRef.value = { ...current, activeSession: summary };
  bumpHostRevision();
  reconcileHostStream();
}

async function syncInitialHostSettings(signal: AbortSignal) {
  const capturedRevision = hostStateRevision;
  try {
    const view = await fetchRemoteDesktopSettings(signal);
    if (signal.aborted) return;
    if (hostStateRevision !== capturedRevision) {
      // 初始拉取返回前事件流已推进状态，仅补充事件流不含的 trustDays，避免旧快照覆盖新状态。
      hostStateRef.value = {
        ...hostStateRef.value,
        trustDays: view.trustDays || 30,
      };
      return;
    }
    applyHostSettingsView(view);
  } catch {
    // 宿主机后端未启用或未就绪时静默忽略，交由事件流与设置页处理。
  }
}

function startHostStream() {
  if (!isRemoteDesktopHostClient || hostStreamController) return;
  const controller = new AbortController();
  hostStreamController = controller;
  void subscribeHostSettingsEvents(
    {
      onEvent: handleHostSettingsEvent,
    },
    controller.signal,
  );
}

function stopHostStream() {
  if (!hostStreamController) return;
  hostStreamController.abort();
  hostStreamController = null;
}

function startInitialHostSync() {
  if (!isRemoteDesktopHostClient || hostInitController) return;
  const controller = new AbortController();
  hostInitController = controller;
  void syncInitialHostSettings(controller.signal).finally(() => {
    if (hostInitController === controller) hostInitController = null;
  });
}

function stopInitialHostSync() {
  if (!hostInitController) return;
  hostInitController.abort();
  hostInitController = null;
}

export function acquireHostEventSubscription(): () => void {
  if (!isRemoteDesktopHostClient) return () => {};
  hostSubscriptionRefs += 1;
  if (hostSubscriptionRefs === 1) {
    startInitialHostSync();
    reconcileHostStream();
  }
  let released = false;
  return () => {
    if (released) return;
    released = true;
    hostSubscriptionRefs = Math.max(0, hostSubscriptionRefs - 1);
    if (hostSubscriptionRefs === 0) {
      stopInitialHostSync();
      stopHostStream();
    }
  };
}
