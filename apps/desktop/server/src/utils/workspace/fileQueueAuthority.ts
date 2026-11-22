// 仅在 Tauri 父子私有控制通道握手后绑定 Rust 统一文件写入队列权威；
// 不暴露给前端、插件或外部网络。零外部业务依赖，避免在 CODA_DATA_DIR 就绪前触发 conf 初始化。
import { resolve } from "node:path";
import { attachExternalFileQueue, type ExternalFileAccessKind } from "@coda/file";

export interface WorkspaceQueueLockOptions {
  kind: ExternalFileAccessKind;
  nowait?: boolean;
  scopeId?: string;
  signal?: AbortSignal;
  timeoutMs?: number;
}

export interface WorkspaceQueueLockHandle {
  ticketId: string;
  scopeId: string;
  release: () => Promise<void>;
}

interface FileQueueAuthority {
  acquire(paths: string[], options: WorkspaceQueueLockOptions): Promise<WorkspaceQueueLockHandle>;
  checkAncestors(paths: string[], scopeId?: string): Promise<void>;
}

interface ErrorPayload {
  code?: unknown;
  message?: unknown;
}

const proxyTokenHeader = "x-coda-vault-proxy-token";
const defaultAcquireTimeoutMs = 30_000;
const defaultControlTimeoutMs = 10_000;
const releaseTimeoutMs = 5_000;

let authority: FileQueueAuthority | undefined;
let authorityExpected = false;

function unavailable(code = "FILE_QUEUE_UNAVAILABLE", status = 503) {
  return Object.assign(new Error("服务暂时不可用，请稍后再试"), { status, code });
}

function mapQueueFailure(httpStatus: number, payload: ErrorPayload | null) {
  const code = typeof payload?.code === "string" ? payload.code : "";
  const message = typeof payload?.message === "string" && payload.message ? payload.message : "";
  if (httpStatus === 409 || code === "EBUSY") {
    return Object.assign(new Error("文件正在使用，请等待操作完成"), { status: 409, code: "EBUSY" });
  }
  if (httpStatus === 429 || code === "TOO_MANY_LOCKS") {
    return Object.assign(new Error("活跃文件锁数量达到上限，请稍后重试"), { status: 429, code: "TOO_MANY_LOCKS" });
  }
  if (httpStatus === 400 || code === "INVALID_REQUEST") {
    return Object.assign(new Error(message || "文件锁参数无效"), { status: 400, code: "EINVAL" });
  }
  return unavailable();
}

function validateProxyUrl(raw: string): string {
  let parsed: URL;
  try {
    parsed = new URL(raw);
  } catch {
    throw new Error("桌面文件队列代理地址无效");
  }
  if (parsed.protocol !== "http:" || parsed.hostname !== "127.0.0.1" || !parsed.port || parsed.pathname !== "/" || parsed.search || parsed.hash) {
    throw new Error("桌面文件队列代理地址必须为回环地址");
  }
  return parsed.origin;
}

function normalizeAbsolutePaths(paths: string[]): string[] {
  return [...new Set(paths.map(path => resolve(path)))];
}

export function isFileQueueAuthorityExpected(): boolean {
  return authorityExpected;
}

export async function acquireWorkspaceQueueLock(
  paths: string[],
  options: WorkspaceQueueLockOptions,
): Promise<WorkspaceQueueLockHandle> {
  options.signal?.throwIfAborted();
  if (!authority) throw unavailable();
  return await authority.acquire(paths, options);
}

export async function checkWorkspaceAncestorsIdle(paths: string[], scopeId?: string): Promise<void> {
  if (!authority) throw unavailable();
  return await authority.checkAncestors(paths, scopeId);
}

