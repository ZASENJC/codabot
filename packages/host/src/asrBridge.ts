import type { HostInput, HostOutput } from "@coda/contracts/hostApi";

type ScopedPath = HostInput<"asr">["input"];
type FileRoot = ScopedPath["root"];
type HostAsrOutput = HostOutput<"asr">;

export const maxAsrOutputTextBytes = 2 * 1024 * 1024;

export interface AsrContext {
  instanceId: string;
  pluginId: string;
  callId: string;
  workspaceId: string | null;
  isOwner: boolean;
  restricted: boolean;
}

export type AsrWireOut =
  | {
    type: "call";
    requestId: string;
    context: AsrContext;
    input: ScopedPath;
    lang?: string;
  }
  | {
    type: "cancel";
    requestId: string;
  };

export type AsrWireIn =
  | { type: "ok"; requestId: string; value: HostAsrOutput }
  | { type: "error"; requestId: string; status: number; code: string; message: string };

export interface AsrCallRequest {
  input: ScopedPath;
  lang?: string;
}

export type AsrHandler = (
  request: AsrCallRequest,
  signal: AbortSignal,
) => Promise<HostAsrOutput>;

export interface BunAsrResponderOptions {
  send: (reply: AsrWireIn) => void | Promise<void>;
  resolveHandler: (context: AsrContext) => AsrHandler | null | undefined;
  maxInFlightCalls?: number;
}

export interface BunAsrResponder {
  receive(frame: unknown): boolean;
  inFlightCount(): number;
  close(): void;
}

const defaultMaxInFlightCalls = 1;
const maxMessageBytes = 512;
const maxRelativePathLength = 4096;
const maxRequestIdLength = 256;
const maxLangLength = 40;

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
const langPattern = /^[A-Za-z]{2,8}(?:-[A-Za-z0-9]{1,8})*$/;

function isPlainObject(raw: unknown): raw is Record<string, unknown> {
  return raw !== null && typeof raw === "object" && !Array.isArray(raw);
}

function isValidRequestId(raw: unknown): raw is string {
  return typeof raw === "string"
    && raw.length > 0
    && raw.length <= maxRequestIdLength
    && !/[\x00-\x1f\x7f]/.test(raw);
}

function isValidScopedPath(raw: unknown): raw is ScopedPath {
  if (!isPlainObject(raw)) return false;
  if (typeof raw.root !== "string" || !fileRootSet.has(raw.root)) return false;
  if (typeof raw.relative !== "string" || raw.relative.length === 0 || raw.relative.length > maxRelativePathLength) return false;
  return scopedRelativePattern.test(raw.relative);
}

function isValidLang(raw: unknown): raw is string | undefined {
  if (raw === undefined) return true;
  return typeof raw === "string"
    && raw.length >= 1
    && raw.length <= maxLangLength
    && langPattern.test(raw);
}

function isValidContext(raw: unknown): raw is AsrContext {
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
    return status === 403 ? "当前宿主回合拒绝该语音转写调用" : "语音转写调用失败";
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
 * Bun-side receiver for Rust `BunAsrBridge`.
 * Validates wire frames, enforces concurrency limits and output text size cap,
 * dispatches to a trusted `AsrHandler`, and aborts immediately on `cancel` frames.
 */
export function createBunAsrResponder(options: BunAsrResponderOptions): BunAsrResponder {
  const maxInFlight = typeof options.maxInFlightCalls === "number"
    && Number.isInteger(options.maxInFlightCalls)
    && options.maxInFlightCalls > 0
    ? options.maxInFlightCalls
    : defaultMaxInFlightCalls;
  const inFlight = new Map<string, AbortController>();
  let closed = false;

  const sendSafe = (reply: AsrWireIn) => {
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
          controller.abort(Object.assign(new Error("ASR call cancelled"), { name: "AbortError", code: "CANCELLED", status: 409 }));
        }
        return true;
      }

      if (frame.type !== "call") return false;

      if (!isValidContext(frame.context)) {
        sendSafe({ type: "error", requestId, status: 400, code: "INVALID_INPUT", message: "Invalid ASR context" });
        return true;
      }
      if (inFlight.has(requestId)) {
        sendSafe({ type: "error", requestId, status: 409, code: "CONFLICT", message: "Duplicate requestId" });
        return true;
      }
      if (inFlight.size >= maxInFlight) {
        sendSafe({ type: "error", requestId, status: 429, code: "BUSY", message: "Too many concurrent ASR calls" });
        return true;
      }
      if (frame.context.restricted === true) {
        sendSafe({ type: "error", requestId, status: 403, code: "FORBIDDEN", message: "ASR call forbidden" });
        return true;
      }
      if (!isValidScopedPath(frame.input) || !isValidLang(frame.lang)) {
        sendSafe({ type: "error", requestId, status: 400, code: "INVALID_INPUT", message: "Invalid ASR call arguments" });
        return true;
      }

      let handler: AsrHandler | null | undefined;
      try {
        handler = options.resolveHandler(frame.context);
      } catch (err) {
        const normalized = normalizeError(err);
        sendSafe({ type: "error", requestId, ...normalized });
        return true;
      }
      if (!handler) {
        sendSafe({ type: "error", requestId, status: 403, code: "FORBIDDEN", message: "No active ASR handler for this context" });
        return true;
      }

      const request: AsrCallRequest = frame.lang === undefined
        ? { input: frame.input }
        : { input: frame.input, lang: frame.lang };
      const controller = new AbortController();
      inFlight.set(requestId, controller);
      void (async () => {
        try {
          const result = await handler(request, controller.signal);
          if (closed || controller.signal.aborted || inFlight.get(requestId) !== controller) return;
          inFlight.delete(requestId);
          if (!isPlainObject(result) || typeof result.text !== "string") {
            sendSafe({ type: "error", requestId, status: 502, code: "BAD_GATEWAY", message: "Invalid ASR response payload" });
            return;
          }
          if (Buffer.byteLength(result.text, "utf8") > maxAsrOutputTextBytes) {
            sendSafe({ type: "error", requestId, status: 413, code: "FRAME_LIMIT", message: "ASR transcription exceeds maximum text size" });
            return;
          }
          sendSafe({ type: "ok", requestId, value: { text: result.text } });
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
        controller.abort(Object.assign(new Error("ASR bridge closed"), { name: "AbortError", code: "CANCELLED", status: 409 }));
      }
      inFlight.clear();
    },
  };
}
