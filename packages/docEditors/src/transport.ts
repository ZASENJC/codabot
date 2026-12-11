import {
  DocApiError,
  type DocCloseResult,
  type DocEvent,
  type DocExportRequest,
  type DocExportResult,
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
    "x-coda-app": "1",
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

  return {
    open(source: DocSource, signal?: AbortSignal): Promise<DocOpenResult> {
      return postJson<DocOpenResult>("/api/docs/open", { source }, signal);
    },

    close(sessionId: string, opts?: { force?: boolean }): Promise<DocCloseResult> {
      return postJson<DocCloseResult>("/api/docs/close", {
        sessionId,
        force: Boolean(opts?.force),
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
      let stopped = false;
      let controller: AbortController | null = null;
      let reconnectTimer: ReturnType<typeof setTimeout> | undefined;
      let backoffMs = 800;

      const connect = async () => {
        if (stopped) return;
        controller = new AbortController();
        try {
          const res = await fetch(`${baseUrl}/api/docs/events`, {
            method: "GET",
            headers: buildHeaders(getLeaseClientId),
            signal: controller.signal,
          });
          if (!res.ok || !res.body) throw new Error(`HTTP ${res.status}`);
          backoffMs = 800;
          const reader = res.body.getReader();
          const decoder = new TextDecoder();
          let carry = "";
          while (!stopped) {
            const { value, done } = await reader.read();
            if (done) break;
            carry += decoder.decode(value, { stream: true });
            const lines = carry.split("\n");
            carry = lines.pop() ?? "";
            for (const line of lines) {
              const trimmed = line.trim();
              if (!trimmed) continue;
              try {
                onEvent(JSON.parse(trimmed) as DocEvent);
              } catch {
                // 忽略心跳空行或无法解析帧
              }
            }
          }
        } catch {
          // 断开或取消后按退避重连
        } finally {
          controller = null;
          if (!stopped) {
            reconnectTimer = setTimeout(connect, backoffMs);
            backoffMs = Math.min(backoffMs * 2, 10_000);
          }
        }
      };

      void connect();

      return () => {
        stopped = true;
        if (reconnectTimer) clearTimeout(reconnectTimer);
        controller?.abort();
      };
    },
  };
}
