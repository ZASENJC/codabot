// 仅在 Tauri 父子私有控制通道握手后绑定 Rust 局域网 TLS 权威与监听控制面；
// 不暴露给前端、插件或外部网络。零外部业务依赖，避免在 CODA_DATA_DIR 就绪前触发 conf 初始化。

export type LanTlsProfile = "relay" | "direct";

export const lanProxySecretHeader = "x-coda-lan-proxy-secret";
export const lanConnIdHeader = "x-coda-lan-conn-id";
export const lanTagDeviceHeader = "x-coda-lan-tag-device";

export interface LanTlsPublicCert {
  profile: LanTlsProfile;
  deviceId: string;
  serverName: string;
  cert: string;
  fingerprint: string;
  shortFingerprint: string;
  createdAt: number;
  notBefore: number;
  notAfter: number;
}

export interface LanTlsEnsureInput {
  profile: LanTlsProfile;
  deviceId?: string;
  forceRotate?: boolean;
}

export interface LanTlsStartListenerInput {
  profile: LanTlsProfile;
  deviceId?: string;
  preferredPort: number;
  allowFallbackPort?: boolean;
  upstreamPort: number;
  upstreamSecret: string;
  forceRotate?: boolean;
}

export interface LanTlsListenerStatus {
  profile: LanTlsProfile;
  listening: boolean;
  port: number | null;
  upstreamPort: number | null;
  activeConnections: number;
  cert: LanTlsPublicCert | null;
}

export interface LanTlsStopListenerResult {
  profile: LanTlsProfile;
  stopped: boolean;
  disconnected: number;
}

export interface LanTlsDisconnectResult {
  profile: LanTlsProfile;
  disconnected: number;
}

export interface LanTlsStatusSnapshot {
  relay: LanTlsListenerStatus;
  direct: LanTlsListenerStatus;
}

export interface LanTlsAuthority {
  ensureCertificate(input: LanTlsEnsureInput): Promise<LanTlsPublicCert>;
  startListener(input: LanTlsStartListenerInput): Promise<LanTlsListenerStatus>;
  stopListener(profile: LanTlsProfile): Promise<LanTlsStopListenerResult>;
  disconnectListener(profile: LanTlsProfile, tag?: string): Promise<LanTlsDisconnectResult>;
  status(): Promise<LanTlsStatusSnapshot>;
}

interface ControlEnvelope<T> {
  ok?: boolean;
  value?: T;
  status?: number;
  code?: string;
  message?: string;
}

const controlTimeoutMs = 15000;
const proxyTokenHeader = "x-coda-vault-proxy-token";

let authority: LanTlsAuthority | undefined;
let authorityExpected = false;
let nativeLinkOwned = false;

export function setLanTlsNativeLinkOwned(enabled: boolean) {
  nativeLinkOwned = enabled;
}

export function isLanTlsNativeLinkOwned() {
  return nativeLinkOwned;
}

function unavailable(code = "LAN_TLS_UNAVAILABLE", status = 503) {
  return Object.assign(new Error("服务暂时不可用，请稍后再试"), { status, code });
}

function mapControlFailure(httpStatus: number, envelope: ControlEnvelope<unknown> | null) {
  const status = typeof envelope?.status === "number" && envelope.status >= 400 && envelope.status < 600
    ? envelope.status
    : (httpStatus >= 400 && httpStatus < 600 ? httpStatus : 503);
  const code = typeof envelope?.code === "string" && envelope.code ? envelope.code : "LAN_TLS_ERROR";
  const message = status >= 500
    ? "服务暂时不可用，请稍后再试"
    : (typeof envelope?.message === "string" && envelope.message ? envelope.message : "局域网 TLS 控制请求失败");
  return Object.assign(new Error(message), { status, code });
}

export function isLanTlsAuthorityExpected() {
  return authorityExpected;
}

export function requireLanTlsAuthority(): LanTlsAuthority {
  if (!authority) throw unavailable();
  return authority;
}

