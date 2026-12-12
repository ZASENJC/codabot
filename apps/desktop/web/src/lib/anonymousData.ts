import { watch } from "vue";
import router from "@/router";
import { privacySettings, settings } from "@/stores/settings";
import { useWorkspaceStore } from "@/stores/workspace";
import { isWeb } from "./host";
import { isCloudRelay, isDesktop, isMobile } from "./platform";

type UsageEvent = "workspace.canvas" | "workspace.document";
type AgentScope = "coda" | "work" | "harness";
type AgentOutcome = "success" | "failed" | "cancelled" | "blocked" | "paused";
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
  const dayMs = 86_400_000;
  const offsetMs = 8 * 3_600_000;
  const reportDay = (time: number) => Math.floor((time + offsetMs) / dayMs);
  const agentStats = () => ({
    started: 0, success: 0, failed: 0, cancelled: 0, blocked: 0, paused: 0,
    durationMs: { success: 0, failed: 0, cancelled: 0, blocked: 0, paused: 0 },
  });
  function newSession() {
    return {
      id: crypto.randomUUID(), startedAt: Date.now(), sequence: 0,
      events: {} as Record<string, number>,
      snapshot: undefined as { nodeCount: number; edgeCount: number; types: Record<string, number> } | undefined,
      projectCount: workspace.projectList.length, projectOpen: workspace.project !== null,
      agent: { coda: agentStats(), work: agentStats(), harness: agentStats() },
      elapsed: 0, visibleElapsed: 0, activeElapsed: 0, activitySamples: 0,
    };
  }
  let session = newSession();
  let anonymousId = "";
  let collecting = false;
  let generation = 0;
  let measuredAt = performance.now();
  let lastActivity = -Infinity;
  let visible = document.visibilityState === "visible";
  let interval: ReturnType<typeof setInterval> | undefined;
  const pending = new Set<AbortController>();

  function accrue(now: number) {
    session.elapsed += now - measuredAt;
    if (visible) {
      session.visibleElapsed += now - measuredAt;
      session.activeElapsed += Math.max(0, Math.min(now, lastActivity + 60_000) - measuredAt);
    }
    measuredAt = now;
  }

  function rotateDay() {
    const wall = Date.now();
    const day = reportDay(session.startedAt);
    if (!collecting || reportDay(wall) === day) return;
    // 先结算至北京时间零点；休眠跨过的整天不制造活跃记录。
    const now = performance.now();
    const start = (n: number) => now - (wall - (n * dayMs - offsetMs));
    accrue(Math.max(measuredAt, Math.min(now, start(day + 1))));
    const previous = session;
    session = newSession();
    measuredAt = Math.max(measuredAt, start(reportDay(wall)));
    lastActivity = -Infinity;
    send(previous);
    // 交互也能触发换日；等本次交互记账后补发新会话，定时上报已发送时跳过。
    const current = session;
    queueMicrotask(() => {
      if (session === current && current.sequence === 0) send(current);
    });
  }

  function accountTime() {
    rotateDay();
    const now = performance.now();
    if (collecting) accrue(now);
    return now;
  }

  function markActivity() {
    if (!collecting || !visible) return;
    rotateDay();
    const now = performance.now();
    if (now - lastActivity < 1000) return;
    accrue(now);
    lastActivity = now;
    session.activitySamples++;
  }

  const currentCollector = {
    track(event: UsageEvent) {
      if (!collecting) return;
      rotateDay();
      session.events[event] = (session.events[event] ?? 0) + 1;
    },
    startAgent(scope: AgentScope) {
      const enabled = collecting;
      const startedAt = performance.now();
      const startedGeneration = generation;
      rotateDay();
      const startedIn = session;
      const stats = startedIn.agent[scope];
      let finished = false;
      if (enabled) {
        stats.started++;
        markActivity();
      }
      return (outcome: AgentOutcome) => {
        if (finished) return;
        finished = true;
        if (!enabled || !collecting || generation !== startedGeneration) return;
        rotateDay();
        stats[outcome]++;
        stats.durationMs[outcome] += Math.round(performance.now() - startedAt);
        if (session !== startedIn) send(startedIn);
      };
    },
  };
  collector = currentCollector;

  function recordPage() {
    if (!collecting) return;
    const path = router.currentRoute.value.path;
    const event = pageEvents[path] ?? (path === "/workspace" || path.startsWith("/workspace/") ? "page.workspace" : undefined);
    rotateDay();
    if (event) session.events[event] = (session.events[event] ?? 0) + 1;
  }

  function report() {
    if (!collecting || !privacySettings.value.dataCollectionEnabled) return;
    accountTime();
    send(session);
  }

  function send(bucket: ReturnType<typeof newSession>) {
    if (!collecting || !privacySettings.value.dataCollectionEnabled) return;
    const { elapsed, visibleElapsed, activeElapsed, activitySamples, events, agent } = bucket;
    const canvas = bucket === session ? readCanvas?.() : undefined;
    const types: Record<string, number> = {};
    for (const node of canvas?.nodes ?? []) {
      const type = node.type?.replace(/^remote-/, "") ?? "other";
      const key = nodeTypes.includes(type) ? type : "other";
      types[key] = (types[key] ?? 0) + 1;
    }
    if (bucket === session) {
      bucket.snapshot = canvas ? { nodeCount: canvas.nodes.length, edgeCount: canvas.edgeCount, types } : undefined;
      bucket.projectCount = workspace.projectList.length;
      bucket.projectOpen = workspace.project !== null;
    }
    // 同一会话发送累计值，收集端每个 sessionId 只保留 sequence 最大的一份，不能把每次上报直接相加。
    const data = {
      schemaVersion: 3,
      anonymousId,
      sessionId: bucket.id,
      sessionStartedAt: bucket.startedAt,
      settled: bucket !== session,
      reportedAt: Date.now(),
      sequence: ++bucket.sequence,
      durationSeconds: Math.floor(elapsed / 1000),
      visibleDurationSeconds: Math.floor(visibleElapsed / 1000),
      activeDurationSeconds: Math.floor(activeElapsed / 1000),
      activitySamples,
      app: { version: import.meta.env.appVersion, client: clientKind },
      environment: { platform: navigator.platform, browser: browserLabel(), language: navigator.language },
      usage: { projectCount: bucket.projectCount, projectOpen: bucket.projectOpen },
      canvas: bucket.snapshot,
      events,
      // v3 旧收集端只接受两个 agent 键，新增范围放在可选字段中。
      agent: { coda: agent.coda, work: agent.work },
      harnessAgent: agent.harness,
    };
    // 用原生 fetch 发字符串请求体（自动为 text/plain），不带任何自定义头，属于 CORS 简单请求、不发预检，
    // 页面关闭时的 keepalive 请求也能送出。不用 axios：它的 fetch 适配器会让请求变成非简单请求而先发预检。
    const request = new AbortController();
    pending.add(request);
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
      .finally(() => { clearTimeout(timer); pending.delete(request); });
  }

  function stop() {
    accountTime();
    collecting = false;
    generation++;
    lastActivity = -Infinity;
    clearInterval(interval);
    for (const request of pending) request.abort();
    pending.clear();
    session = newSession();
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
      session = newSession();
      collecting = true;
      measuredAt = performance.now();
      visible = document.visibilityState === "visible";
      if (session.sequence === 0) recordPage();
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
