import { shallowRef, type App } from "vue";
import { ElMessage } from "element-plus";
import router from "@/router";
import { browserLabel, clientKind } from "./anonymousData";
import { clip, describeError, joinArguments, redact } from "./feedbackRedact";

// 问题反馈：运行中把错误、警告、失败请求、错误提示和页面切换（均已脱敏）记在本机内存里，只在用户点击提交时发出。
// 未捕获异常、Vue 组件错误和本机接口 5xx 会弹出报错通知；4xx 与普通错误提示只记日志。
// 收集端 apps/feedback/src/report.ts 的 parseReport() 按 buildFeedbackReport() 的结构校验，两边同时改。

export type FeedbackError = { source: "error" | "rejection" | "vue" | "http"; name: string; message: string; stack: string };
type LogLevel = "error" | "warn" | "request" | "toast" | "route";
type FeedbackLog = { at: number; level: LogLevel; message: string };

const reportUrl = "https://feedback.codabot.app/report";
const maxLogs = 200;
// 收集端上限 64 KB，留 2 KB 余量。
const maxReportBytes = 62 * 1024;
// 502/503/504 多是网络或上游服务的问题，只记日志。
const upstreamStatuses = new Set([502, 503, 504]);
// 同一会话里关掉 3 次通知后不再弹，只记日志。
const maxDismissals = 3;

const logs: FeedbackLog[] = [];
const notified = new Set<string>();
let dismissals = 0;

// 显示中的报错通知对应的错误；为空时不显示。
export const feedbackNotice = shallowRef<FeedbackError>();
// 打开中的反馈弹窗；error 是从报错通知进入时附带的错误。
export const activeFeedback = shallowRef<{ error?: FeedbackError }>();

function record(level: LogLevel, message: string) {
  logs.push({ at: Date.now(), level, message: clip(redact(message)) });
  if (logs.length > maxLogs) logs.shift();
}

// 通知或弹窗已经打开时只记日志；真正弹出过的错误才记为已通知，同一会话不再重复弹。
function raise(error: FeedbackError) {
  record("error", [`${error.name}: ${error.message}`, error.stack].filter(Boolean).join("\n"));
  const key = `${error.name}:${error.message.replace(/\d+/g, "#")}`;
  if (notified.has(key) || dismissals >= maxDismissals || feedbackNotice.value || activeFeedback.value) return;
  notified.add(key);
  feedbackNotice.value = error;
}

// 取消与中止不算出错；axios 请求失败交给响应观察处理（5xx 已弹通知，4xx 多是正常的业务提示）。
function handleThrown(source: "rejection" | "vue", reason: unknown) {
  const failure = reason as { name?: unknown; isAxiosError?: unknown } | null;
  if (failure?.name === "AbortError" || failure?.name === "CanceledError") return;
  if (failure?.isAxiosError) return record("request", describeError(reason).message);
  raise({ source, ...describeError(reason) });
}

export function openFeedback(error?: FeedbackError) {
  feedbackNotice.value = undefined;
  if (!activeFeedback.value) activeFeedback.value = { error };
}

export function dismissFeedbackNotice() {
  feedbackNotice.value = undefined;
  dismissals++;
}

export function closeFeedback() {
  activeFeedback.value = undefined;
}

export function buildFeedbackReport(input: { description: string; steps: string; includeLogs: boolean; error?: FeedbackError }) {
  const version = String(import.meta.env.appVersion ?? "");
  const route = router.currentRoute.value.path;
  const report = {
    schemaVersion: 1,
    description: input.description.trim(),
    steps: input.steps.trim(),
    app: { version: /^[\w.+-]{1,40}$/.test(version) ? version : "unknown", client: clientKind },
    environment: { platform: navigator.platform, browser: browserLabel(), language: navigator.language },
    route: /^\/[\w/.:-]{0,200}$/.test(route) ? route : "/",
    ...(input.error ? { error: input.error } : {}),
    logs: [] as FeedbackLog[],
  };
  if (!input.includeLogs) return report;
  // 按完整请求体（含描述、错误与 JSON 转义）的 UTF-8 字节数，从最新往前放日志，不超过收集端上限。
  const encoder = new TextEncoder();
  let size = encoder.encode(JSON.stringify(report)).length;
  for (let index = logs.length - 1; index >= 0; index--) {
    size += encoder.encode(JSON.stringify(logs[index])).length + 1;
    if (size > maxReportBytes) break;
    report.logs.unshift(logs[index]!);
  }
  return report;
}

