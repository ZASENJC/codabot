import { isWeb } from "./host";
import { isCloudRelay, isDesktop } from "./platform";

// 桌面回环常驻流多路复用（对应 crates/codaCore/src/gateway/streamMux.rs）：
// 桌面 WebView 对 http://127.0.0.1:<port> 仅走 HTTP/1.1 且受同源 6 并发连接上限约束。
// 本模块在入口最早阶段接管同源只读常驻流 GET 请求（fetch 与 EventSource），复用单一 WebSocket（/_coda/streamMux）传输，
// 让后台保活页面可维持任意数量常驻事件流而不挤占普通接口的 HTTP/1.1 连接池；握手不支持或失败时自动回退原生实现。
// ACT: 仅在桌面明文回环（isDesktop && http:）启用；线上 Web 与云端接力本身走 HTTPS / HTTP/2，不启用此层。

const muxEndpointPath = "/_coda/streamMux";
const muxPathPattern = /^\/api\/.+\/(?:events|stream)\/?$|^\/api\/desktop\/musicPulse\/?$/i;
const muxConnectTimeoutMs = 5_000;
const maxBufferedBytes = 4 * 1024 * 1024;
const muxFallbackCooldownMs = 30_000;
const defaultEventSourceRetryMs = 3_000;
const nullBodyStatuses = new Set([101, 204, 205, 304]);

const nativeFetch = globalThis.fetch.bind(globalThis);
const NativeEventSource = globalThis.EventSource;

type MuxHeadMessage = {
  type: "head";
  id: number;
  status: number;
  headers?: [string, string][];
};

type MuxEndMessage = {
  type: "end";
  id: number;
};

type MuxErrorMessage = {
  type: "error";
  id: number;
  message?: string;
};

type MuxPongMessage = {
  type: "pong";
};

type MuxServerMessage = MuxHeadMessage | MuxEndMessage | MuxErrorMessage | MuxPongMessage;

type StreamRecord = {
  resolveHead: ((response: Response) => void) | null;
  rejectHead: ((reason: unknown) => void) | null;
  controller: ReadableStreamDefaultController<Uint8Array> | null;
  closed: boolean;
  cleanup: () => void;
};

let socket: WebSocket | null = null;
let connecting: Promise<WebSocket> | null = null;
let fallbackUntil = 0;
let nextStreamId = 1;
const activeStreams = new Map<number, StreamRecord>();

function allocStreamId(): number {
  for (let attempt = 0; attempt < 1024; attempt++) {
    const id = nextStreamId;
    nextStreamId = nextStreamId >= 0x7fff_ffff ? 1 : nextStreamId + 1;
    if (!activeStreams.has(id)) return id;
  }
  throw new TypeError("复用事件流数量超出上限");
}

function sendControl(ws: WebSocket | null, payload: object) {
  if (!ws || ws.readyState !== WebSocket.OPEN) return;
  try {
    ws.send(JSON.stringify(payload));
  } catch {
    // 断线由 onclose 统一清理全部虚拟流。
  }
}

function failAllStreams(reason: Error) {
  const entries = [...activeStreams.entries()];
  activeStreams.clear();
  for (const [, entry] of entries) {
    entry.closed = true;
    entry.cleanup();
    if (entry.rejectHead) {
      const reject = entry.rejectHead;
      entry.resolveHead = null;
      entry.rejectHead = null;
      reject(reason);
    } else if (entry.controller) {
      const controller = entry.controller;
      entry.controller = null;
      try { controller.error(reason); } catch { /* 流已被消费方关闭或取消 */ }
    }
  }
}

