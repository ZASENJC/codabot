// 仅在 Tauri 父子私有控制通道握手后绑定 Rust `SettingsStore` 单一写者权威；
// 不暴露给前端、插件或外部网络。零业务依赖，避免在 CODA_DATA_DIR 就绪前触发 conf 初始化。
//
// ACT: `conf.set`/`delete`/`clear` 是同步接口，过渡期仍有约 20 个 Bun 模块同步写入非 `settings` 顶层键；
// 这里用一个常驻 unref Worker + SharedArrayBuffer/Atomics.wait 同步转发到 Rust `/_control/settings/mutate`，
// 让桌面端所有写操作都在 Rust `WriteQueue` 内完成原子读改写，不另起文件锁也不改 20 处同步调用签名。N5 移除 Bun 后整体删除。

export type SettingsMutation =
  | { op: "set"; entries: Record<string, unknown> }
  | { op: "delete"; key: string }
  | { op: "clear" }
  | { op: "cleanNodeMenu" };

interface SettingsAuthority {
  mutateSync(mutation: SettingsMutation): void;
  close(): void;
}

const proxyTokenHeader = "x-coda-vault-proxy-token";
const requestTimeoutMs = 10_000;
const waitTimeoutMs = 12_000;
const replyBufferBytes = 16 * 1024;

let authority: SettingsAuthority | undefined;
let authorityExpected = false;

function unavailable(message = "服务暂时不可用，请稍后再试", status = 503, code = "SETTINGS_AUTHORITY_UNAVAILABLE") {
  return Object.assign(new Error(message), { status, code });
}

function validateProxyUrl(raw: string): string {
  let parsed: URL;
  try {
    parsed = new URL(raw);
  } catch {
    throw new Error("桌面设置写者代理地址无效");
  }
  if (parsed.protocol !== "http:" || parsed.hostname !== "127.0.0.1" || !parsed.port || parsed.pathname !== "/" || parsed.search || parsed.hash) {
    throw new Error("桌面设置写者代理地址必须为回环地址");
  }
  return parsed.origin;
}

const workerScript = `
self.onmessage = async (event) => {
  const { signal, data, url, tokenHeader, token, payload, timeoutMs } = event.data;
  const ctrl = new Int32Array(signal);
  const bytes = new Uint8Array(data);
  try {
    const response = await fetch(url, {
      method: "POST",
      headers: { "content-type": "application/json", [tokenHeader]: token },
      body: payload,
      redirect: "error",
      signal: AbortSignal.timeout(timeoutMs),
    });
    const text = await response.text();
    const encoded = new TextEncoder().encode(text);
    const length = Math.min(encoded.length, bytes.length);
    bytes.set(encoded.subarray(0, length));
    Atomics.store(ctrl, 1, response.status);
    Atomics.store(ctrl, 2, length);
    Atomics.store(ctrl, 0, 1);
  } catch (error) {
    const text = error instanceof Error ? error.message : String(error);
    const encoded = new TextEncoder().encode(text);
    const length = Math.min(encoded.length, bytes.length);
    bytes.set(encoded.subarray(0, length));
    Atomics.store(ctrl, 1, 0);
    Atomics.store(ctrl, 2, length);
    Atomics.store(ctrl, 0, 2);
  }
  Atomics.notify(ctrl, 0, 1);
};
`;

export function isSettingsAuthorityExpected(): boolean {
  return authorityExpected;
}

export function mutateSettingsSync(mutation: SettingsMutation): void {
  if (!authority) throw unavailable();
  authority.mutateSync(mutation);
}

/** 仅由受信的 Tauri sidecar 在私有启动握手后调用。 */
export function attachSettingsAuthority(config: { proxyUrl: string; proxyToken: string }) {
  if (authority) throw new Error("桌面设置写者权威已连接");
  const origin = validateProxyUrl(config.proxyUrl);
  const proxyToken = config.proxyToken;
  if (typeof proxyToken !== "string" || proxyToken.length < 32) {
    throw new Error("桌面设置写者代理令牌无效");
  }
  authorityExpected = true;
  const endpoint = `${origin}/_control/settings/mutate`;
  const blobUrl = URL.createObjectURL(new Blob([workerScript], { type: "application/javascript" }));
  const worker = new Worker(blobUrl);
  (worker as { unref?: () => void }).unref?.();
  const decoder = new TextDecoder();
  let closed = false;

  const instance: SettingsAuthority = {
    mutateSync(mutation) {
      if (closed) throw unavailable();
      const payload = JSON.stringify(mutation);
      const signal = new SharedArrayBuffer(16);
      const data = new SharedArrayBuffer(replyBufferBytes);
      const ctrl = new Int32Array(signal);
      worker.postMessage({
        signal,
        data,
        url: endpoint,
        tokenHeader: proxyTokenHeader,
        token: proxyToken,
        payload,
        timeoutMs: requestTimeoutMs,
      });
      const waited = Atomics.wait(ctrl, 0, 0, waitTimeoutMs);
      if (waited === "timed-out") throw unavailable();
      const state = Atomics.load(ctrl, 0);
      const httpStatus = Atomics.load(ctrl, 1);
      const length = Atomics.load(ctrl, 2);
      const bodyText = length > 0 ? decoder.decode(new Uint8Array(data, 0, length).slice()) : "";
      if (state !== 1) throw unavailable();
      let parsed: { ok?: unknown; message?: unknown; code?: unknown } | undefined;
      try {
        parsed = bodyText ? JSON.parse(bodyText) as { ok?: unknown; message?: unknown; code?: unknown } : undefined;
      } catch {
        parsed = undefined;
      }
      if (httpStatus === 200 && parsed?.ok === true) return;
      const code = typeof parsed?.code === "string" ? parsed.code : undefined;
      const message = typeof parsed?.message === "string" && parsed.message ? parsed.message : "服务暂时不可用，请稍后再试";
      if (httpStatus === 409 || code === "EBUSY") {
        throw Object.assign(new Error(message), { status: 409, code: "EBUSY" });
      }
      if (httpStatus === 400 || code === "EINVAL") {
        throw Object.assign(new Error(message), { status: 400, code: "EINVAL" });
      }
      throw unavailable(httpStatus >= 500 ? "服务暂时不可用，请稍后再试" : message, httpStatus >= 400 ? httpStatus : 503, code ?? "SETTINGS_AUTHORITY_UNAVAILABLE");
    },
    close() {
      if (closed) return;
      closed = true;
      if (authority === instance) authority = undefined;
      worker.terminate();
      URL.revokeObjectURL(blobUrl);
    },
  };

  authority = instance;
  return { close: () => instance.close() };
}
