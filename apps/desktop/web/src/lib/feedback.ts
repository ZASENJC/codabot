import { shallowRef, type App } from "vue";
import { onToastError } from "@/components/ui/toast";
import router from "@/router";
import { browserLabel, clientKind } from "./anonymousData";
import { clip, describeError, joinArguments, redact } from "./feedbackRedact";
import { isRemoteConnection, isTauriShell } from "./platform";

// 问题反馈：运行中把错误、警告、失败请求、错误提示和页面切换（均已脱敏）记在本机内存里，只在用户点击提交时发出。
// 本机客户端页面同时把这些记录批量写进诊断日志（数据目录 logs/，设计 docs/diagnosticLogDesign.md），不出本机。
// 未捕获异常、Vue 组件错误和本机接口 5xx 会弹出报错通知；4xx 与普通错误提示只记日志。
// 收集端 apps/feedback/src/report.ts 的 parseReport() 按 buildFeedbackReport() 的结构校验，两边同时改。

export type FeedbackError = { source: "error" | "rejection" | "vue" | "http"; name: string; message: string; stack: string };
export type FeedbackRequest = { id: number; error?: FeedbackError };
export type FeedbackImageMime = "image/png" | "image/jpeg" | "image/webp" | "image/gif";
export type FeedbackImage = {
  mimeType: FeedbackImageMime;
  width: number;
  height: number;
  data: string;
};
export type PreparedFeedbackImage = FeedbackImage & {
  id: string;
  previewUrl: string;
  byteLength: number;
};
export type FeedbackSubmitResult = {
  issueNumber?: number;
  issueUrl?: string;
};
type LogLevel = "error" | "warn" | "request" | "toast" | "route";
type FeedbackLog = { at: number; level: LogLevel; message: string };
type FeedbackNotice = { error?: FeedbackError; text: string };

export const maxFeedbackImages = 4;
const maxSingleImageBytes = 512 * 1024;
const maxTotalImageBytes = 2 * 1024 * 1024;
const maxImageDimension = 1600;
const reportUrl = "https://feedback.codabot.app/report";
const githubIssueUrlPattern = /^https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/issues\/([1-9]\d*)$/;
const maxLogs = 200;
// 文本与日志部分的收集端上限 64 KB，留 2 KB 余量。
const maxReportBytes = 62 * 1024;
// 502/503/504 多是网络或上游服务的问题，只记日志。
const upstreamStatuses = new Set([502, 503, 504]);
// 同一会话里关掉 3 次通知后不再弹，只记日志。
const maxDismissals = 3;

const logs: FeedbackLog[] = [];
const notified = new Set<string>();
let dismissals = 0;
let feedbackSeq = 0;
let visibleFeedbackId: number | null = null;

// 显示中的报错通知（文字与附带的错误）；为空时不显示。
export const feedbackNotice = shallowRef<FeedbackNotice>();
// 打开中的反馈弹窗；每次打开分配递增 id，error 是从报错通知进入时附带的错误。
export const activeFeedback = shallowRef<FeedbackRequest>();
// 反馈弹窗打开时取来的后端最近 error / warn（已在后端脱敏），提交时与前端日志按时间合并。
export const backendFeedbackLogs = shallowRef<readonly FeedbackLog[]>([]);

// 诊断日志只写本机：连接其他设备的页面与网页版不写。用观察前的原始 fetch 发，写日志的请求本身不再被记录。
const diagnosticsEnabled = isTauriShell && !isRemoteConnection;
const nativeFetch = globalThis.fetch.bind(globalThis);
const sinkBatch = 50;
const sinkDelayMs = 2_000;
// 每分钟最多汇入的条数；连续重复的消息只记一次并计数（ResizeObserver 一类提示可能每帧一条）。
const sinkPerMinute = 120;
// keepalive 请求体上限 64 KB，留余量。
const keepaliveBytes = 60 * 1024;
let sinkQueue: { level: LogLevel; message: string }[] = [];
let sinkTimer: ReturnType<typeof setTimeout> | undefined;
let sinkStopped = !diagnosticsEnabled;
let sinkWindow = { start: 0, sent: 0, skipped: 0 };
let lastSunk = { level: "", message: "", repeats: 0 };