function handleServerText(raw: string) {
  let msg: MuxServerMessage;
  try {
    msg = JSON.parse(raw) as MuxServerMessage;
  } catch {
    return;
  }
  if (!msg || typeof msg !== "object" || msg.type === "pong") return;
  const entry = activeStreams.get(msg.id);
  if (!entry || entry.closed) return;

  if (msg.type === "head") {
    const resolve = entry.resolveHead;
    const reject = entry.rejectHead;
    entry.resolveHead = null;
    entry.rejectHead = null;
    if (!resolve || !reject) return;

    const status = Number(msg.status);
    if (!Number.isInteger(status) || status < 200 || status > 599) {
      entry.closed = true;
      activeStreams.delete(msg.id);
      entry.cleanup();
      reject(new TypeError("无效的响应状态码"));
      return;
    }

    const headers = new Headers();
    if (Array.isArray(msg.headers)) {
      for (const pair of msg.headers) {
        if (Array.isArray(pair) && typeof pair[0] === "string" && typeof pair[1] === "string") {
          try { headers.append(pair[0], pair[1]); } catch { /* 忽略浏览器禁止的响应头 */ }
        }
      }
    }

    if (nullBodyStatuses.has(status)) {
      entry.closed = true;
      activeStreams.delete(msg.id);
      entry.cleanup();
      resolve(new Response(null, { status, headers }));
      return;
    }

    const streamId = msg.id;
    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        entry.controller = controller;
      },
      cancel() {
        if (entry.closed) return;
        entry.closed = true;
        entry.controller = null;
        activeStreams.delete(streamId);
        entry.cleanup();
        sendControl(socket, { type: "close", id: streamId });
      },
    }, { highWaterMark: maxBufferedBytes, size: chunk => chunk?.byteLength ?? 0 });
    resolve(new Response(body, { status, headers }));
    return;
  }

  if (msg.type === "end") {
    entry.closed = true;
    activeStreams.delete(msg.id);
    entry.cleanup();
    if (entry.rejectHead) {
      const reject = entry.rejectHead;
      entry.resolveHead = null;
      entry.rejectHead = null;
      reject(new TypeError("Load failed"));
    } else if (entry.controller) {
      const controller = entry.controller;
      entry.controller = null;
      try { controller.close(); } catch { /* 已关闭 */ }
    }
    return;
  }

  if (msg.type === "error") {
    const error = new TypeError(msg.message || "Load failed");
    entry.closed = true;
    activeStreams.delete(msg.id);
    entry.cleanup();
    if (entry.rejectHead) {
      const reject = entry.rejectHead;
      entry.resolveHead = null;
      entry.rejectHead = null;
      reject(error);
    } else if (entry.controller) {
      const controller = entry.controller;
      entry.controller = null;
      try { controller.error(error); } catch { /* 已关闭 */ }
    }
  }
}

function handleServerBinary(buffer: ArrayBuffer) {
  if (buffer.byteLength < 4) return;
  const id = new DataView(buffer).getUint32(0, false);
  const entry = activeStreams.get(id);
  if (!entry || entry.closed || !entry.controller) return;
  if (buffer.byteLength === 4) return;
  try {
    // 单流消费过慢时只中断该流，其他订阅继续复用连接。
    if (buffer.byteLength - 4 <= (entry.controller.desiredSize ?? 0)) {
      entry.controller.enqueue(new Uint8Array(buffer, 4));
      return;
    }
    entry.controller.error(new TypeError("事件流积压过多，请重新连接"));
  } catch {
    // 消费方已关闭或取消。
  }
  entry.closed = true;
  entry.controller = null;
  activeStreams.delete(id);
  entry.cleanup();
  sendControl(socket, { type: "close", id });
}

