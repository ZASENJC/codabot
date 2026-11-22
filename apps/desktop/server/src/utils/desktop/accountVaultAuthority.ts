// 仅在 Tauri 父子私有控制通道握手后绑定 Rust 桌面账号 Vault 权威、中继代理与本机受信代发代理；
// 不暴露给前端、插件或外部网络。零外部业务依赖，避免在 CODA_DATA_DIR 就绪前触发 conf 初始化。
import type { SiteEntitlement, TenantId } from "@coda/identity/types";

export type AccountGatewayProxyMode = "bearer" | "anthropic" | "gemini";
export const accountProxyErrorHeader = "x-coda-account-proxy-error";
export const accountVaultProxyTokenHeader = "x-coda-vault-proxy-token";
export const accountTenantHeader = "x-coda-account-tenant";
export const accountEpochHeader = "x-coda-account-epoch";

export interface AccountVaultSnapshot {
  issuer: string;
  userId: string;
  tenant: TenantId;
  sid: string;
  epoch: number;
}

export interface AccountVaultUser {
  id: string;
  username: string;
  displayName: string;
  tenant: TenantId;
  email?: string;
}

export interface AccountVaultSiteEntry {
  id: TenantId;
  label: string;
  available: boolean;
  options?: {
    passwordLogin?: boolean;
    registration?: boolean;
    emailVerification?: boolean;
    turnstileSiteKey?: string;
    federatedLogin?: boolean;
  } | null;
}

export interface AccountVaultPendingView {
  verificationUri: string;
  expiresAt: number;
}

export interface AccountVaultStatus {
  enabled: boolean;
  origin: string;
  sites: AccountVaultSiteEntry[];
  signedIn: boolean;
  tenant: TenantId | null;
  user?: AccountVaultUser;
  pending: AccountVaultPendingView | null;
}

export type AccountVaultPollOutcome =
  | { state: "pending" }
  | { state: "authenticated"; user: AccountVaultUser; tenant: TenantId; completed?: true }
  | { state: "denied"; message: string }
  | { state: "expired" }
  | { state: "failed"; message: string };

export interface AccountVaultCurrentView {
  signedIn: boolean;
  tenant: TenantId | null;
  user?: AccountVaultUser;
  snapshot?: AccountVaultSnapshot;
}

export interface AccountVaultGatewayModelsResult {
  snapshot: AccountVaultSnapshot;
  user: AccountVaultUser;
  modelIds: string[];
  modelMetadata: Record<string, unknown>;
  stale?: boolean;
}

export interface AccountVaultSiteEntitlementResult {
  snapshot: AccountVaultSnapshot;
  user: AccountVaultUser;
  entitlement: SiteEntitlement;
}

export interface AccountVaultDownloadPolicy {
  taskId: string;
  mediaType: "video" | "audio" | "music";
  origins: string[];
}

export interface AccountVaultRelayDeviceItem {
  deviceId: string;
  name: string;
  platform: string;
  appVersion: string;
  enabled: boolean;
  online: boolean;
  primary: boolean;
  primaryDirectory: string;
  lanAddresses: string[];
  lanCertificate?: string;
  connectedAt: number;
  lastSeenAt: number;
}

export interface AccountVaultRelayClientItem {
  id: string;
  clientId: string;
  name: string;
  platform: string;
  appVersion: string;
  connectedDeviceId: string;
  connectedDeviceName?: string;
  transport: "lan" | "relay" | "none";
  online: boolean;
  lastSeenAt: number;
}

export interface AccountVaultRelayDevicesResult {
  account?: AccountVaultSnapshot;
  signedIn: boolean;
  tenant: TenantId | null;
  user?: AccountVaultUser;
  selfDevice?: AccountVaultRelayDeviceItem | null;
  devices: AccountVaultRelayDeviceItem[];
  clients: AccountVaultRelayClientItem[];
}

export interface AccountVaultPublishRelayClientInput {
  clientId: string;
  name: string;
  platform?: string;
  appVersion?: string;
  connectedDeviceId?: string;
  connectedDeviceName?: string;
  transport?: "lan" | "relay" | "none";
}

export interface AccountVaultRegisterLanTargetInput {
  origin: string;
  deviceId: string;
  certificatePem: string;
  fingerprint256: string;
  expectedSnapshot: AccountVaultSnapshot;
}

export interface AccountVaultRegisterLanTargetResult {
  targetId: string;
  expiresAt: number;
}

export interface AccountVaultRelayStartInput {
  localPort: number;
  localSecret: string;
  deviceId: string;
  deviceName: string;
  platform: string;
  appVersion?: string;
  enabled: boolean;
  primary: boolean;
  primaryDirectory: string;
  lanAddresses: string[];
  lanCertificate: string;
  eventPath?: string;
}

