// 仅在 Tauri 父子私有控制通道握手后绑定 Rust 离线自定义供应商 Vault 权威与本机受信代发代理；
// 不暴露给前端、插件或外部网络。零外部业务依赖，避免在 CODA_DATA_DIR 就绪前触发 conf 初始化。
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";

export type ProviderProxyMode = "openai-v1" | "base" | "media" | "anthropic";
export const providerProxyErrorHeader = "x-coda-provider-proxy-error";

export interface ProviderVaultView {
  id: string;
  name: string;
  protocol: "openai" | "openaiCompletions" | "openaiResponses" | "anthropic";
  baseUrl: string;
  hasApiKey: boolean;
  apiKeyMasked: string;
  enabled: boolean;
  models: Array<{
    id: string;
    label: string;
    type: "text" | "image" | "video" | "audio" | "embedding";
    streaming?: boolean;
    toolCalls?: boolean;
    contextWindow?: number;
    maxOutputTokens?: number;
    reasoningLevels?: ThinkingLevel[];
  }>;
  createdAt: number;
  updatedAt: number;
}

export interface ProviderVaultSaveInput {
  id?: string;
  name?: string;
  protocol?: "openai" | "openaiCompletions" | "openaiResponses" | "anthropic";
  baseUrl?: string;
  apiKey?: string;
  clearApiKey?: boolean;
  enabled?: boolean;
  models?: Array<{
    id: string;
    label?: string;
    type?: "text" | "image" | "video" | "audio" | "embedding";
    streaming?: boolean;
    toolCalls?: boolean;
    contextWindow?: number;
    maxOutputTokens?: number;
    reasoningLevels?: ThinkingLevel[];
  }>;
}

export interface ProviderVaultAuthority {
  memory<T>(command: object): Promise<T>;
  list(): Promise<ProviderVaultView[]>;
  save(input: ProviderVaultSaveInput): Promise<ProviderVaultView>;
  remove(id: string): Promise<{ removed: boolean }>;
  proxyEndpoint(providerId: string, mode: ProviderProxyMode): { url: string; proxyToken: string };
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

let authority: ProviderVaultAuthority | undefined;
let proxyConnection: { proxyUrl: string; proxyToken: string } | undefined;
let authorityExpected = false;

function unavailable(code = "PROVIDER_VAULT_UNAVAILABLE", status = 503) {
  return Object.assign(new Error("服务暂时不可用，请稍后再试"), { status, code });
}

function mapControlFailure(httpStatus: number, envelope: ControlEnvelope<unknown> | null) {
  const status = typeof envelope?.status === "number" && envelope.status >= 400 && envelope.status < 600
    ? envelope.status
    : (httpStatus >= 400 && httpStatus < 600 ? httpStatus : 503);
  const code = typeof envelope?.code === "string" && envelope.code ? envelope.code : "PROVIDER_VAULT_ERROR";
  const message = status >= 500
    ? "服务暂时不可用，请稍后再试"
    : (typeof envelope?.message === "string" && envelope.message ? envelope.message : "供应商配置请求失败");
  return Object.assign(new Error(message), { status, code });
}

export function isProviderVaultAuthorityExpected() {
  return authorityExpected;
}

export function requireProviderVaultAuthority(): ProviderVaultAuthority {
  if (!authority) throw unavailable();
  return authority;
}

export function requireProviderVaultProxyConnection(): { proxyUrl: string; proxyToken: string } {
  if (!authority || !proxyConnection) throw unavailable();
  return { proxyUrl: proxyConnection.proxyUrl, proxyToken: proxyConnection.proxyToken };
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
export function attachProviderVaultAuthority(config: { proxyUrl: string; proxyToken: string }) {
  if (authority) throw new Error("离线供应商凭据权威已连接");
  const origin = validateProxyUrl(config.proxyUrl);
  const proxyToken = config.proxyToken;
  if (typeof proxyToken !== "string" || proxyToken.length < 32) {
    throw new Error("桌面凭据代理令牌无效");
  }
  authorityExpected = true;
  const lifetime = new AbortController();

  async function controlRequest<T>(method: "GET" | "POST", path: string, body?: unknown): Promise<T> {
    if (lifetime.signal.aborted) throw unavailable("PROVIDER_VAULT_CLOSED");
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
      throw unavailable(timeout.aborted ? "PROVIDER_VAULT_TIMEOUT" : "PROVIDER_VAULT_UNAVAILABLE");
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

  const generation: ProviderVaultAuthority = {
    memory: <T>(command: object) => controlRequest<T>("POST", "/_control/memory", command),
    async list() {
      const value = await controlRequest<ProviderVaultView[]>("GET", "/_control/providers");
      if (!Array.isArray(value)) throw unavailable("PROVIDER_VAULT_INVALID");
      return value;
    },
    async save(input) {
      return await controlRequest<ProviderVaultView>("POST", "/_control/providers/save", input);
    },
    async remove(id) {
      const value = await controlRequest<{ removed?: unknown }>("POST", "/_control/providers/remove", { id });
      return { removed: value?.removed === true };
    },
    proxyEndpoint(providerId, mode) {
      if (lifetime.signal.aborted) throw unavailable("PROVIDER_VAULT_CLOSED");
      return {
        url: `${origin}/p/${encodeURIComponent(providerId)}/${mode}`,
        proxyToken,
      };
    },
  };

  authority = generation;
  proxyConnection = { proxyUrl: origin, proxyToken };
  return {
    close() {
      // 保持 authorityExpected = true，确保关闭或断线后绝不静默降级回旧加密文件。
      if (authority === generation) {
        authority = undefined;
        proxyConnection = undefined;
      }
      lifetime.abort();
    },
  };
}
