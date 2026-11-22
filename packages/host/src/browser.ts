import type { HostInput } from "@coda/contracts/hostApi";

export type BrowserActionName = HostInput<"browser">["action"];

export const browserActions = [
  "open",
  "navigate",
  "snapshot",
  "read",
  "click",
  "hover",
  "type",
  "pressKey",
  "scroll",
  "screenshot",
  "tabs",
  "newTab",
  "selectTab",
  "closeTab",
  "close",
] as const satisfies readonly BrowserActionName[];

const browserActionSet: ReadonlySet<string> = new Set(browserActions);

// 截圖序列化上限低於 3 MiB maxWire，保留充足餘裕避免撐爆控制通道（與 Rust codaHost 一致）。
export const maxBrowserScreenshotWireBytes = 2_306_867;

const forbiddenGuestArgKeys = new Set(["executablePath", "allowPrivateNetwork"]);

export function isAllowedBrowserAction(action: string): action is BrowserActionName {
  return browserActionSet.has(action);
}

export function assertBrowserGuestArgsSafe(args: Record<string, unknown>): void {
  for (const key of Object.keys(args)) {
    if (forbiddenGuestArgKeys.has(key)) {
      throw Object.assign(
        new Error("宿主托管的浏览器配置项不可由插件参数覆盖"),
        { code: "INVALID_INPUT", status: 400 },
      );
    }
  }
}

export function assertBrowserWireSizeWithinLimit(
  action: BrowserActionName,
  value: unknown,
  maxBytes = maxBrowserScreenshotWireBytes,
): void {
  if (action !== "screenshot") return;
  const serialized = JSON.stringify(value);
  if (serialized === undefined || Buffer.byteLength(serialized, "utf8") > maxBytes) {
    throw Object.assign(
      new Error("浏览器截图体积超出通道安全上限，请缩小页面区域后重试"),
      { code: "FRAME_LIMIT", status: 413 },
    );
  }
}

export type BrowserHandler = (
  action: BrowserActionName,
  session: string | undefined,
  args: Record<string, unknown>,
  signal: AbortSignal,
) => Promise<unknown>;

export interface BrowserContext {
  instanceId: string;
  pluginId: string;
  callId: string;
  workspaceId: string | null;
  ownerSessionId: string;
  isOwner: boolean;
  restricted: boolean;
  mobile: boolean;
}

export type BrowserWireOut =
  | {
    type: "call";
    requestId: string;
    context: BrowserContext;
    action: BrowserActionName;
    session?: string;
    args: Record<string, unknown>;
  }
  | {
    type: "cancel";
    requestId: string;
  };

export type BrowserWireIn =
  | { type: "ok"; requestId: string; value: unknown }
  | { type: "error"; requestId: string; status: number; code: string; message: string };

