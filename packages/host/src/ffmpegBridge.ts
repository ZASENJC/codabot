import type { HostInput } from "@coda/contracts/hostApi";

type ScopedPath = HostInput<"ffmpeg">["inputs"][number];
type FileRoot = ScopedPath["root"];

export type FfmpegOperation = HostInput<"ffmpeg">["operation"];

export interface FfmpegContext {
  instanceId: string;
  pluginId: string;
  callId: string;
  workspaceId: string | null;
  isOwner: boolean;
  restricted: boolean;
}

export type FfmpegWireOut =
  | {
    type: "call";
    requestId: string;
    context: FfmpegContext;
    operation: FfmpegOperation;
    inputs: ScopedPath[];
    outputs: ScopedPath[];
    options: Record<string, unknown>;
  }
  | {
    type: "cancel";
    requestId: string;
  };

export type FfmpegWireIn =
  | { type: "ok"; requestId: string; value: unknown }
  | { type: "error"; requestId: string; status: number; code: string; message: string };

export interface FfmpegCallRequest {
  operation: FfmpegOperation;
  inputs: ScopedPath[];
  outputs: ScopedPath[];
  options: Record<string, unknown>;
}

export type FfmpegHandler = (
  request: FfmpegCallRequest,
  signal: AbortSignal,
) => Promise<unknown>;

export interface BunFfmpegResponderOptions {
  send: (reply: FfmpegWireIn) => void | Promise<void>;
  resolveHandler: (context: FfmpegContext) => FfmpegHandler | null | undefined;
  maxInFlightCalls?: number;
}

export interface BunFfmpegResponder {
  receive(frame: unknown): boolean;
  inFlightCount(): number;
  close(): void;
}

const defaultMaxInFlightCalls = 4;
const maxMessageBytes = 512;
const maxRelativePathLength = 4096;
const maxRequestIdLength = 256;

const fileRootSet: ReadonlySet<string> = new Set<FileRoot>([
  "workspace",
  "bot",
  "shared",
  "assets",
  "skills",
  "pluginData",
  "temporary",
]);

const scopedRelativePattern = /^(?!\/)(?!.*[\\:\x00])(?!.*(?:^|\/)\.\.(?:\/|$)).*$/;

function isPlainObject(raw: unknown): raw is Record<string, unknown> {
  return raw !== null && typeof raw === "object" && !Array.isArray(raw);
}

function isValidRequestId(raw: unknown): raw is string {
  return typeof raw === "string"
    && raw.length > 0
    && raw.length <= maxRequestIdLength
    && !/[\x00-\x1f\x7f]/.test(raw);
}

function isValidOperation(raw: unknown): raw is FfmpegOperation {
  return raw === "probe" || raw === "run";
}

function isValidScopedPath(raw: unknown, allowEmptyRelative: boolean): raw is ScopedPath {
  if (!isPlainObject(raw)) return false;
  if (typeof raw.root !== "string" || !fileRootSet.has(raw.root)) return false;
  if (typeof raw.relative !== "string" || raw.relative.length > maxRelativePathLength) return false;
  if (!allowEmptyRelative && raw.relative.length === 0) return false;
  return scopedRelativePattern.test(raw.relative);
}

function isValidScopedPathArray(raw: unknown, allowEmptyRelative: boolean): raw is ScopedPath[] {
  return Array.isArray(raw) && raw.every(item => isValidScopedPath(item, allowEmptyRelative));
}

function isValidContext(raw: unknown): raw is FfmpegContext {
  if (!isPlainObject(raw)) return false;
  return typeof raw.instanceId === "string" && raw.instanceId.length > 0
    && typeof raw.pluginId === "string" && raw.pluginId.length > 0
    && typeof raw.callId === "string" && raw.callId.length > 0
    && (raw.workspaceId === null || typeof raw.workspaceId === "string")
    && typeof raw.isOwner === "boolean"
    && typeof raw.restricted === "boolean";
}