function validateProxyUrl(raw: string): string {
  let parsed: URL;
  try {
    parsed = new URL(raw);
  } catch {
    throw new Error("桌面凭据代理地址无效");
  }
  if (parsed.protocol !== "http:" || parsed.hostname !== "127.0.0.1" || !parsed.port || parsed.pathname !== "/" || parsed.search || parsed.hash) {
    throw new Error("桌面凭据代理地址必须为回环地址");
  }
  return parsed.origin;
}

/** Called only by the trusted Tauri sidecar after its private boot handshake. */
export function attachLanTlsAuthority(config: { proxyUrl: string; proxyToken: string }) {
  if (authority) throw new Error("局域网 TLS 权威已连接");
  const origin = validateProxyUrl(config.proxyUrl);
  const proxyToken = config.proxyToken;
  if (typeof proxyToken !== "string" || proxyToken.length < 32) {
    throw new Error("桌面凭据代理令牌无效");
  }
  authorityExpected = true;
  const lifetime = new AbortController();

  async function controlRequest<T>(method: "GET" | "POST", path: string, body?: unknown): Promise<T> {
    if (lifetime.signal.aborted) throw unavailable("LAN_TLS_CLOSED");
    const timeout = AbortSignal.timeout(controlTimeoutMs);
    const signal = AbortSignal.any([lifetime.signal, timeout]);
    let response: Response;
    try {
      response = await fetch(`${origin}${path}`, {
        method,
        headers: {
          Accept: "application/json",
          [proxyTokenHeader]: proxyToken,
          ...(body !== undefined ? { "Content-Type": "application/json" } : {}),
        },
        ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
        redirect: "error",
        signal,
      });
    } catch {
      throw unavailable(timeout.aborted ? "LAN_TLS_TIMEOUT" : "LAN_TLS_UNAVAILABLE");
    }
    let parsed: ControlEnvelope<T> | null = null;
    try {
      parsed = await response.json() as ControlEnvelope<T>;
    } catch {
      parsed = null;
    }
    if (!response.ok || parsed?.ok !== true || parsed.value === undefined) {
      throw mapControlFailure(response.status, parsed);
    }
    return parsed.value;
  }

  const generation: LanTlsAuthority = {
    async ensureCertificate(input) {
      return await controlRequest<LanTlsPublicCert>("POST", "/_control/lanTls/ensure", {
        profile: input.profile,
        ...(input.deviceId !== undefined ? { deviceId: input.deviceId } : {}),
        forceRotate: Boolean(input.forceRotate),
      });
    },
    async startListener(input) {
      return await controlRequest<LanTlsListenerStatus>("POST", "/_control/lanTls/listener/start", {
        profile: input.profile,
        ...(input.deviceId !== undefined ? { deviceId: input.deviceId } : {}),
        preferredPort: input.preferredPort,
        allowFallbackPort: Boolean(input.allowFallbackPort),
        upstreamPort: input.upstreamPort,
        lanProxySecret: input.upstreamSecret,
        forceRotate: Boolean(input.forceRotate),
      });
    },
    async stopListener(profile) {
      return await controlRequest<LanTlsStopListenerResult>("POST", "/_control/lanTls/listener/stop", {
        profile,
      });
    },
    async disconnectListener(profile, tag) {
      return await controlRequest<LanTlsDisconnectResult>("POST", "/_control/lanTls/listener/disconnect", {
        profile,
        ...(tag !== undefined ? { tag } : {}),
      });
    },
    async status() {
      return await controlRequest<LanTlsStatusSnapshot>("GET", "/_control/lanTls/status");
    },
  };

  authority = generation;
  return {
    close() {
      // 保持 authorityExpected = true，确保关闭或断线后绝不静默降级回旧明文私钥文件。
      if (authority === generation) {
        authority = undefined;
      }
      lifetime.abort();
    },
  };
}
