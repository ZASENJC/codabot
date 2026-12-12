import {
  DocApiError,
  type DocCloseResult,
  type DocEvent,
  type DocExportRequest,
  type DocExportResult,
  type DocOpenOptions,
  type DocOpenResult,
  type DocPatchRequest,
  type DocPatchResult,
  type DocRangeRequest,
  type DocSaveRequest,
  type DocSaveResult,
  type DocSearchRequest,
  type DocSearchResult,
  type DocSource,
  type DocTileRequest,
  type DocTransport,
} from "./types";

export interface HttpDocTransportOptions {
  baseUrl?: string;
  getLeaseClientId?: () => string | undefined;
}

interface ApiEnvelope<T> {
  code?: number;
  data?: T;
  message?: string;
}

function buildHeaders(
  getLeaseClientId?: () => string | undefined,
  extra?: Record<string, string>,
): Record<string, string> {
  const headers: Record<string, string> = {
    "x-coda-workspace": "1",
    ...(typeof window !== "undefined" && new URLSearchParams(window.location.search).get("desktop") === "1"
      ? { "x-coda-desktop": "1" }
      : {}),
    ...extra,
  };
  const lease = getLeaseClientId?.();
  if (lease) headers["x-coda-lease"] = lease;
  return headers;
}

async function parseError(res: Response): Promise<DocApiError> {
  let message = `请求失败（HTTP ${res.status}）`;
  let code: string | undefined;
  let data: Record<string, unknown> | undefined;
  try {
    const body = (await res.json()) as ApiEnvelope<Record<string, unknown>>;
    if (body.message) message = body.message;
    if (body.data && typeof body.data === "object") {
      data = body.data;
      if (typeof body.data.code === "string") code = body.data.code;
    }
  } catch {
    // 非 JSON 错误体保留默认文案
  }
  return new DocApiError(res.status, message, code, data);
}

async function decodeTileBitmap(res: Response): Promise<ImageBitmap> {
  const ct = (res.headers.get("content-type") ?? "").toLowerCase();
  if (ct.includes("application/octet-stream")) {
    const width = Number(res.headers.get("x-tile-width") ?? "0");
    const height = Number(res.headers.get("x-tile-height") ?? "0");
    const buf = await res.arrayBuffer();
    if (!Number.isInteger(width) || !Number.isInteger(height) || width <= 0 || height <= 0) {
      throw new DocApiError(500, "光栅 Tile 尺寸头缺失或无效");
    }
    const pixels = new Uint8ClampedArray(buf);
    if (pixels.byteLength !== width * height * 4) {
      throw new DocApiError(500, "光栅 RGBA Tile 字节长度不匹配");
    }
    const imageData = new ImageData(pixels, width, height);
    return createImageBitmap(imageData);
  }
  const blob = await res.blob();
  return createImageBitmap(blob);
}