function sanitizeErrorMessage(raw: string, status: number): string {
  const firstLine = raw.split(/\r?\n/).map(s => s.trim()).find(Boolean) ?? "";
  const lower = firstLine.toLowerCase();
  if (
    !firstLine
    || lower.includes("begin private key")
    || lower.includes("authorization:")
    || lower.includes("x-api-key")
    || lower.includes("cookie:")
  ) {
    return status === 403 ? "当前宿主回合拒绝该 FFmpeg 调用" : "FFmpeg 调用失败";
  }
  const redacted = firstLine
    .replace(/\b(Bearer|Basic)\s+\S+/gi, "$1 [REDACTED]")
    .replace(/\b(sk-[A-Za-z0-9_-]{8,}|ghp_[A-Za-z0-9]{10,}|xox[bp]-[A-Za-z0-9-]{10,})\b/g, "[REDACTED]")
    .replace(/\beyJ[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{6,}\b/g, "[REDACTED]")
    .replace(/(?:\/(?:Users|home|Volumes|var|private|opt|tmp)\/[^\s,;:'"()]+|[A-Za-z]:[\\/][^\s,;:'"()]+)/g, "[PATH]");
  const encoder = new TextEncoder();
  let out = "";
  let totalBytes = 0;
  for (const ch of redacted) {
    const codePoint = ch.codePointAt(0) ?? 0;
    const safeCh = codePoint >= 0xd800 && codePoint <= 0xdfff ? "\uFFFD" : ch;
    const chBytes = encoder.encode(safeCh).length;
    if (totalBytes + chBytes > maxMessageBytes) break;
    out += safeCh;
    totalBytes += chBytes;
  }
  return out;
}

function normalizeError(err: unknown): { status: number; code: string; message: string } {
  const record = (err && typeof err === "object" ? err : {}) as {
    status?: unknown;
    code?: unknown;
    message?: unknown;
    name?: unknown;
  };
  const isTimeout = record.name === "TimeoutError" || record.code === "TIMEOUT" || record.code === "ETIMEDOUT";
  const isAbort = !isTimeout && (record.name === "AbortError" || record.code === "ABORT_ERR" || record.code === "CANCELLED");
  const rawStatus = typeof record.status === "number" && Number.isInteger(record.status) && record.status >= 400 && record.status <= 599
    ? record.status
    : isTimeout ? 504 : isAbort ? 409 : 500;
  const rawCode = typeof record.code === "string" && record.code.trim().length > 0 && record.code.trim().length <= 256 && !/[\x00-\x1f\x7f]/.test(record.code)
    ? record.code.trim()
    : isTimeout ? "TIMEOUT"
      : isAbort ? "CANCELLED"
        : rawStatus === 400 ? "INVALID_INPUT"
          : rawStatus === 403 ? "FORBIDDEN"
            : rawStatus === 404 ? "NOT_FOUND"
              : rawStatus === 409 ? "CONFLICT"
                : rawStatus === 413 ? "FRAME_LIMIT"
                  : rawStatus === 424 ? "FAILED_DEPENDENCY"
                    : rawStatus === 429 ? "BUSY"
                      : rawStatus === 502 ? "BAD_GATEWAY"
                        : rawStatus === 503 ? "SERVICE_UNAVAILABLE"
                          : rawStatus === 504 ? "TIMEOUT"
                            : "UPSTREAM_ERROR";
  const rawMessage = typeof record.message === "string" ? record.message : "";
  return {
    status: rawStatus,
    code: rawCode,
    message: sanitizeErrorMessage(rawMessage, rawStatus),
  };
}

/**
 * Bun-side receiver for Rust `BunFfmpegBridge`.
 * Validates wire frames, enforces concurrency limits and restricted-turn blocking,
 * dispatches to a trusted `FfmpegHandler`, and aborts immediately on `cancel` frames.
 */
export function createBunFfmpegResponder(options: BunFfmpegResponderOptions): BunFfmpegResponder {
  const maxInFlight = typeof options.maxInFlightCalls === "number"
    && Number.isInteger(options.maxInFlightCalls)
    && options.maxInFlightCalls > 0
    ? options.maxInFlightCalls
    : defaultMaxInFlightCalls;
  const inFlight = new Map<string, AbortController>();
  let closed = false;

  const sendSafe = (reply: FfmpegWireIn) => {
    if (closed) return;
    void Promise.resolve(options.send(reply)).catch(() => {});
  };

  return {
    receive(frame: unknown): boolean {
      if (closed || !isPlainObject(frame)) return false;
      const requestId = frame.requestId;
      if (!isValidRequestId(requestId)) return false;

      if (frame.type === "cancel") {
        const controller = inFlight.get(requestId);
        if (controller) {
          inFlight.delete(requestId);
          controller.abort(Object.assign(new Error("FFmpeg call cancelled"), { name: "AbortError", code: "CANCELLED", status: 409 }));
        }
        return true;
      }

      if (frame.type !== "call") return false;

      if (!isValidContext(frame.context)) {
        sendSafe({ type: "error", requestId, status: 400, code: "INVALID_INPUT", message: "Invalid FFmpeg context" });
        return true;
      }
      if (inFlight.has(requestId)) {
        sendSafe({ type: "error", requestId, status: 409, code: "CONFLICT", message: "Duplicate requestId" });
        return true;
      }
      if (inFlight.size >= maxInFlight) {
        sendSafe({ type: "error", requestId, status: 429, code: "BUSY", message: "Too many concurrent FFmpeg calls" });
        return true;
      }
      if (frame.context.restricted === true) {
        sendSafe({ type: "error", requestId, status: 403, code: "FORBIDDEN", message: "FFmpeg call forbidden" });
        return true;
      }
      if (
        !isValidOperation(frame.operation)
        || !isValidScopedPathArray(frame.inputs, false)
        || !isValidScopedPathArray(frame.outputs, frame.operation === "run")
        || !isPlainObject(frame.options)
      ) {
        sendSafe({ type: "error", requestId, status: 400, code: "INVALID_INPUT", message: "Invalid FFmpeg call arguments" });
        return true;
      }

      let handler: FfmpegHandler | null | undefined;
      try {
        handler = options.resolveHandler(frame.context);
      } catch (err) {
        const normalized = normalizeError(err);
        sendSafe({ type: "error", requestId, ...normalized });
        return true;
      }
      if (!handler) {
        sendSafe({ type: "error", requestId, status: 403, code: "FORBIDDEN", message: "No active FFmpeg handler for this context" });
        return true;
      }

      const request: FfmpegCallRequest = {
        operation: frame.operation,
        inputs: frame.inputs,
        outputs: frame.outputs,
        options: frame.options,
      };
      const controller = new AbortController();
      inFlight.set(requestId, controller);
      void (async () => {
        try {
          const value = await handler(request, controller.signal);
          if (closed || controller.signal.aborted || inFlight.get(requestId) !== controller) return;
          inFlight.delete(requestId);
          sendSafe({ type: "ok", requestId, value: value === undefined ? null : value });
        } catch (err) {
          if (closed || controller.signal.aborted || inFlight.get(requestId) !== controller) return;
          inFlight.delete(requestId);
          const normalized = normalizeError(err);
          sendSafe({ type: "error", requestId, ...normalized });
        }
      })();
      return true;
    },
    inFlightCount() {
      return inFlight.size;
    },
    close() {
      if (closed) return;
      closed = true;
      for (const controller of inFlight.values()) {
        controller.abort(Object.assign(new Error("FFmpeg bridge closed"), { name: "AbortError", code: "CANCELLED", status: 409 }));
      }
      inFlight.clear();
    },
  };
}
