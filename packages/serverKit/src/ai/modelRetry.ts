import { setTimeout as delay } from "node:timers/promises";

export type ModelRetryUpdate = (attempt: number, code: string) => void;

const connectErrors = new Set(["ECONNREFUSED", "ConnectionRefused", "FailedToOpenSocket", "EAI_AGAIN", "ENOTFOUND", "ENETUNREACH", "EHOSTUNREACH", "UND_ERR_CONNECT_TIMEOUT"]);

function connectFailure(error: unknown) {
  for (let depth = 0; depth < 5 && error && typeof error === "object"; depth++) {
    const { code, cause, syscall } = error as NodeJS.ErrnoException & { cause?: unknown };
    if (code && (connectErrors.has(code) || (code === "ETIMEDOUT" && syscall === "connect"))) return code;
    error = cause;
  }
}

function retryDelay(value: string | null, attempt: number) {
  const seconds = value && /^\d+$/.test(value) ? Number(value) * 1000 : undefined;
  const requested = seconds ?? (value ? Date.parse(value) - Date.now() : 0);
  return Math.max(1000 * 2 ** attempt, Number.isNaN(requested) ? 0 : requested);
}

// 每个模型步骤共用一个计数器（含协议回退）；仅在拿到可安全重试的拒绝或建连失败时重发。
// 响应体交给 SDK 后的中断可能已经计费或输出内容，不在这里重放。
export function createModelRetry(update: ModelRetryUpdate) {
  let attempt = 0;
  return async (dispatch: (renewKey: boolean) => Promise<Response>, signal?: AbortSignal) => {
    let renewKey = false;
    let notified = false;
    try {
      for (;;) {
        signal?.throwIfAborted();
        let wait = retryDelay(null, attempt);
        let code: string;
        try {
          const response = await dispatch(renewKey);
          renewKey = false;
          const headers = response.headers;
          const safe = ["1", "true"].includes(headers.get("x-coda-retry-safe")?.trim().toLowerCase() ?? "")
            || ["1", "true"].includes(headers.get("x-coda-no-charge")?.trim().toLowerCase() ?? "")
            || ["1", "true"].includes(headers.get("x-partner-no-charge")?.trim().toLowerCase() ?? "");
          if (attempt >= 3 || !safe || ![429, 502, 503, 504].includes(response.status) || headers.get("x-should-retry") === "false") return response;
          wait = retryDelay(headers.get("retry-after"), attempt);
          if (wait > 60000) return response;
          code = `HTTP_${response.status}`;
          void response.body?.cancel().catch(() => {});
          // 网关已释放旧请求的预扣；经确认未计费的新尝试需要独立请求号。
          renewKey = true;
        } catch (error) {
          const failure = connectFailure(error);
          if (attempt >= 3 || !failure) throw error;
          code = failure;
          renewKey = false;
        }
        signal?.throwIfAborted();
        notified = true;
        update(++attempt, code);
        await delay(wait, undefined, { signal });
      }
    } finally {
      if (notified) update(0, "");
    }
  };
}
