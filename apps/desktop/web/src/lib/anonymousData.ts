import { watch } from "vue";
import router from "@/router";
import { privacySettings, settings } from "@/stores/settings";
import { useWorkspaceStore } from "@/stores/workspace";
import { isWeb } from "./host";
import { isCloudRelay, isDesktop, isMobile } from "./platform";

type UsageEvent = "workspace.canvas" | "workspace.document";
type AgentScope = "coda" | "work";
type AgentOutcome = "success" | "failed" | "cancelled";
type CanvasSnapshot = { nodes: readonly { type?: string }[]; edgeCount: number };
// 收集端 apps/telemetry/src/worker.ts 只接受登记过的事件与节点类型；新增时两边同时改。
const reportUrl = "https://telemetry.codabot.app/report";
const nodeTypes = ["textNode", "imageNode", "videoNode", "audioNode", "imageGenerationNode", "videoGenerationNode", "audioGenerationNode", "director3dNode", "canvasGroup"];
const pageEvents: Record<string, string> = { "/coda": "page.coda", "/work": "page.home", "/workbench": "page.workspace" };
// 客户端类型与浏览器标识也用于问题反馈（lib/feedback.ts），两个收集端登记的取值一致。
export const clientKind = isDesktop ? "desktop" : isMobile ? "mobile" : isWeb ? "web" : isCloudRelay ? "relay" : "browser";
export function browserLabel(ua = navigator.userAgent): string {
  return ua.match(/Edg(?:A|iOS)?\/\d+/)?.[0] ?? ua.match(/(?:Firefox|FxiOS|Chrome|CriOS)\/\d+/)?.[0] ?? ua.match(/Version\/\d+/)?.[0] ?? "other";
}
let readCanvas: (() => CanvasSnapshot | undefined) | undefined;
let collector: { track: (event: UsageEvent) => void; startAgent: (scope: AgentScope) => (outcome: AgentOutcome) => void } | undefined;

const anonymousData = {
  track(event: UsageEvent) {
    collector?.track(event);
  },
  startAgent(scope: AgentScope) {
    return collector?.startAgent(scope) ?? (() => {});
  },
  observeCanvas(read: () => CanvasSnapshot | undefined) {
    readCanvas = read;
    return () => {
      if (readCanvas === read) readCanvas = undefined;
    };
  },
};
export default anonymousData;