function ensureSocket(): Promise<WebSocket> {
  if (socket && socket.readyState === WebSocket.OPEN) {
    return Promise.resolve(socket);
  }
  if (socket) {
    // 旧连接可能仍在 CLOSING。切换前先结束旧订阅，迟到的 onclose 不能清掉新流。
    socket = null;
    failAllStreams(new TypeError("事件流复用通道已断开"));
  }
  if (connecting) return connecting;

  const wsUrl = `ws://${window.location.host}${muxEndpointPath}`;
  const promise = new Promise<WebSocket>((resolve, reject) => {
    let settled = false;
    let ws: WebSocket;
    try {
      ws = new WebSocket(wsUrl);
    } catch (error) {
      fallbackUntil = Date.now() + muxFallbackCooldownMs;
      reject(error);
      return;
    }
    ws.binaryType = "arraybuffer";

    const detach = () => {
      ws.onopen = null;
      ws.onmessage = null;
      ws.onerror = null;
      ws.onclose = null;
    };

    const timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      detach();
      fallbackUntil = Date.now() + muxFallbackCooldownMs;
      try { ws.close(); } catch { /* 忽略 */ }
      reject(new TypeError("复用通道连接超时"));
    }, muxConnectTimeoutMs);

    ws.onopen = () => {
      clearTimeout(timer);
      if (settled) {
        detach();
        try { ws.close(); } catch { /* 忽略 */ }
        return;
      }
      fallbackUntil = 0;
      socket = ws;
      settled = true;
      resolve(ws);
    };

    ws.onmessage = event => {
      if (socket !== ws) return;
      if (typeof event.data === "string") {
        handleServerText(event.data);
      } else if (event.data instanceof ArrayBuffer) {
        handleServerBinary(event.data);
      }
    };

    ws.onerror = () => {
      // onclose 会紧随其后触发统一清理与 reject。
    };

    ws.onclose = () => {
      clearTimeout(timer);
      detach();
      if (!settled) {
        settled = true;
        fallbackUntil = Date.now() + muxFallbackCooldownMs;
        reject(new TypeError("复用通道握手失败"));
        return;
      }
      if (socket === ws) {
        socket = null;
        failAllStreams(new TypeError("事件流复用通道已断开"));
      }
    };
  });

  const wrapped = promise.finally(() => {
    if (connecting === wrapped) connecting = null;
  });
  connecting = wrapped;
  return wrapped;
}

function abortError(signal?: AbortSignal | null): Error {
  const reason = signal?.reason;
  if (reason instanceof Error) return reason;
  if (typeof DOMException === "function") {
    return new DOMException("The operation was aborted.", "AbortError");
  }
  return Object.assign(new Error("The operation was aborted."), { name: "AbortError" });
}

function isMuxCandidate(input: Parameters<typeof fetch>[0], init?: RequestInit): { path: string; headers: Record<string, string>; signal?: AbortSignal } | null {
  const method = (init?.method ?? (input instanceof Request ? input.method : "GET")).toUpperCase();
  if (method !== "GET") return null;
  if (init?.body != null || (input instanceof Request && input.body != null)) return null;

  const rawUrl = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
  let url: URL;
  try {
    url = new URL(rawUrl, window.location.href);
  } catch {
    return null;
  }
  if (url.origin !== window.location.origin) return null;
  if (url.pathname.includes("%") || url.pathname.includes("\\") || url.pathname.split("/").some(part => part === "." || part === "..")) {
    return null;
  }
  if (!muxPathPattern.test(url.pathname)) return null;

  const headerSource = init?.headers ?? (input instanceof Request ? input.headers : undefined);
  const headers: Record<string, string> = {};
  if (headerSource) {
    new Headers(headerSource).forEach((value, key) => {
      headers[key] = value;
    });
  }
  const signal = init?.signal ?? (input instanceof Request ? input.signal : undefined);
  return { path: `${url.pathname}${url.search}`, headers, signal };
}

async function openMuxStream(ws: WebSocket, path: string, headers: Record<string, string>, signal?: AbortSignal): Promise<Response> {
  if (signal?.aborted) throw abortError(signal);
  if (ws.readyState !== WebSocket.OPEN) throw new TypeError("复用通道不可用");

  const id = allocStreamId();
  return new Promise<Response>((resolve, reject) => {
    let entry: StreamRecord;
    const onAbort = () => {
      if (entry.closed) return;
      entry.closed = true;
      activeStreams.delete(id);
      entry.cleanup();
      sendControl(socket, { type: "close", id });
      const err = abortError(signal);
      if (entry.rejectHead) {
        const rejectPending = entry.rejectHead;
        entry.resolveHead = null;
        entry.rejectHead = null;
        rejectPending(err);
      } else if (entry.controller) {
        const controller = entry.controller;
        entry.controller = null;
        try { controller.error(err); } catch { /* 流已关闭 */ }
      }
    };

    entry = {
      resolveHead: resolve,
      rejectHead: reject,
      controller: null,
      closed: false,
      cleanup: () => {
        signal?.removeEventListener("abort", onAbort);
      },
    };
    activeStreams.set(id, entry);
    signal?.addEventListener("abort", onAbort, { once: true });

    try {
      ws.send(JSON.stringify({ type: "open", id, path, headers }));
    } catch (error) {
      entry.closed = true;
      activeStreams.delete(id);
      entry.cleanup();
      reject(error instanceof Error ? error : new TypeError("Load failed"));
    }
  });
}