/** Called only by the trusted Tauri sidecar after its private boot handshake. */
export function attachFileQueueAuthority(config: { proxyUrl: string; proxyToken: string }) {
  if (authority) throw new Error("桌面文件写入队列权威已连接");
  const origin = validateProxyUrl(config.proxyUrl);
  const proxyToken = config.proxyToken;
  if (typeof proxyToken !== "string" || proxyToken.length < 32) {
    throw new Error("桌面文件队列代理令牌无效");
  }
  authorityExpected = true;
  const lifetime = new AbortController();
  const activeTimers = new Set<ReturnType<typeof setInterval>>();

  async function postJson<T>(
    path: string,
    body: object,
    timeoutMs: number,
    callerSignal?: AbortSignal,
  ): Promise<T> {
    callerSignal?.throwIfAborted();
    if (lifetime.signal.aborted) throw unavailable();
    const timeout = AbortSignal.timeout(timeoutMs);
    const signal = callerSignal
      ? AbortSignal.any([lifetime.signal, timeout, callerSignal])
      : AbortSignal.any([lifetime.signal, timeout]);
    let response: Response;
    try {
      response = await fetch(`${origin}${path}`, {
        method: "POST",
        headers: {
          Accept: "application/json",
          "Content-Type": "application/json",
          [proxyTokenHeader]: proxyToken,
        },
        body: JSON.stringify(body),
        redirect: "error",
        signal,
      });
    } catch (error) {
      if (callerSignal?.aborted) {
        throw callerSignal.reason !== undefined ? callerSignal.reason : error;
      }
      if (timeout.aborted) throw unavailable("FILE_QUEUE_TIMEOUT");
      throw unavailable();
    }
    let parsed: unknown = null;
    try {
      parsed = await response.json();
    } catch {
      parsed = null;
    }
    if (!response.ok) {
      throw mapQueueFailure(response.status, (parsed && typeof parsed === "object" ? parsed : null) as ErrorPayload | null);
    }
    if (!parsed || typeof parsed !== "object") {
      throw unavailable();
    }
    return parsed as T;
  }

  const generation: FileQueueAuthority = {
    async acquire(paths, options) {
      options.signal?.throwIfAborted();
      const normalized = normalizeAbsolutePaths(paths);
      if (!normalized.length) {
        return { ticketId: "", scopeId: options.scopeId ?? "", release: async () => {} };
      }
      const requestedTimeout = options.timeoutMs !== undefined
        ? Math.min(Math.max(Math.trunc(options.timeoutMs), 0), defaultAcquireTimeoutMs)
        : undefined;
      const httpTimeoutMs = options.nowait
        ? defaultControlTimeoutMs
        : Math.max(requestedTimeout ?? defaultAcquireTimeoutMs, 1000) + 5000;
      const result = await postJson<{ ticketId?: unknown; scopeId?: unknown; ttlMs?: unknown }>(
        "/_control/fs/queue/acquire",
        {
          paths: normalized,
          kind: options.kind,
          ...(options.nowait !== undefined ? { nowait: options.nowait } : {}),
          ...(options.scopeId ? { scopeId: options.scopeId } : {}),
          ...(requestedTimeout !== undefined ? { timeoutMs: requestedTimeout } : {}),
        },
        httpTimeoutMs,
        options.signal,
      );
      if (
        typeof result.ticketId !== "string" || !result.ticketId
        || typeof result.scopeId !== "string" || !result.scopeId
        || typeof result.ttlMs !== "number" || !Number.isFinite(result.ttlMs) || result.ttlMs <= 0
      ) {
        throw unavailable();
      }
      const { ticketId, scopeId, ttlMs } = result;
      let released = false;
      const renewIntervalMs = Math.max(5000, Math.floor(ttlMs / 3));
      const timer = setInterval(() => {
        if (released || lifetime.signal.aborted) {
          clearInterval(timer);
          activeTimers.delete(timer);
          return;
        }
        void postJson("/_control/fs/queue/renew", { ticketId }, defaultControlTimeoutMs).catch(() => {
          if (released || lifetime.signal.aborted) {
            clearInterval(timer);
            activeTimers.delete(timer);
          }
        });
      }, renewIntervalMs);
      timer.unref?.();
      activeTimers.add(timer);

      const release = async () => {
        if (released) return;
        released = true;
        clearInterval(timer);
        activeTimers.delete(timer);
        if (lifetime.signal.aborted) return;
        try {
          await postJson("/_control/fs/queue/release", { ticketId }, releaseTimeoutMs);
        } catch {
          // 通道关闭或票据已过期时由 Rust releaseOwner 兜底清理，不覆盖业务结果。
        }
      };

      return { ticketId, scopeId, release };
    },

    async checkAncestors(paths, scopeId) {
      const normalized = normalizeAbsolutePaths(paths);
      if (!normalized.length) return;
      await postJson<{ idle?: unknown }>(
        "/_control/fs/queue/checkAncestors",
        {
          paths: normalized,
          ...(scopeId ? { scopeId } : {}),
        },
        defaultControlTimeoutMs,
      );
    },
  };

  const detachExternal = attachExternalFileQueue({
    async acquire(paths, kind, signal, scopeId) {
      const lock = await generation.acquire(paths, { kind, nowait: false, scopeId, signal });
      return lock.release;
    },
  });

  authority = generation;
  return {
    close() {
      // 保持 authorityExpected = true，确保关闭或断线后绝不静默降级回本机 Map/Set。
      if (authority === generation) authority = undefined;
      for (const timer of activeTimers) clearInterval(timer);
      activeTimers.clear();
      lifetime.abort();
      detachExternal();
    },
  };
}