// 页面关闭时只剩一次机会：从最新的条目往前装，不超过 keepalive 上限。
function takeKeepaliveBatch() {
  const encoder = new TextEncoder();
  let size = 32;
  let index = sinkQueue.length;
  while (index > 0 && sinkQueue.length - index < sinkBatch) {
    const next = encoder.encode(JSON.stringify(sinkQueue[index - 1])).length + 1;
    if (size + next > keepaliveBytes) break;
    size += next;
    index--;
  }
  const entries = sinkQueue.slice(index);
  sinkQueue = [];
  return entries;
}

function flushSink(keepalive = false) {
  clearTimeout(sinkTimer);
  sinkTimer = undefined;
  if (sinkStopped || !sinkQueue.length) return;
  const entries = keepalive ? takeKeepaliveBatch() : sinkQueue.splice(0, sinkBatch);
  if (!entries.length) return;
  void nativeFetch("/api/diagnostics/logs", {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ entries }), keepalive,
  }).then(response => {
    // 宿主不提供诊断日志（旧版本或无权限）时本次会话不再写。
    if ([403, 404, 503].includes(response.status)) sinkStopped = true;
  }, () => {});
  if (sinkQueue.length) sinkTimer = setTimeout(flushSink, sinkDelayMs);
}

function record(level: LogLevel, message: string) {
  const entry = { at: Date.now(), level, message: clip(redact(message)) };
  logs.push(entry);
  if (logs.length > maxLogs) logs.shift();
  if (sinkStopped) return;
  if (level === lastSunk.level && entry.message === lastSunk.message) {
    lastSunk.repeats++;
    return;
  }
  const repeats = lastSunk.repeats;
  lastSunk = { level, message: entry.message, repeats: 0 };
  if (entry.at - sinkWindow.start >= 60_000) {
    const skipped = sinkWindow.skipped;
    sinkWindow = { start: entry.at, sent: 0, skipped: 0 };
    if (skipped) sinkQueue.push({ level: "warn", message: `前端日志超出每分钟 ${sinkPerMinute} 条上限，跳过 ${skipped} 条` });
  }
  if (sinkWindow.sent >= sinkPerMinute) {
    sinkWindow.skipped++;
    return;
  }
  sinkWindow.sent++;
  if (repeats) sinkQueue.push({ level: "warn", message: `上一条重复 ${repeats} 次` });
  sinkQueue.push({ level, message: entry.message });
  if (sinkQueue.length > maxLogs) sinkQueue.shift();
  if (sinkQueue.length >= sinkBatch) flushSink();
  else sinkTimer ??= setTimeout(flushSink, sinkDelayMs);
}

const backendLevels = new Set(["error", "warn"]);

// 反馈只带后端的 error / warn：收集端只认前端的日志级别与 1000 字以内的消息，来源写在消息开头。
export async function loadBackendFeedbackLogs() {
  if (!diagnosticsEnabled) return;
  try {
    const response = await nativeFetch("/api/diagnostics/recent", { signal: AbortSignal.timeout(5_000) });
    if (!response.ok) return;
    const body = (await response.json()) as { data?: { entries?: unknown } } | null;
    const entries = Array.isArray(body?.data?.entries) ? body.data.entries : [];
    backendFeedbackLogs.value = entries.flatMap(item => {
      const { at, level, source, target, message } = (item ?? {}) as Record<string, unknown>;
      if (!Number.isSafeInteger(at) || typeof level !== "string" || !backendLevels.has(level) || typeof message !== "string") return [];
      const label = [source, target].filter(part => typeof part === "string" && part).join(" ");
      return [{ at: at as number, level: level as LogLevel, message: clip(redact(`[${label}] ${message}`)) }];
    });
  } catch {
    // 取不到后端日志时只带前端日志。
  }
}

// 启动错误页展示的最近日志（已脱敏、已截断）。
export function recentFeedbackLogs(): readonly FeedbackLog[] {
  return logs.slice();
}

function isFeedbackDialogOpen(): boolean {
  return activeFeedback.value !== undefined && visibleFeedbackId === activeFeedback.value.id;
}

// 通知或弹窗已经打开时只记日志；真正弹出过的错误才记为已通知，同一会话不再重复弹。
function raise(error: FeedbackError) {
  record("error", [`${error.name}: ${error.message}`, error.stack].filter(Boolean).join("\n"));
  const key = `${error.name}:${error.message.replace(/\d+/g, "#")}`;
  if (notified.has(key) || dismissals >= maxDismissals || feedbackNotice.value || isFeedbackDialogOpen()) return;
  notified.add(key);
  feedbackNotice.value = { error, text: "Oops！Coda 遇到了些问题" };
}