export type FeedbackReport = ReturnType<typeof buildFeedbackReport>;

const failureMessages: Record<number, string> = {
  400: "反馈内容格式不对，请更新到最新版后再试",
  413: "反馈内容太长，请缩短描述或取消附带日志",
  429: "提交得太频繁了，请过一会儿再试",
};

export async function submitFeedback(report: FeedbackReport): Promise<void> {
  let response: Response;
  try {
    // 字符串请求体（text/plain）属于 CORS 简单请求，不发预检；不带 Cookie 与来源页。
    response = await fetch(reportUrl, {
      method: "POST", body: JSON.stringify(report), credentials: "omit", referrerPolicy: "no-referrer", signal: AbortSignal.timeout(15_000),
    });
  } catch {
    throw new Error("网络连接失败，反馈没有发出，请稍后重试");
  }
  if (!response.ok) throw new Error(failureMessages[response.status] ?? "反馈服务暂时不可用，请稍后再试");
}

function serverMessage(body: unknown): string {
  const message = (body as { message?: unknown } | null)?.message;
  return typeof message === "string" ? message.slice(0, 300) : "";
}

// 只看同源 /api 的失败响应；readMessage 须在本函数内同步开始读取，调用方之后才会消费响应体。
function observeResponse(method: string, rawUrl: string, status: number, readMessage: () => Promise<string>) {
  if (status > 0 && status < 400) return;
  let url: URL;
  try {
    url = new URL(rawUrl, location.href);
  } catch {
    return;
  }
  if (url.origin !== location.origin || !url.pathname.startsWith("/api/")) return;
  const request = `${method.toUpperCase()} ${url.pathname}`;
  if (status === 0) {
    void readMessage().catch(() => "").then(message => record("request", `${request} → ${message || "连接失败"}`));
    return;
  }
  if (status < 500 || upstreamStatuses.has(status)) return record("request", `${request} → ${status}`);
  void readMessage().catch(() => "").then(message =>
    raise({ source: "http", name: `HTTP ${status}`, message: clip(redact(message ? `${request}：${message}` : request)), stack: "" }));
}

// ACT: 页面、axios（桌面走 XHR，线上 Web 走 fetch）和节点插件各自发请求，只能在 fetch 与 XHR 上统一观察；只读状态码与错误消息，不改请求。
function watchFetch() {
  const current = globalThis.fetch;
  const watched = Object.assign(async (input: Parameters<typeof fetch>[0], init?: RequestInit) => {
    const method = init?.method ?? (input instanceof Request ? input.method : "GET");
    const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    let response: Response;
    try {
      response = await current(input, init);
    } catch (cause) {
      const signal = init?.signal ?? (input instanceof Request ? input.signal : undefined);
      if (!signal?.aborted || signal.reason?.name === "TimeoutError") {
        observeResponse(method, url, 0, async () => signal?.reason?.name === "TimeoutError" ? "请求超时" : "连接失败");
      }
      throw cause;
    }
    observeResponse(method, url, response.status, async () => serverMessage(await response.clone().json()));
    return response;
  }, { preconnect: current.preconnect }) as typeof fetch;
  globalThis.fetch = watched;
  return () => {
    if (globalThis.fetch === watched) globalThis.fetch = current;
  };
}