export function registerAnonymousData() {
  const workspace = useWorkspaceStore();
  const sessionId = crypto.randomUUID();
  const sessionStartedAt = Date.now();
  let anonymousId = "";
  let collecting = false;
  let generation = 0;
  let sequence = 0;
  let measuredAt = performance.now();
  let lastActivity = -Infinity;
  let visible = document.visibilityState === "visible";
  let elapsed = 0;
  let visibleElapsed = 0;
  let activeElapsed = 0;
  let activitySamples = 0;
  const events: Record<string, number> = {};
  const agentStats = () => ({ started: 0, success: 0, failed: 0, cancelled: 0, durationMs: { success: 0, failed: 0, cancelled: 0 } });
  const agent = { coda: agentStats(), work: agentStats() };
  let interval: ReturnType<typeof setInterval> | undefined;
  let controller: AbortController | undefined;

  function accountTime() {
    const now = performance.now();
    if (collecting) {
      elapsed += now - measuredAt;
      if (visible) {
        visibleElapsed += now - measuredAt;
        // ACT: 交互后最多计入 60 秒活跃时间；不读取键值、坐标或输入内容。
        activeElapsed += Math.max(0, Math.min(now, lastActivity + 60_000) - measuredAt);
      }
    }
    measuredAt = now;
    return now;
  }

  function markActivity() {
    if (!collecting || !visible || performance.now() - lastActivity < 1000) return;
    lastActivity = accountTime();
    activitySamples++;
  }

  const currentCollector = {
    track(event: UsageEvent) {
      if (!collecting) return;
      events[event] = (events[event] ?? 0) + 1;
    },
    startAgent(scope: AgentScope) {
      const enabled = collecting;
      const startedAt = performance.now();
      const startedGeneration = generation;
      const stats = agent[scope];
      let finished = false;
      if (enabled) {
        stats.started++;
        markActivity();
      }
      return (outcome: AgentOutcome) => {
        if (finished) return;
        finished = true;
        if (!enabled || !collecting || generation !== startedGeneration) return;
        stats[outcome]++;
        stats.durationMs[outcome] += Math.round(performance.now() - startedAt);
      };
    },
  };
  collector = currentCollector;

  function recordPage() {
    if (!collecting) return;
    const path = router.currentRoute.value.path;
    const event = pageEvents[path] ?? (path === "/workspace" || path.startsWith("/workspace/") ? "page.workspace" : undefined);
    if (event) events[event] = (events[event] ?? 0) + 1;
  }

  function report() {
    if (!collecting || !privacySettings.value.dataCollectionEnabled) return;
    accountTime();
    controller?.abort();
    controller = new AbortController();
    const canvas = readCanvas?.();
    const types: Record<string, number> = {};
    for (const node of canvas?.nodes ?? []) {
      const type = node.type?.replace(/^remote-/, "") ?? "other";
      const key = nodeTypes.includes(type) ? type : "other";
      types[key] = (types[key] ?? 0) + 1;
    }
    // 同一会话发送累计值，收集端每个 sessionId 只保留 sequence 最大的一份，不能把每次上报直接相加。
    const data = {
      schemaVersion: 3,
      anonymousId,
      sessionId,
      sessionStartedAt,
      reportedAt: Date.now(),
      sequence: ++sequence,
      durationSeconds: Math.floor(elapsed / 1000),
      visibleDurationSeconds: Math.floor(visibleElapsed / 1000),
      activeDurationSeconds: Math.floor(activeElapsed / 1000),
      activitySamples,
      app: { version: import.meta.env.appVersion, client: clientKind },
      environment: { platform: navigator.platform, browser: browserLabel(), language: navigator.language },
      usage: {
        projectCount: workspace.projectList.length,
        projectOpen: workspace.project !== null,
      },
      canvas: canvas ? { nodeCount: canvas.nodes.length, edgeCount: canvas.edgeCount, types } : undefined,
      events,
      agent,
    };
    // 用原生 fetch 发字符串请求体（自动为 text/plain），不带任何自定义头，属于 CORS 简单请求、不发预检，
    // 页面关闭时的 keepalive 请求也能送出。不用 axios：它的 fetch 适配器会让请求变成非简单请求而先发预检。
    const request = controller;
    const timer = setTimeout(() => request.abort(), 10_000);
    void fetch(reportUrl, {
      method: "POST",
      body: JSON.stringify(data),
      keepalive: true,
      credentials: "omit",
      referrerPolicy: "no-referrer",
      signal: request.signal,
    })
      .catch(() => {})
      .finally(() => clearTimeout(timer));
  }

  function stop() {
    accountTime();
    collecting = false;
    generation++;
    lastActivity = -Infinity;
    clearInterval(interval);
    controller?.abort();
  }

  const stopWatching = watch(
    () => privacySettings.value.dataCollectionEnabled,
    (enabled) => {
      if (!enabled) return stop();
      anonymousId = privacySettings.value.anonymousId;
      if (!/^[\da-f]{8}-[\da-f]{4}-[\da-f]{4}-[\da-f]{4}-[\da-f]{12}$/i.test(anonymousId)) {
        anonymousId = crypto.randomUUID();
        settings.value.privacy = { ...privacySettings.value, anonymousId };
      }
      collecting = true;
      measuredAt = performance.now();
      visible = document.visibilityState === "visible";
      if (sequence === 0) recordPage();
      report();
      interval = setInterval(report, 60_000);
    },
    { immediate: true, flush: "sync" }
  );
  function updateVisibility() {
    accountTime();
    visible = document.visibilityState === "visible";
    if (!visible) {
      lastActivity = -Infinity;
      report();
    }
  }
  function pageHide() {
    accountTime();
    visible = false;
    lastActivity = -Infinity;
    report();
  }
  function onInteraction(event: Event) {
    if (event.isTrusted) markActivity();
  }
  const stopRouter = router.afterEach((to, from, failure) => {
    if (!failure && to.path !== from.path) recordPage();
  });
  document.addEventListener("visibilitychange", updateVisibility);
  window.addEventListener("pagehide", pageHide);
  window.addEventListener("pageshow", updateVisibility);
  for (const event of ["pointerdown", "keydown", "wheel"]) window.addEventListener(event, onInteraction, { passive: true, capture: true });

  return () => {
    stopWatching();
    stopRouter();
    stop();
    if (collector === currentCollector) collector = undefined;
    document.removeEventListener("visibilitychange", updateVisibility);
    window.removeEventListener("pagehide", pageHide);
    window.removeEventListener("pageshow", updateVisibility);
    for (const event of ["pointerdown", "keydown", "wheel"]) window.removeEventListener(event, onInteraction, true);
  };
}