// 上次没有正常退出（崩溃、被强制结束或断电）时提醒一次，可直接报告给开发者；只看本机宿主。
async function checkPreviousExit() {
  if (!diagnosticsEnabled) return;
  try {
    const response = await nativeFetch("/api/diagnostics/previousExit", {
      method: "POST", headers: { "Content-Type": "application/json" }, body: "{}",
    });
    if (!response.ok) return;
    const body = (await response.json()) as { data?: { previous?: unknown } } | null;
    if (!body?.data?.previous || feedbackNotice.value || isFeedbackDialogOpen()) return;
    feedbackNotice.value = { text: "Coda 上次没有正常退出" };
  } catch {
    // 宿主不支持时不提醒。
  }
}

// 取消与中止不算出错；axios 请求失败交给响应观察处理（5xx 已弹通知，4xx 多是正常的业务提示）。
function handleThrown(source: "rejection" | "vue", reason: unknown) {
  const failure = reason as { name?: unknown; isAxiosError?: unknown } | null;
  if (failure?.name === "AbortError" || failure?.name === "CanceledError") return;
  if (failure?.isAxiosError) return record("request", describeError(reason).message);
  raise({ source, ...describeError(reason) });
}

export function markFeedbackDialogVisible(id: number, visible: boolean) {
  if (visible) {
    if (activeFeedback.value?.id === id) visibleFeedbackId = id;
    return;
  }
  if (visibleFeedbackId === id) visibleFeedbackId = null;
}

export function openFeedback(error?: FeedbackError) {
  feedbackNotice.value = undefined;
  const current = activeFeedback.value;
  if (current && visibleFeedbackId === current.id) {
    if (error && !current.error) activeFeedback.value = { ...current, error };
    return;
  }
  visibleFeedbackId = null;
  activeFeedback.value = { id: ++feedbackSeq, error };
}

export function dismissFeedbackNotice() {
  feedbackNotice.value = undefined;
  dismissals++;
}

export function closeFeedback(id?: number) {
  if (id !== undefined) {
    if (visibleFeedbackId === id) visibleFeedbackId = null;
    if (activeFeedback.value?.id !== id) return;
  } else {
    visibleFeedbackId = null;
  }
  activeFeedback.value = undefined;
}

function blobToBase64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const dataUrl = typeof reader.result === "string" ? reader.result : "";
      const comma = dataUrl.indexOf(",");
      resolve(comma >= 0 ? dataUrl.slice(comma + 1) : "");
    };
    reader.onerror = () => reject(reader.error ?? new Error("读取图片失败"));
    reader.readAsDataURL(blob);
  });
}

function encodeCanvasBlob(canvas: HTMLCanvasElement, mimeType: "image/webp" | "image/jpeg", quality: number): Promise<Blob> {
  return new Promise((resolve, reject) => {
    canvas.toBlob(
      blob => (blob ? resolve(blob) : reject(new Error("压缩图片失败"))),
      mimeType,
      quality,
    );
  });
}