async function muxFetch(input: Parameters<typeof fetch>[0], init?: RequestInit): Promise<Response> {
  const candidate = Date.now() >= fallbackUntil ? isMuxCandidate(input, init) : null;
  if (!candidate) return nativeFetch(input, init);

  if (candidate.signal?.aborted) throw abortError(candidate.signal);
  let ws: WebSocket;
  try {
    ws = await ensureSocket();
  } catch {
    if (candidate.signal?.aborted) throw abortError(candidate.signal);
    // 只在握手失败、尚未发送 open 时回退，绝不重复已发出的请求。
    return nativeFetch(input, init);
  }
  return openMuxStream(ws, candidate.path, candidate.headers, candidate.signal);
}

// 兼容原生 EventSource 的最小子集（供 /api/ffmpeg/events 与 /api/desktop/musicPulse 走同一复用通道）。
class MuxEventSource extends EventTarget {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSED = 2;
  readonly CONNECTING = 0;
  readonly OPEN = 1;
  readonly CLOSED = 2;

  readonly url: string;
  readonly withCredentials: boolean;
  readyState: number = MuxEventSource.CONNECTING;
  onopen: ((this: EventSource, ev: Event) => unknown) | null = null;
  onmessage: ((this: EventSource, ev: MessageEvent) => unknown) | null = null;
  onerror: ((this: EventSource, ev: Event) => unknown) | null = null;

  private controller: AbortController | null = null;
  private retryTimer: ReturnType<typeof setTimeout> | undefined;
  private retryMs = defaultEventSourceRetryMs;
  private lastEventId = "";

  constructor(url: string | URL, eventSourceInitDict?: EventSourceInit) {
    super();
    const resolved = new URL(String(url), window.location.href);
    this.url = resolved.href;
    this.withCredentials = Boolean(eventSourceInitDict?.withCredentials);
    void this.connect();
  }

  private emit(type: "open" | "error", event: Event) {
    if (type === "open") this.onopen?.call(this as unknown as EventSource, event);
    else this.onerror?.call(this as unknown as EventSource, event);
    this.dispatchEvent(event);
  }

  private emitMessage(eventType: string, data: string) {
    const event = new MessageEvent(eventType, {
      data,
      lastEventId: this.lastEventId,
      origin: window.location.origin,
    });
    if (eventType === "message") {
      this.onmessage?.call(this as unknown as EventSource, event);
    }
    this.dispatchEvent(event);
  }

  private scheduleReconnect() {
    if (this.readyState === MuxEventSource.CLOSED) return;
    this.readyState = MuxEventSource.CONNECTING;
    this.emit("error", new Event("error"));
    if (this.readyState === MuxEventSource.CLOSED) return;
    clearTimeout(this.retryTimer);
    this.retryTimer = setTimeout(() => {
      this.retryTimer = undefined;
      if (this.readyState !== MuxEventSource.CLOSED) void this.connect();
    }, this.retryMs);
  }