/** 唯一文档引擎传输实现：走本机回环 HTTP `/api/docs/*`，支持取消信号与 NDJSON 多路复用事件流。 */
export function createHttpDocTransport(options: HttpDocTransportOptions = {}): DocTransport {
  const baseUrl = (options.baseUrl ?? "").replace(/\/+$/, "");
  const { getLeaseClientId } = options;

  async function postJson<T>(path: string, body: unknown, signal?: AbortSignal): Promise<T> {
    const res = await fetch(`${baseUrl}${path}`, {
      method: "POST",
      headers: buildHeaders(getLeaseClientId, { "content-type": "application/json" }),
      body: JSON.stringify(body),
      signal,
    });
    if (!res.ok) throw await parseError(res);
    const envelope = (await res.json()) as ApiEnvelope<T>;
    return envelope.data as T;
  }

  // 多路复用共享单一 `/api/docs/events` NDJSON 长连接：首个订阅者建连，最后一个退订时断连
  const listeners = new Set<(event: DocEvent) => void>();
  let streamController: AbortController | null = null;
  let reconnectTimer: ReturnType<typeof setTimeout> | undefined;
  let backoffMs = 800;
  let streamRunning = false;
  let streamEpoch = 0;

  const dispatchLine = (rawLine: string) => {
    const trimmed = rawLine.trim();
    if (!trimmed) return;
    let parsed: DocEvent;
    try {
      parsed = JSON.parse(trimmed) as DocEvent;
    } catch {
      return;
    }
    for (const listener of [...listeners]) {
      try {
        listener(parsed);
      } catch {
        // 单个监听器异常不中断共享事件流
      }
    }
  };

  const stopSharedStream = () => {
    streamEpoch += 1;
    streamRunning = false;
    if (reconnectTimer) {
      clearTimeout(reconnectTimer);
      reconnectTimer = undefined;
    }
    streamController?.abort();
    streamController = null;
  };

  const startSharedStream = () => {
    if (streamRunning || listeners.size === 0) return;
    const epoch = ++streamEpoch;
    streamRunning = true;
    backoffMs = 800;

    const connect = async () => {
      if (epoch !== streamEpoch || !streamRunning || listeners.size === 0) return;
      const controller = new AbortController();
      streamController = controller;
      let terminal = false;
      try {
        const res = await fetch(`${baseUrl}/api/docs/events`, {
          method: "GET",
          headers: buildHeaders(getLeaseClientId),
          signal: controller.signal,
        });
        if (epoch !== streamEpoch) return;
        if (!res.ok) {
          if (res.status === 400 || res.status === 401 || res.status === 403 || res.status === 404) {
            terminal = true;
          }
          throw new Error(`HTTP ${res.status}`);
        }
        if (!res.body) throw new Error("empty stream body");
        backoffMs = 800;
        const reader = res.body.getReader();
        const decoder = new TextDecoder();
        let carry = "";
        while (epoch === streamEpoch && streamRunning && listeners.size > 0) {
          const { value, done } = await reader.read();
          if (epoch !== streamEpoch) {
            void reader.cancel().catch(() => {});
            break;
          }
          if (done) {
            carry += decoder.decode();
            if (carry) dispatchLine(carry);
            break;
          }
          carry += decoder.decode(value, { stream: true });
          const lines = carry.split("\n");
          carry = lines.pop() ?? "";
          for (const line of lines) {
            dispatchLine(line);
          }
        }
      } catch {
        // 断开或取消后按退避重连（终端 4xx 不重试）
      } finally {
        if (streamController === controller) streamController = null;
        if (epoch !== streamEpoch) return;
        if (terminal) {
          streamRunning = false;
        } else if (streamRunning && listeners.size > 0) {
          reconnectTimer = setTimeout(() => {
            reconnectTimer = undefined;
            void connect();
          }, backoffMs);
          backoffMs = Math.min(backoffMs * 2, 10_000);
        } else {
          streamRunning = false;
        }
      }
    };

    void connect();
  };

  return {
    open(source: DocSource, options?: AbortSignal | DocOpenOptions): Promise<DocOpenResult> {
      const isSignal = options instanceof AbortSignal;
      const signal = isSignal ? options : options?.signal;
      const password = isSignal ? undefined : options?.password;
      return postJson<DocOpenResult>(
        "/api/docs/open",
        { source, password, preview: !isSignal && options?.preview === true },
        signal,
      );
    },

    close(sessionId: string, opts?: { force?: boolean; preview?: boolean }): Promise<DocCloseResult> {
      return postJson<DocCloseResult>("/api/docs/close", {
        sessionId,
        force: Boolean(opts?.force),
        preview: Boolean(opts?.preview),
      });
    },

    async readRange<T = unknown>(req: DocRangeRequest, signal?: AbortSignal): Promise<T | ArrayBuffer> {
      const accept = req.binary ? "application/octet-stream" : "application/json";
      const res = await fetch(`${baseUrl}/api/docs/readRange`, {
        method: "POST",
        headers: buildHeaders(getLeaseClientId, {
          "content-type": "application/json",
          accept,
        }),
        body: JSON.stringify({ sessionId: req.sessionId, range: req.range ?? {} }),
        signal,
      });
      if (!res.ok) throw await parseError(res);
      if (req.binary && (res.headers.get("content-type") ?? "").includes("application/octet-stream")) {
        return res.arrayBuffer();
      }
      const envelope = (await res.json()) as ApiEnvelope<T>;
      return envelope.data as T;
    },

    async fetchTile(
      req: DocTileRequest,
      signal?: AbortSignal,
    ): Promise<{ bitmap: ImageBitmap; revision: string }> {
      const params = new URLSearchParams({
        sessionId: req.sessionId,
        page: String(req.page),
        zoom: String(req.zoom),
        dpr: String(req.dpr),
        tileX: String(req.tileX),
        tileY: String(req.tileY),
      });
      if (req.preview) params.set("preview", "1");
      if (req.format) params.set("format", req.format);
      const res = await fetch(`${baseUrl}/api/docs/tile?${params.toString()}`, {
        method: "GET",
        headers: buildHeaders(getLeaseClientId),
        signal,
      });
      if (!res.ok) throw await parseError(res);
      const revision = res.headers.get("x-doc-revision") ?? "";
      const bitmap = await decodeTileBitmap(res);
      return { bitmap, revision };
    },

    async fetchAsset(sessionId: string, assetId: string, signal?: AbortSignal): Promise<Blob> {
      const params = new URLSearchParams({ sessionId, assetId });
      const res = await fetch(`${baseUrl}/api/docs/asset?${params.toString()}`, {
        method: "GET",
        headers: buildHeaders(getLeaseClientId),
        signal,
      });
      if (!res.ok) throw await parseError(res);
      return res.blob();
    },

    patch(req: DocPatchRequest, signal?: AbortSignal): Promise<DocPatchResult> {
      return postJson<DocPatchResult>("/api/docs/patch", req, signal);
    },

    save(req: DocSaveRequest, signal?: AbortSignal): Promise<DocSaveResult> {
      return postJson<DocSaveResult>("/api/docs/save", req, signal);
    },

    search(req: DocSearchRequest, signal?: AbortSignal): Promise<DocSearchResult> {
      return postJson<DocSearchResult>("/api/docs/search", req, signal);
    },

    async exportDoc(req: DocExportRequest, signal?: AbortSignal): Promise<DocExportResult> {
      const res = await fetch(`${baseUrl}/api/docs/export`, {
        method: "POST",
        headers: buildHeaders(getLeaseClientId, { "content-type": "application/json" }),
        body: JSON.stringify(req),
        signal,
      });
      if (!res.ok) throw await parseError(res);
      const ct = (res.headers.get("content-type") ?? "").toLowerCase();
      if (ct.includes("application/json")) {
        const envelope = (await res.json()) as ApiEnvelope<DocExportResult>;
        return envelope.data ?? {};
      }
      return { blob: await res.blob() };
    },

    subscribe(onEvent: (event: DocEvent) => void): () => void {
      listeners.add(onEvent);
      startSharedStream();
      return () => {
        listeners.delete(onEvent);
        if (listeners.size === 0) {
          stopSharedStream();
        }
      };
    },
  };
}