export async function prepareFeedbackImage(source: Blob): Promise<PreparedFeedbackImage> {
  if (!source.size) throw new Error("图片内容为空");
  if (source.size > 25 * 1024 * 1024) throw new Error("单张图片不能超过 25 MB");
  const bitmap = await createImageBitmap(source).catch(() => {
    throw new Error("无法识别该图片格式，请使用 PNG、JPG、WebP 或 GIF 图片");
  });
  try {
    const rawWidth = bitmap.width;
    const rawHeight = bitmap.height;
    if (rawWidth < 1 || rawHeight < 1) throw new Error("图片尺寸无效");

    if (
      source.type === "image/gif" &&
      source.size <= maxSingleImageBytes &&
      rawWidth <= 4096 &&
      rawHeight <= 4096
    ) {
      const data = await blobToBase64(source);
      return {
        id: crypto.randomUUID(),
        mimeType: "image/gif",
        width: rawWidth,
        height: rawHeight,
        data,
        byteLength: source.size,
        previewUrl: URL.createObjectURL(source),
      };
    }

    const attempts: { maxSide: number; quality: number; format: "image/webp" | "image/jpeg" }[] = [
      { maxSide: maxImageDimension, quality: 0.82, format: "image/webp" },
      { maxSide: maxImageDimension, quality: 0.65, format: "image/webp" },
      { maxSide: 1200, quality: 0.62, format: "image/jpeg" },
      { maxSide: 960, quality: 0.55, format: "image/jpeg" },
    ];

    for (const attempt of attempts) {
      const scale = Math.min(1, attempt.maxSide / Math.max(rawWidth, rawHeight));
      const width = Math.max(1, Math.round(rawWidth * scale));
      const height = Math.max(1, Math.round(rawHeight * scale));
      const canvas = document.createElement("canvas");
      canvas.width = width;
      canvas.height = height;
      const context = canvas.getContext("2d");
      if (!context) throw new Error("当前环境无法处理图片");
      if (attempt.format === "image/jpeg") {
        context.fillStyle = "#ffffff";
        context.fillRect(0, 0, width, height);
      }
      context.drawImage(bitmap, 0, 0, width, height);
      let outBlob = await encodeCanvasBlob(canvas, attempt.format, attempt.quality);
      if (attempt.format === "image/webp" && outBlob.type !== "image/webp") {
        outBlob = await encodeCanvasBlob(canvas, "image/jpeg", attempt.quality);
      }
      const outMime: FeedbackImageMime = outBlob.type === "image/webp"
        ? "image/webp"
        : outBlob.type === "image/png"
          ? "image/png"
          : "image/jpeg";
      if (outBlob.size <= maxSingleImageBytes) {
        const data = await blobToBase64(outBlob);
        return {
          id: crypto.randomUUID(),
          mimeType: outMime,
          width,
          height,
          data,
          byteLength: outBlob.size,
          previewUrl: URL.createObjectURL(outBlob),
        };
      }
    }
    throw new Error("图片压缩后仍超出大小上限，请裁剪后再试");
  } finally {
    bitmap.close();
  }
}

export function buildFeedbackReport(input: {
  description: string;
  steps: string;
  includeLogs: boolean;
  error?: FeedbackError;
  images?: FeedbackImage[];
  backendLogs?: readonly FeedbackLog[];
}) {
  const version = String(import.meta.env.appVersion ?? "");
  const route = router.currentRoute.value.path;
  const report: {
    schemaVersion: number;
    publicIssueSync: boolean;
    description: string;
    steps: string;
    app: { version: string; client: typeof clientKind };
    environment: { platform: string; browser: string; language: string };
    route: string;
    error?: FeedbackError;
    images?: FeedbackImage[];
    logs: FeedbackLog[];
  } = {
    schemaVersion: 1,
    publicIssueSync: true,
    description: input.description.trim(),
    steps: input.steps.trim(),
    app: { version: /^[\w.+-]{1,40}$/.test(version) ? version : "unknown", client: clientKind },
    environment: { platform: navigator.platform, browser: browserLabel(), language: navigator.language },
    route: /^\/[\w/.:-]{0,200}$/.test(route) ? route : "/",
    ...(input.error ? { error: input.error } : {}),
    logs: [],
  };
  if (input.includeLogs) {
    // 前后端日志按时间合并；按完整文本请求体（含描述、错误与 JSON 转义）的 UTF-8 字节数，
    // 从最新往前放，不超过收集端文本上限与条数上限。
    const merged = [...logs, ...(input.backendLogs ?? [])].sort((a, b) => a.at - b.at);
    const encoder = new TextEncoder();
    let size = encoder.encode(JSON.stringify(report)).length;
    for (let index = merged.length - 1; index >= 0 && report.logs.length < maxLogs; index--) {
      size += encoder.encode(JSON.stringify(merged[index])).length + 1;
      if (size > maxReportBytes) break;
      report.logs.unshift(merged[index]!);
    }
  }
  const pickedImages: FeedbackImage[] = [];
  let totalImageBytes = 0;
  for (const img of (input.images ?? []).slice(0, maxFeedbackImages)) {
    const approxBytes = Math.floor((img.data.length * 3) / 4);
    if (approxBytes <= 0 || approxBytes > maxSingleImageBytes || totalImageBytes + approxBytes > maxTotalImageBytes) continue;
    totalImageBytes += approxBytes;
    pickedImages.push({ mimeType: img.mimeType, width: img.width, height: img.height, data: img.data });
  }
  if (pickedImages.length) report.images = pickedImages;
  return report;
}

export type FeedbackReport = ReturnType<typeof buildFeedbackReport>;

