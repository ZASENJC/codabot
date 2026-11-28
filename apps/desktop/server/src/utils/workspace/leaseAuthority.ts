// 仅在 Tauri 父子私有控制通道握手后绑定 Rust Lease 权威；不暴露给前端、插件或外部网络。
// 零外部业务依赖，避免在 CODA_DATA_DIR 就绪前触发 conf 初始化。
export interface WorkspaceLeaseAuthority {
  assert(directory: string, clientId: string | undefined): Promise<void>;
}

interface LeaseFrame {
  type?: string;
  id?: string;
  ok?: boolean;
  value?: Record<string, never>;
  status?: number;
  code?: string;
  holderLabel?: string | null;
}

const maxPending = 128;
const requestTimeoutMs = 5000;

let authority: WorkspaceLeaseAuthority | undefined;
let authorityExpected = false;

function unavailable(message: string, code = "LEASE_AUTHORITY_UNAVAILABLE", status = 503) {
  return Object.assign(new Error(message), { status, code });
}

function conflict(message: string, code: "leaseLost") {
  return Object.assign(new Error(message), { status: 409, code });
}

function mapFailure(frame: LeaseFrame) {
  if (frame.code === "leaseLost" || frame.code === "leaseHeld") {
    return conflict("项目已被其他客户端接管，本次写入已拒绝，请重新打开项目", "leaseLost");
  }
  const status = typeof frame.status === "number" && frame.status >= 400 && frame.status < 600 ? frame.status : 503;
  const code = typeof frame.code === "string" && frame.code ? frame.code : "LEASE_AUTHORITY_ERROR";
  return Object.assign(new Error("工作区占用校验失败"), { status, code });
}

export function isWorkspaceLeaseAuthorityExpected() {
  return authorityExpected;
}

export function requireWorkspaceLeaseAuthority(): WorkspaceLeaseAuthority {
  if (!authority) throw unavailable("工作区占用服务不可用");
  return authority;
}

/** Called only by the trusted Tauri sidecar after its private boot handshake. */
export function attachWorkspaceLeaseControl(send: (frame: object) => unknown) {
  if (authority) throw new Error("工作区占用权威已连接");
  authorityExpected = true;
  const lifetime = new AbortController();
  const pending = new Map<string, { deferred: ReturnType<typeof Promise.withResolvers<unknown>> }>();

  const request = async (payload: object): Promise<unknown> => {
    if (lifetime.signal.aborted) throw unavailable("工作区占用通道已关闭");
    if (pending.size >= maxPending) throw unavailable("工作区占用服务繁忙", "LEASE_AUTHORITY_BUSY", 503);
    const id = crypto.randomUUID();
    const deferred = Promise.withResolvers<unknown>();
    deferred.promise.catch(() => {});
    const timer = setTimeout(() => deferred.reject(unavailable("工作区占用服务响应超时", "LEASE_AUTHORITY_TIMEOUT", 503)), requestTimeoutMs);
    pending.set(id, { deferred });
    try {
      try {
        await Promise.resolve(send({ ...payload, type: "workspaceLease", op: "assert", id }));
      } catch {
        throw unavailable("工作区占用通道写入失败");
      }
      return await deferred.promise;
    } finally {
      clearTimeout(timer);
      pending.delete(id);
    }
  };

  const generation: WorkspaceLeaseAuthority = {
    async assert(directory, clientId) {
      await request({ directory, clientId: clientId ?? null });
    },
  };

  authority = generation;
  return {
    receive(frame: LeaseFrame) {
      if (frame.type !== "workspaceLease" || typeof frame.id !== "string") return;
      const entry = pending.get(frame.id);
      if (!entry) return;
      if (frame.ok === true) entry.deferred.resolve(frame.value ?? {});
      else entry.deferred.reject(mapFailure(frame));
    },
    close() {
      // 保持 authorityExpected = true，确保关闭或断线后绝不静默降级回本机 Map。
      if (authority === generation) authority = undefined;
      lifetime.abort();
      for (const entry of pending.values()) entry.deferred.reject(unavailable("工作区占用通道已断开"));
      pending.clear();
    },
  };
}
