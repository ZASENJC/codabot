import { computed, ref, shallowReactive, shallowRef } from "vue";
import { bots, isBotRunning, type BotSummary } from "@/components/bot/botState";
import type { BrowserSessionState, BrowserSessionSummary } from "./browserTypes";

const activePollIntervalMs = 2500;
const idlePollIntervalMs = 10_000;
const maxCachedFrames = 12;

export type BrowserSidebarRequest = {
  sessionId?: string;
  directory?: string;
  seq: number;
};

export const browserSessions = shallowRef<BrowserSessionSummary[]>([]);
export const browserModalOpen = ref(false);
export const activeBrowserSessionId = ref<string>();
export const browserLatestFrames = shallowReactive<Record<string, string>>({});
export const browserSidebarVisible = ref(false);
export const browserSidebarSessionId = ref<string>();
export const browserSidebarRequest = ref<BrowserSidebarRequest>();
const inlineVisibleBrowserViewers = shallowRef<ReadonlyMap<string, string>>(new Map());

export const allBrowserSessionsVisibleInline = computed(() => {
  const sessions = browserSessions.value;
  if (!sessions.length) return false;
  const visible = inlineVisibleBrowserViewers.value;
  if (!visible.size) return false;
  let hasWildcard = false;
  const visibleIds = new Set<string>();
  for (const id of visible.values()) {
    if (id === "*") hasWildcard = true;
    else visibleIds.add(id);
  }
  if (hasWildcard && sessions.length === 1) return true;
  return sessions.every(item => visibleIds.has(item.browserSessionId));
});

export function setInlineBrowserVisible(viewerId: string, sessionId?: string) {
  const normalized = sessionId?.trim() || "*";
  if (inlineVisibleBrowserViewers.value.get(viewerId) === normalized) return;
  const next = new Map(inlineVisibleBrowserViewers.value);
  next.set(viewerId, normalized);
  inlineVisibleBrowserViewers.value = next;
}

export function clearInlineBrowserVisible(viewerId: string) {
  if (!inlineVisibleBrowserViewers.value.has(viewerId)) return;
  const next = new Map(inlineVisibleBrowserViewers.value);
  next.delete(viewerId);
  inlineVisibleBrowserViewers.value = next;
}

let sidebarRequestSeq = 0;

let pollingActive = false;
let pollingBlocked = false;
let pollTimer: ReturnType<typeof setTimeout> | undefined;
let fetchController: AbortController | undefined;
let inflightRefresh: Promise<void> | undefined;
let visibilityBound = false;

export const priorityBrowserSession = computed(() => (
  browserSessions.value.find(item => item.attention === "sensitiveInput")
  ?? browserSessions.value.find(item => item.control === "human")
  ?? browserSessions.value[0]
));

export function formatBrowserHost(url?: string): string {
  if (!url) return "";
  try {
    return new URL(url).host || url;
  } catch {
    return url;
  }
}

export function resolveBrowserSourceLabel(
  item: Pick<BrowserSessionSummary, "sourceKind" | "botFile" | "workspaceName">,
  botList: readonly BotSummary[] = bots.value,
): string {
  if (item.sourceKind === "bot") {
    if (item.botFile) {
      const found = botList.find(bot => bot.file === item.botFile);
      if (found?.name) return found.name;
    }
    return "Coda";
  }
  if (item.sourceKind === "temporary") return "临时会话";
  return item.workspaceName?.trim() || "工作区";
}

function nextPollDelay(): number {
  if (
    browserSessions.value.length > 0
    || browserModalOpen.value
    || browserSidebarVisible.value
    || inlineVisibleBrowserViewers.value.size > 0
    || bots.value.some(isBotRunning)
  ) {
    return activePollIntervalMs;
  }
  return idlePollIntervalMs;
}

function scheduleNextPoll() {
  clearTimeout(pollTimer);
  pollTimer = undefined;
  if (!pollingActive || pollingBlocked || document.hidden) return;
  pollTimer = setTimeout(() => {
    void refreshBrowserSessions();
  }, nextPollDelay());
}

function reconcileSelection(sessions: readonly BrowserSessionSummary[]) {
  if (!sessions.length) {
    activeBrowserSessionId.value = undefined;
    return;
  }
  const currentId = activeBrowserSessionId.value;
  if (currentId && sessions.some(item => item.browserSessionId === currentId)) return;
  const preferred = sessions.find(item => item.attention === "sensitiveInput")
    ?? sessions.find(item => item.control === "human")
    ?? sessions[0];
  activeBrowserSessionId.value = preferred?.browserSessionId;
}

function isSessionSummary(raw: unknown): raw is BrowserSessionSummary {
  if (!raw || typeof raw !== "object") return false;
  const record = raw as Record<string, unknown>;
  return typeof record.browserSessionId === "string"
    && record.browserSessionId.length > 0
    && (record.status === "running" || record.status === "closed")
    && typeof record.tabId === "string"
    && typeof record.url === "string"
    && typeof record.title === "string";
}

export function syncBrowserSessionSnapshot(state: BrowserSessionState) {
  if (state.status === "closed") {
    const next = browserSessions.value.filter(item => item.browserSessionId !== state.browserSessionId);
    if (next.length !== browserSessions.value.length) {
      browserSessions.value = next;
      reconcileSelection(next);
    }
    return;
  }
  const index = browserSessions.value.findIndex(item => item.browserSessionId === state.browserSessionId);
  if (index < 0) return;
  const next = [...browserSessions.value];
  next[index] = {
    ...next[index]!,
    ...state,
    attention: state.attention,
    tabs: state.tabs ?? next[index]!.tabs,
  };
  browserSessions.value = next;
}