export interface AccountVaultRelayConfigUpdate {
  enabled?: boolean;
  primary?: boolean;
  primaryDirectory?: string;
  lanAddresses?: string[];
  lanCertificate?: string;
  deviceName?: string;
}

export interface AccountVaultRelayAgentStatus {
  running: boolean;
  enabled: boolean;
  connected: boolean;
  error: string;
  latencyMs: number | null;
  origin: string;
  deviceId: string;
}

export interface AccountVaultProxyEndpoint {
  url: string;
  proxyToken: string;
}

export interface AccountVaultAuthority {
  readonly relayAgentEnabled: boolean;
  status(signal?: AbortSignal): Promise<AccountVaultStatus>;
  start(tenantHint?: TenantId): Promise<AccountVaultPendingView>;
  poll(): Promise<AccountVaultPollOutcome>;
  me(): Promise<AccountVaultUser>;
  currentAccount(): Promise<AccountVaultCurrentView>;
  logout(): Promise<{ upstreamSignedOut: boolean }>;
  assertAccountSnapshot(snapshot: AccountVaultSnapshot): Promise<void>;
  invalidateWorkbenchToken(tokenSha256?: string): Promise<void>;
  verifySameAccountToken(token: string, requireLiveCheck?: boolean): Promise<{ userId: string; tenant: TenantId }>;
  siteEntitlement(tenant?: TenantId): Promise<AccountVaultSiteEntitlementResult>;
  listGatewayModels(tenant?: TenantId, fresh?: boolean, signal?: AbortSignal): Promise<AccountVaultGatewayModelsResult>;
  gatewayVideoRequest(requestId: string, modelId: string, tenant?: TenantId, signal?: AbortSignal): Promise<string | null>;
  gatewayDownloadPolicy(requestId: string, tenant?: TenantId, signal?: AbortSignal): Promise<AccountVaultDownloadPolicy>;
  relayOrigin(): Promise<string>;
  publishRelayClientMetadata(client: AccountVaultPublishRelayClientInput, force?: boolean): Promise<void>;
  listRelayDevices(excludeDeviceId?: string, expected?: AccountVaultSnapshot): Promise<AccountVaultRelayDevicesResult>;
  enableRelayDevice(deviceId: string, expected?: AccountVaultSnapshot): Promise<AccountVaultRelayDeviceItem>;
  registerLanTarget(input: AccountVaultRegisterLanTargetInput): Promise<AccountVaultRegisterLanTargetResult>;
  relayStart(input: AccountVaultRelayStartInput): Promise<AccountVaultRelayAgentStatus>;
  relayStop(): Promise<AccountVaultRelayAgentStatus>;
  relayUpdateConfig(input: AccountVaultRelayConfigUpdate): Promise<AccountVaultRelayAgentStatus>;
  relayStatus(): Promise<AccountVaultRelayAgentStatus>;
  relayNotifyAccountChange(): Promise<void>;
  gatewayProxyEndpoint(mode: AccountGatewayProxyMode): AccountVaultProxyEndpoint;
  workbenchProxyEndpoint(): AccountVaultProxyEndpoint;
  relayCloudProxyEndpoint(): AccountVaultProxyEndpoint;
  relayLanProxyEndpoint(targetId: string): AccountVaultProxyEndpoint;
}

interface ControlEnvelope<T> {
  ok?: boolean;
  value?: T;
  status?: number;
  code?: string;
  message?: string;
  upstreamTerminal?: boolean;
}

const controlTimeoutMs = 30000;

let authority: AccountVaultAuthority | undefined;
let proxyConnection: { proxyUrl: string; proxyToken: string } | undefined;
let authorityExpected = false;
let relayAgentExpected = false;

function unavailable(code = "ACCOUNT_VAULT_UNAVAILABLE", status = 503) {
  return Object.assign(new Error("服务暂时不可用，请稍后再试"), { status, code });
}

function mapControlFailure(httpStatus: number, envelope: ControlEnvelope<unknown> | null) {
  const status = typeof envelope?.status === "number" && envelope.status >= 400 && envelope.status < 600
    ? envelope.status
    : (httpStatus >= 400 && httpStatus < 600 ? httpStatus : 503);
  const code = typeof envelope?.code === "string" && envelope.code ? envelope.code : "ACCOUNT_VAULT_ERROR";
  const message = status >= 500
    ? "服务暂时不可用，请稍后再试"
    : (typeof envelope?.message === "string" && envelope.message ? envelope.message : "账号服务请求失败");
  return Object.assign(new Error(message), {
    status,
    code,
    ...(envelope?.upstreamTerminal === true ? { upstreamTerminal: true } : {}),
  });
}