const maxInFlightCalls = 16;
const maxMessageBytes = 512;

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
    return status === 403 ? "当前宿主回合拒绝该浏览器调用" : "浏览器调用失败";
  }
  const redacted = firstLine
    .replace(/\b(Bearer|Basic)\s+\S+/gi, "$1 [REDACTED]")
    .replace(/\b(sk-[A-Za-z0-9_-]{8,}|ghp_[A-Za-z0-9]{10,}|xox[bp]-[A-Za-z0-9-]{10,})\b/g, "[REDACTED]")
    .replace(/\beyJ[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{6,}\b/g, "[REDACTED]")
    .replace(/(?:\/(?:Users|home|Volumes|var|private|opt)\/[^\s,;:'"()]+|[A-Za-z]:[\\/][^\s,;:'"()]+)/g, "[PATH]");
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
                  : rawStatus === 429 ? "BUSY"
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

function isValidContext(raw: unknown): raw is BrowserContext {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return false;
  const c = raw as Record<string, unknown>;
  return typeof c.instanceId === "string" && c.instanceId.length > 0
    && typeof c.pluginId === "string" && c.pluginId.length > 0
    && typeof c.callId === "string" && c.callId.length > 0
    && typeof c.ownerSessionId === "string" && c.ownerSessionId.length > 0
    && typeof c.isOwner === "boolean"
    && typeof c.restricted === "boolean"
    && typeof c.mobile === "boolean";
}

/**
 * Bun-side receiver for Rust `BunBrowserBridge`.
 * Resolves a trusted `BrowserHandler` per `BrowserContext`, enforces safe guest args
 * and screenshot wire size limits, and aborts immediately on `cancel` frames.
 */
export function createBunBrowserResponder(options: {
  send: (reply: BrowserWireIn) => void | Promise<void>;
  resolveHandler: (context: BrowserContext) => BrowserHandler | null | undefined;
}) {
  const inFlight = new Map<string, AbortController>();
  let closed = false;

  const sendSafe = (reply: BrowserWireIn) => {
    if (closed) return;
    void Promise.resolve(options.send(reply)).catch(() => {});
  };

  return {
    receive(frame: BrowserWireOut) {
      if (closed || !frame || typeof frame !== "object") return;
      if (frame.type === "cancel") {
        const controller = inFlight.get(frame.requestId);
        if (controller) {
          inFlight.delete(frame.requestId);
          controller.abort(Object.assign(new Error("Browser call cancelled"), { name: "AbortError", code: "CANCELLED", status: 409 }));
        }
        return;
      }
      if (frame.type !== "call" || !frame.requestId) return;
      if (!isValidContext(frame.context)) {
        sendSafe({ type: "error", requestId: frame.requestId, status: 400, code: "INVALID_INPUT", message: "Invalid browser context" });
        return;
      }
      if (inFlight.has(frame.requestId)) {
        sendSafe({ type: "error", requestId: frame.requestId, status: 409, code: "CONFLICT", message: "Duplicate requestId" });
        return;
      }
      if (inFlight.size >= maxInFlightCalls) {
        sendSafe({ type: "error", requestId: frame.requestId, status: 429, code: "BUSY", message: "Too many concurrent browser calls" });
        return;
      }
      if (frame.context.restricted || frame.context.mobile || !isAllowedBrowserAction(frame.action)) {
        sendSafe({ type: "error", requestId: frame.requestId, status: 403, code: "FORBIDDEN", message: "Browser call forbidden" });
        return;
      }
      try {
        assertBrowserGuestArgsSafe(frame.args ?? {});
      } catch (err) {
        const normalized = normalizeError(err);
        sendSafe({ type: "error", requestId: frame.requestId, ...normalized });
        return;
      }
      let handler: BrowserHandler | null | undefined;
      try {
        handler = options.resolveHandler(frame.context);
      } catch (err) {
        const normalized = normalizeError(err);
        sendSafe({ type: "error", requestId: frame.requestId, ...normalized });
        return;
      }
      if (!handler) {
        sendSafe({ type: "error", requestId: frame.requestId, status: 403, code: "FORBIDDEN", message: "No active browser handler for this context" });
        return;
      }
      const controller = new AbortController();
      inFlight.set(frame.requestId, controller);
      void (async () => {
        try {
          const value = await handler(frame.action, frame.session, frame.args ?? {}, controller.signal);
          if (closed || controller.signal.aborted || inFlight.get(frame.requestId) !== controller) return;
          assertBrowserWireSizeWithinLimit(frame.action, value);
          inFlight.delete(frame.requestId);
          sendSafe({ type: "ok", requestId: frame.requestId, value: value === undefined ? null : value });
        } catch (err) {
          if (closed || controller.signal.aborted || inFlight.get(frame.requestId) !== controller) return;
          inFlight.delete(frame.requestId);
          const normalized = normalizeError(err);
          sendSafe({ type: "error", requestId: frame.requestId, ...normalized });
        }
      })();
    },
    inFlightCount() {
      return inFlight.size;
    },
    close() {
      if (closed) return;
      closed = true;
      for (const controller of inFlight.values()) {
        controller.abort(Object.assign(new Error("Browser bridge closed"), { name: "AbortError", code: "CANCELLED", status: 409 }));
      }
      inFlight.clear();
    },
  };
}