export async function refreshBrowserSessions(): Promise<void> {
  if (pollingBlocked) return;
  if (inflightRefresh) return inflightRefresh;
  clearTimeout(pollTimer);
  pollTimer = undefined;
  const controller = new AbortController();
  fetchController = controller;
  inflightRefresh = (async () => {
    try {
      const response = await fetch("/api/browser/sessions", {
        headers: { "x-coda-workspace": "1" },
        cache: "no-store",
        signal: controller.signal,
      });
      if (response.status === 403 || response.status === 404) {
        pollingBlocked = true;
        browserSessions.value = [];
        reconcileSelection([]);
        return;
      }
      if (!response.ok) return;
      const body = await response.json().catch(() => null) as { code?: number; data?: { sessions?: unknown } } | null;
      if (controller.signal.aborted || body?.code !== 200) return;
      const rawList = Array.isArray(body.data?.sessions) ? body.data.sessions : [];
      const sessions = rawList.filter(isSessionSummary);
      browserSessions.value = sessions;
      reconcileSelection(sessions);
    } catch {
      // 网络短暂波动时静默等待下次轮询，避免全局报错打断工作流。
    } finally {
      if (fetchController === controller) fetchController = undefined;
      inflightRefresh = undefined;
      scheduleNextPoll();
    }
  })();
  return inflightRefresh;
}

export function notifyBrowserActivity() {
  if (!pollingActive || pollingBlocked || document.hidden) return;
  clearTimeout(pollTimer);
  pollTimer = undefined;
  if (!inflightRefresh) {
    void refreshBrowserSessions();
  }
}

export function recordBrowserFrame(sessionId: string, dataUrl: string) {
  if (!sessionId || !dataUrl) return;
  browserLatestFrames[sessionId] = dataUrl;
  const keys = Object.keys(browserLatestFrames);
  if (keys.length <= maxCachedFrames) return;
  const activeIds = new Set(browserSessions.value.map(item => item.browserSessionId));
  activeIds.add(sessionId);
  for (const key of keys) {
    if (!activeIds.has(key)) {
      delete browserLatestFrames[key];
      if (Object.keys(browserLatestFrames).length <= maxCachedFrames) break;
    }
  }
}

export function requestBrowserSidebar(sessionId?: string, directory?: string) {
  if (sessionId) activeBrowserSessionId.value = sessionId;
  browserModalOpen.value = false;
  browserSidebarRequest.value = { sessionId, directory, seq: ++sidebarRequestSeq };
  notifyBrowserActivity();
}

export function setBrowserSidebarState(visible: boolean, sessionId?: string) {
  browserSidebarVisible.value = visible;
  browserSidebarSessionId.value = visible ? sessionId : undefined;
  if (visible) {
    notifyBrowserActivity();
  } else {
    scheduleNextPoll();
  }
}

export function openBrowserModal(sessionId?: string) {
  if (sessionId && browserSessions.value.some(item => item.browserSessionId === sessionId)) {
    activeBrowserSessionId.value = sessionId;
  } else {
    reconcileSelection(browserSessions.value);
  }
  browserModalOpen.value = true;
  if (!pollingBlocked) {
    clearTimeout(pollTimer);
    pollTimer = undefined;
    if (!inflightRefresh) void refreshBrowserSessions();
  }
}

export function closeBrowserModal() {
  browserModalOpen.value = false;
  scheduleNextPoll();
}

export async function closeRemoteBrowserSession(sessionId: string): Promise<void> {
  const response = await fetch("/api/browser/close", {
    method: "POST",
    headers: { "Content-Type": "application/json", "x-coda-workspace": "1" },
    body: JSON.stringify({ sessionId }),
  });
  const body = await response.json().catch(() => null) as { code?: number; message?: string; data?: BrowserSessionState } | null;
  if (response.status === 404) {
    syncBrowserSessionSnapshot({
      browserSessionId: sessionId,
      tabId: "",
      url: "",
      title: "",
      canGoBack: false,
      canGoForward: false,
      status: "closed",
    });
    if (!browserSessions.value.length) browserModalOpen.value = false;
    return;
  }
  if (!response.ok || !body || body.code !== 200) {
    throw new Error(body?.message || "关闭浏览器失败");
  }
  syncBrowserSessionSnapshot(body.data ?? {
    browserSessionId: sessionId,
    tabId: "",
    url: "",
    title: "",
    canGoBack: false,
    canGoForward: false,
    status: "closed",
  });
  if (!browserSessions.value.length) browserModalOpen.value = false;
  scheduleNextPoll();
}

function handleVisibilityChange() {
  if (!pollingActive) return;
  if (document.hidden) {
    clearTimeout(pollTimer);
    pollTimer = undefined;
    return;
  }
  void refreshBrowserSessions();
}

export function startBrowserPolling() {
  pollingActive = true;
  pollingBlocked = false;
  if (!visibilityBound) {
    visibilityBound = true;
    document.addEventListener("visibilitychange", handleVisibilityChange);
  }
  if (!document.hidden) {
    void refreshBrowserSessions();
  }
}

export function stopBrowserPolling() {
  pollingActive = false;
  clearTimeout(pollTimer);
  pollTimer = undefined;
  fetchController?.abort();
  fetchController = undefined;
  if (visibilityBound) {
    visibilityBound = false;
    document.removeEventListener("visibilitychange", handleVisibilityChange);
  }
}