export function isAccountVaultAuthorityExpected() {
  return authorityExpected;
}

export function isRelayAgentAuthorityExpected() {
  return relayAgentExpected;
}

export function requireAccountVaultAuthority(): AccountVaultAuthority {
  if (!authority) throw unavailable();
  return authority;
}

export function requireAccountVaultProxyConnection(): { proxyUrl: string; proxyToken: string } {
  if (!authority || !proxyConnection) throw unavailable();
  return { proxyUrl: proxyConnection.proxyUrl, proxyToken: proxyConnection.proxyToken };
}

function validateProxyUrl(raw: string): string {
  let parsed: URL;
  try {
    parsed = new URL(raw);
  } catch {
    throw new Error("桌面账号代理地址无效");
  }
  if (parsed.protocol !== "http:" || parsed.hostname !== "127.0.0.1" || !parsed.port || parsed.pathname !== "/" || parsed.search || parsed.hash) {
    throw new Error("桌面账号代理地址必须为回环地址");
  }
  return parsed.origin;
}

/** Called only by the trusted Tauri sidecar after its private boot handshake. */
export function attachAccountVaultAuthority(config: { proxyUrl: string; proxyToken: string; relayAgent: boolean }) {
  if (authority) throw new Error("桌面账号凭据权威已连接");
  const origin = validateProxyUrl(config.proxyUrl);
  const proxyToken = config.proxyToken;
  if (typeof proxyToken !== "string" || proxyToken.length < 32) {
    throw new Error("桌面账号代理令牌无效");
  }
  const relayAgent = config.relayAgent === true;
  authorityExpected = true;
  relayAgentExpected = relayAgent;
  const lifetime = new AbortController();

  async function controlRequest<T>(
    method: "GET" | "POST",
    path: string,
    body?: unknown,
    callerSignal?: AbortSignal,
    timeoutMs = controlTimeoutMs,
  ): Promise<T> {
    if (lifetime.signal.aborted) throw unavailable("ACCOUNT_VAULT_CLOSED");
    callerSignal?.throwIfAborted();
    const timeout = AbortSignal.timeout(timeoutMs);
    const signals: AbortSignal[] = [lifetime.signal, timeout];
    if (callerSignal) signals.push(callerSignal);
    const signal = AbortSignal.any(signals);
    let response: Response;
    try {
      response = await fetch(`${origin}${path}`, {
        method,
        headers: {
          Accept: "application/json",
          [accountVaultProxyTokenHeader]: proxyToken,
          ...(body !== undefined ? { "Content-Type": "application/json" } : {}),
        },
        ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
        redirect: "error",
        signal,
      });
    } catch (error) {
      if (callerSignal?.aborted) throw callerSignal.reason ?? error;
      throw unavailable(timeout.aborted ? "ACCOUNT_VAULT_TIMEOUT" : "ACCOUNT_VAULT_UNAVAILABLE");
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

  function assertOpen() {
    if (lifetime.signal.aborted) throw unavailable("ACCOUNT_VAULT_CLOSED");
  }

  const generation: AccountVaultAuthority = {
    relayAgentEnabled: relayAgent,
    async status(signal) {
      return await controlRequest<AccountVaultStatus>("GET", "/_control/account/status", undefined, signal);
    },
    async start(tenantHint) {
      return await controlRequest<AccountVaultPendingView>(
        "POST",
        "/_control/account/start",
        tenantHint !== undefined ? { tenantHint } : {},
      );
    },
    async poll() {
      return await controlRequest<AccountVaultPollOutcome>("POST", "/_control/account/poll", {});
    },
    async me() {
      return await controlRequest<AccountVaultUser>("GET", "/_control/account/me");
    },
    async currentAccount() {
      return await controlRequest<AccountVaultCurrentView>("GET", "/_control/account/current");
    },
    async logout() {
      const value = await controlRequest<{ upstreamSignedOut?: unknown }>("POST", "/_control/account/logout", {});
      return { upstreamSignedOut: value?.upstreamSignedOut === true };
    },
    async assertAccountSnapshot(snapshot) {
      await controlRequest<{ matched?: unknown }>("POST", "/_control/account/assertSnapshot", { snapshot });
    },
    async invalidateWorkbenchToken(tokenSha256) {
      await controlRequest<{ invalidated?: unknown }>(
        "POST",
        "/_control/account/invalidateWorkbenchToken",
        tokenSha256 ? { tokenSha256 } : {},
      );
    },
    async verifySameAccountToken(token, requireLiveCheck = false) {
      return await controlRequest<{ userId: string; tenant: TenantId }>(
        "POST",
        "/_control/account/verifySameAccountToken",
        { token, requireLiveCheck },
      );
    },
    async siteEntitlement(tenant) {
      return await controlRequest<AccountVaultSiteEntitlementResult>(
        "POST",
        "/_control/account/entitlement",
        tenant !== undefined ? { tenant } : {},
      );
    },
    async listGatewayModels(tenant, fresh = false, signal) {
      return await controlRequest<AccountVaultGatewayModelsResult>(
        "POST",
        "/_control/account/gatewayModels",
        { ...(tenant !== undefined ? { tenant } : {}), fresh },
        signal,
      );
    },
    async gatewayVideoRequest(requestId, modelId, tenant, signal) {
      const value = await controlRequest<{ taskId?: string | null }>(
        "POST",
        "/_control/account/gatewayVideoRequest",
        { requestId, modelId, ...(tenant !== undefined ? { tenant } : {}) },
        signal,
      );
      return typeof value?.taskId === "string" ? value.taskId : null;
    },
    async gatewayDownloadPolicy(requestId, tenant, signal) {
      return await controlRequest<AccountVaultDownloadPolicy>(
        "POST",
        "/_control/account/gatewayDownloadPolicy",
        { requestId, ...(tenant !== undefined ? { tenant } : {}) },
        signal,
      );
    },
    async relayOrigin() {
      const value = await controlRequest<{ workerOrigin?: unknown }>("GET", "/_control/account/relayOrigin");
      if (typeof value?.workerOrigin !== "string" || !value.workerOrigin) {
        throw unavailable("ACCOUNT_VAULT_INVALID");
      }
      return value.workerOrigin;
    },
    async publishRelayClientMetadata(client, force = false) {
      await controlRequest<{ published?: unknown }>(
        "POST",
        "/_control/account/relayPublishMetadata",
        { ...client, force },
      );
    },
    async listRelayDevices(excludeDeviceId, expected) {
      return await controlRequest<AccountVaultRelayDevicesResult>(
        "POST",
        "/_control/account/relayDevices",
        {
          ...(excludeDeviceId !== undefined ? { excludeDeviceId } : {}),
          ...(expected !== undefined ? { expected } : {}),
        },
      );
    },
    async enableRelayDevice(deviceId, expected) {
      return await controlRequest<AccountVaultRelayDeviceItem>(
        "POST",
        "/_control/account/relayEnableDevice",
        {
          deviceId,
          ...(expected !== undefined ? { expected } : {}),
        },
      );
    },
    async registerLanTarget(input) {
      return await controlRequest<AccountVaultRegisterLanTargetResult>(
        "POST",
        "/_control/account/registerLanTarget",
        input,
      );
    },
    async relayStart(input) {
      return await controlRequest<AccountVaultRelayAgentStatus>("POST", "/_control/relay/start", input);
    },
    async relayStop() {
      return await controlRequest<AccountVaultRelayAgentStatus>("POST", "/_control/relay/stop", {});
    },
    async relayUpdateConfig(input) {
      return await controlRequest<AccountVaultRelayAgentStatus>("POST", "/_control/relay/updateConfig", input);
    },
    async relayStatus() {
      return await controlRequest<AccountVaultRelayAgentStatus>("GET", "/_control/relay/status");
    },
    async relayNotifyAccountChange() {
      await controlRequest<{ notified?: unknown }>("POST", "/_control/relay/notifyAccountChange", {});
    },
    gatewayProxyEndpoint(mode) {
      assertOpen();
      return { url: `${origin}/a/gateway/${mode}`, proxyToken };
    },
    workbenchProxyEndpoint() {
      assertOpen();
      return { url: `${origin}/a/workbench`, proxyToken };
    },
    relayCloudProxyEndpoint() {
      assertOpen();
      return { url: `${origin}/a/relay-cloud`, proxyToken };
    },
    relayLanProxyEndpoint(targetId) {
      assertOpen();
      return { url: `${origin}/a/relay-lan/${encodeURIComponent(targetId)}`, proxyToken };
    },
  };

  authority = generation;
  proxyConnection = { proxyUrl: origin, proxyToken };
  return {
    close() {
      // 保持 authorityExpected = true，确保关闭或断线后绝不静默降级回 Bun 读旧加密文件。
      if (authority === generation) {
        authority = undefined;
        proxyConnection = undefined;
      }
      lifetime.abort();
    },
  };
}