function xhrBody(request: XMLHttpRequest): unknown {
  if (request.responseType === "json") return request.response;
  if (request.responseType !== "" && request.responseType !== "text") return null;
  try {
    return JSON.parse(request.responseText);
  } catch {
    return null;
  }
}

function watchXhr() {
  const prototype = XMLHttpRequest.prototype;
  const { open, send } = prototype;
  const requests = new WeakMap<XMLHttpRequest, { method: string; url: string }>();
  prototype.open = function (this: XMLHttpRequest, ...values: unknown[]) {
    requests.set(this, { method: String(values[0]), url: String(values[1]) });
    return (open as (...args: unknown[]) => void).apply(this, values);
  } as typeof open;
  prototype.send = function (this: XMLHttpRequest, body?: Document | XMLHttpRequestBodyInit | null) {
    const request = requests.get(this);
    if (request) {
      let failure = "";
      const onFailure = (event: ProgressEvent) => { failure = event.type === "timeout" ? "请求超时" : "连接失败"; };
      this.addEventListener("error", onFailure, { once: true });
      this.addEventListener("timeout", onFailure, { once: true });
      this.addEventListener("loadend", () => {
        this.removeEventListener("error", onFailure);
        this.removeEventListener("timeout", onFailure);
        if (this.status || failure) observeResponse(request.method, request.url, this.status, async () => failure || serverMessage(xhrBody(this)));
      }, { once: true });
    }
    return send.call(this, body);
  };
  return () => {
    prototype.open = open;
    prototype.send = send;
  };
}

function watchConsole() {
  const { error, warn } = console;
  console.error = (...values: unknown[]) => {
    record("error", joinArguments(values));
    error.apply(console, values);
  };
  console.warn = (...values: unknown[]) => {
    record("warn", joinArguments(values));
    warn.apply(console, values);
  };
  return { log: error, restore: () => Object.assign(console, { error, warn }) };
}

// ACT: 只拦应用自己这份 Element Plus 的 ElMessage.error；插件包内打包的副本与 ElMessage({ type: "error" }) 不计入。
function watchToasts() {
  const showError = ElMessage.error;
  ElMessage.error = ((options, appContext) => {
    const message = typeof options === "string" ? options : (options as { message?: unknown } | undefined)?.message;
    record("toast", typeof message === "string" ? message : "（非文字提示）");
    return showError(options, appContext);
  }) as typeof ElMessage.error;
  return () => {
    ElMessage.error = showError;
  };
}

function onError(event: ErrorEvent) {
  // 没有错误对象的多是跨域脚本或 ResizeObserver 一类的浏览器提示，只记日志。
  if (!event.error) return record("warn", event.message);
  raise({ source: "error", ...describeError(event.error) });
}

function onRejection(event: PromiseRejectionEvent) {
  handleThrown("rejection", event.reason);
}

// 在 app.mount 之前调用；返回的清理函数恢复所有被观察的接口。
export function registerFeedback(app: App) {
  const consoleWatch = watchConsole();
  const restores = [consoleWatch.restore, watchFetch(), watchXhr(), watchToasts()];
  const stopRouter = router.afterEach((to, from, failure) => {
    if (!failure && to.path !== from.path) record("route", to.path);
  });
  const previousHandler = app.config.errorHandler;
  // 设置 errorHandler 后 Vue 不再自行打印错误，这里用原始的 console.error 打印，避免重复记录。
  app.config.errorHandler = (error, instance, info) => {
    if (previousHandler) previousHandler(error, instance, info);
    else consoleWatch.log(`Vue 组件出错（${info}）：`, error);
    handleThrown("vue", error);
  };
  window.addEventListener("error", onError);
  window.addEventListener("unhandledrejection", onRejection);
  return () => {
    restores.forEach(restore => restore());
    stopRouter();
    app.config.errorHandler = previousHandler;
    window.removeEventListener("error", onError);
    window.removeEventListener("unhandledrejection", onRejection);
  };
}