export function formatFeedbackPreview(report: FeedbackReport): string {
  if (!report.images?.length) return JSON.stringify(report, null, 2);
  const summarized = {
    ...report,
    images: report.images.map(img => ({
      mimeType: img.mimeType,
      width: img.width,
      height: img.height,
      size: `${(Math.floor((img.data.length * 3) / 4) / 1024).toFixed(1)} KB`,
    })),
  };
  return JSON.stringify(summarized, null, 2);
}

const failureMessages: Record<number, string> = {
  400: "反馈内容格式不对，请更新到最新版后再试",
  413: "反馈内容或图片过大，请移除部分图片或缩短描述",
  429: "提交得太频繁了，请过一会儿再试",
};

export async function submitFeedback(report: FeedbackReport): Promise<FeedbackSubmitResult> {
  let response: Response;
  const timeoutMs = report.images?.length ? 30_000 : 15_000;
  try {
    // 字符串请求体（text/plain）属于 CORS 简单请求，不发预检；不带 Cookie 与来源页。
    response = await fetch(reportUrl, {
      method: "POST", body: JSON.stringify(report), credentials: "omit", referrerPolicy: "no-referrer", signal: AbortSignal.timeout(timeoutMs),
    });
  } catch {
    throw new Error("网络连接失败，反馈没有发出，请稍后重试");
  }
  if (!response.ok) throw new Error(failureMessages[response.status] ?? "反馈服务暂时不可用，请稍后再试");
  if (response.status === 204) return {};
  const body = (await response.json().catch(() => null)) as { issueNumber?: unknown; issueUrl?: unknown } | null;
  const rawUrl = typeof body?.issueUrl === "string" ? body.issueUrl.trim() : "";
  const match = githubIssueUrlPattern.exec(rawUrl);
  if (!match) return {};
  const parsedNumber = Number(match[1]);
  const issueNumber = typeof body?.issueNumber === "number" && Number.isSafeInteger(body.issueNumber) && body.issueNumber > 0
    ? body.issueNumber
    : Number.isSafeInteger(parsedNumber) && parsedNumber > 0
      ? parsedNumber
      : undefined;
  return { issueNumber, issueUrl: rawUrl };
}

export async function openFeedbackIssueUrl(url: string): Promise<"opened" | "copied" | "blocked"> {
  if (!githubIssueUrlPattern.test(url)) return "blocked";
  const opened = window.open(url, "_blank");
  if (opened) {
    opened.opener = null;
    return "opened";
  }
  if (isTauriShell) return "opened";
  if (!navigator.clipboard?.writeText) return "blocked";
  try {
    await navigator.clipboard.writeText(url);
    return "copied";
  } catch {
    return "blocked";
  }
}

function serverMessage(body: unknown): string {
  const message = (body as { message?: unknown } | null)?.message;
  return typeof message === "string" ? message.slice(0, 300) : "";
}

// 只看同源 /api 的失败响应；readMessage 须在本函数内同步开始读取，调用方之后才会消费响应体。
// 5xx 带上宿主给的请求编号，反馈时能对上诊断日志里的那一行。
function observeResponse(method: string, rawUrl: string, status: number, readMessage: () => Promise<string>, requestId?: string | null) {
  if (status > 0 && status < 400) return;
  let url: URL;
  try {
    url = new URL(rawUrl, location.href);
  } catch {
    return;
  }
  if (url.origin !== location.origin || !url.pathname.startsWith("/api/")) return;
  const request = `${method.toUpperCase()} ${url.pathname}${requestId && /^[0-9a-f]{16}$/.test(requestId) ? `（请求编号 ${requestId}）` : ""}`;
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
    observeResponse(method, url, response.status, async () => serverMessage(await response.clone().json()), response.headers.get("x-coda-request-id"));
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
        if (this.status || failure) {
          observeResponse(request.method, request.url, this.status, async () => failure || serverMessage(xhrBody(this)), this.status >= 500 ? this.getResponseHeader("x-coda-request-id") : null);
        }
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

function watchToasts() {
  return onToastError(message => {
    record("toast", message || "（非文字提示）");
  });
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
  // 页面关闭或切到后台时把未写的前端日志带 keepalive 发出。
  const onPageHide = () => flushSink(true);
  window.addEventListener("pagehide", onPageHide);
  void checkPreviousExit();
  return () => {
    restores.forEach(restore => restore());
    stopRouter();
    app.config.errorHandler = previousHandler;
    window.removeEventListener("error", onError);
    window.removeEventListener("unhandledrejection", onRejection);
    window.removeEventListener("pagehide", onPageHide);
    flushSink(true);
  };
}