  private async connect() {
    if (this.readyState === MuxEventSource.CLOSED) return;
    this.controller?.abort();
    const controller = new AbortController();
    this.controller = controller;
    const headers: Record<string, string> = {
      Accept: "text/event-stream",
      "Cache-Control": "no-cache",
    };
    if (this.lastEventId) headers["Last-Event-ID"] = this.lastEventId;

    try {
      const response = await muxFetch(this.url, { headers, signal: controller.signal });
      if (this.readyState === MuxEventSource.CLOSED || controller.signal.aborted) return;
      const contentType = response.headers.get("content-type")?.toLowerCase() ?? "";
      if (response.status !== 200 || !contentType.includes("text/event-stream") || !response.body) {
        // 与规范一致：非 200 或非 text/event-stream 永久失败（CLOSED），由调用方决定是否停止。
        void response.body?.cancel().catch(() => {});
        this.readyState = MuxEventSource.CLOSED;
        this.emit("error", new Event("error"));
        return;
      }

      this.readyState = MuxEventSource.OPEN;
      this.emit("open", new Event("open"));

      const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
      let pending = "";
      let eventType = "message";
      let dataLines: string[] = [];
      let hasData = false;

      const dispatchBuffered = () => {
        if (hasData) {
          this.emitMessage(eventType || "message", dataLines.join("\n"));
        }
        eventType = "message";
        dataLines = [];
        hasData = false;
      };

      try {
        while (this.readyState !== MuxEventSource.CLOSED) {
          const { value, done } = await reader.read();
          if (done) break;
          pending += value;
          const carryCr = pending.endsWith("\r");
          const chunk = carryCr ? pending.slice(0, -1) : pending;
          const lines = chunk.split(/\r\n|\r|\n/);
          pending = (lines.pop() ?? "") + (carryCr ? "\r" : "");
          for (const line of lines) {
            if (line === "") {
              dispatchBuffered();
              continue;
            }
            if (line.startsWith(":")) continue;
            const colon = line.indexOf(":");
            const field = colon >= 0 ? line.slice(0, colon) : line;
            let fieldValue = colon >= 0 ? line.slice(colon + 1) : "";
            if (fieldValue.startsWith(" ")) fieldValue = fieldValue.slice(1);
            if (field === "data") {
              dataLines.push(fieldValue);
              hasData = true;
            } else if (field === "event") {
              eventType = fieldValue;
            } else if (field === "id" && !fieldValue.includes("\0")) {
              this.lastEventId = fieldValue;
            } else if (field === "retry" && /^\d+$/.test(fieldValue)) {
              const parsed = Number(fieldValue);
              if (Number.isSafeInteger(parsed)) this.retryMs = Math.min(30_000, Math.max(500, parsed));
            }
          }
        }
      } finally {
        await reader.cancel().catch(() => {});
      }
      if (this.readyState !== MuxEventSource.CLOSED && !controller.signal.aborted) {
        this.scheduleReconnect();
      }
    } catch {
      if (this.readyState !== MuxEventSource.CLOSED && !controller.signal.aborted) {
        this.scheduleReconnect();
      }
    }
  }

  close() {
    if (this.readyState === MuxEventSource.CLOSED) return;
    this.readyState = MuxEventSource.CLOSED;
    clearTimeout(this.retryTimer);
    this.retryTimer = undefined;
    this.controller?.abort();
    this.controller = null;
  }
}

function shouldMuxEventSource(url: string | URL): boolean {
  if (Date.now() < fallbackUntil) return false;
  try {
    const resolved = new URL(String(url), window.location.href);
    return resolved.origin === window.location.origin && muxPathPattern.test(resolved.pathname);
  } catch {
    return false;
  }
}

const muxEnabled = typeof window !== "undefined"
  && typeof WebSocket === "function"
  && isDesktop
  && !isWeb
  && !isCloudRelay
  && window.location.protocol === "http:";

if (muxEnabled) {
  globalThis.fetch = Object.assign(muxFetch, { preconnect: nativeFetch.preconnect }) as typeof fetch;
  if (typeof NativeEventSource === "function") {
    const WrappedEventSource = new Proxy(NativeEventSource, {
      construct(target, args, newTarget) {
        const [url, init] = args as [string | URL, EventSourceInit | undefined];
        if (shouldMuxEventSource(url)) {
          return new MuxEventSource(url, init);
        }
        return Reflect.construct(target, args, newTarget);
      },
    });
    globalThis.EventSource = WrappedEventSource;
  }
}
