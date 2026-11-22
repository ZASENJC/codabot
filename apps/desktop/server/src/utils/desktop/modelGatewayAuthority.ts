// Tauri 桌面模型统一受信网关适配层：复用意图相同的回环代理地址与 256-bit 令牌，
// 提供在线账号与离线自定义供应商的零网络预检、模型端点构造与集中取消，绝不降级回直连。
import type { TenantId } from "@coda/identity/types";
import {
  accountProxyErrorHeader,
  accountVaultProxyTokenHeader,
  isAccountVaultAuthorityExpected,
  requireAccountVaultProxyConnection,
} from "@/utils/desktop/accountVaultAuthority";
import {
  isProviderVaultAuthorityExpected,
  providerProxyErrorHeader,
  requireProviderVaultProxyConnection,
} from "@/utils/desktop/providerVaultAuthority";

export const modelErrorCodeHeader = "x-coda-model-error-code";
export const modelNoChargeHeader = "x-coda-model-no-charge";
export const modelIdHeader = "x-coda-model-id";
export const modelRequestIdHeader = "x-coda-model-request-id";
export const modelDeviceAccessHeader = "x-coda-device-access";

export type ModelGatewayProtocol =
  | "openAiCompletions"
  | "openAiResponses"
  | "anthropicMessages"
  | "openAiFilesUpload"
  | "openAiFilesDelete";

export type ModelGatewayDeviceAccess = "localOwner" | "remote";
export type ModelGatewayCustomFamily = "openai" | "anthropic";

interface PreflightEnvelope {
  ok?: boolean;
  status?: number;
  code?: string;
  message?: string;
}

const preflightTimeoutMs = 15000;
const cancelTimeoutMs = 5000;

function unavailable(code: "MODEL_GATEWAY_UNAVAILABLE" | "MODEL_GATEWAY_TIMEOUT" = "MODEL_GATEWAY_UNAVAILABLE") {
  return Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, code });
}

function mapPreflightFailure(httpStatus: number, envelope: PreflightEnvelope | null) {
  const status = typeof envelope?.status === "number" && envelope.status >= 400 && envelope.status < 600
    ? envelope.status
    : (httpStatus >= 400 && httpStatus < 600 ? httpStatus : 503);
  if (status >= 500) {
    return unavailable("MODEL_GATEWAY_UNAVAILABLE");
  }
  const code = typeof envelope?.code === "string" && envelope.code ? envelope.code : "MODEL_GATEWAY_ERROR";
  const message = typeof envelope?.message === "string" && envelope.message ? envelope.message : "模型请求被拒绝";
  return Object.assign(new Error(message), { status, code });
}

function requireConnection(kind: "online" | "custom"): { proxyUrl: string; proxyToken: string } {
  try {
    return kind === "online"
      ? requireAccountVaultProxyConnection()
      : requireProviderVaultProxyConnection();
  } catch {
    throw unavailable("MODEL_GATEWAY_UNAVAILABLE");
  }
}

async function postPreflight(
  connection: { proxyUrl: string; proxyToken: string },
  path: string,
  body: Record<string, unknown>,
  callerSignal?: AbortSignal,
): Promise<void> {
  callerSignal?.throwIfAborted();
  const timeout = AbortSignal.timeout(preflightTimeoutMs);
  const signal = callerSignal ? AbortSignal.any([callerSignal, timeout]) : timeout;
  let response: Response;
  try {
    response = await fetch(`${connection.proxyUrl}${path}`, {
      method: "POST",
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
        [accountVaultProxyTokenHeader]: connection.proxyToken,
      },
      body: JSON.stringify(body),
      redirect: "error",
      signal,
    });
  } catch (error) {
    if (callerSignal?.aborted) throw callerSignal.reason ?? error;
    throw unavailable(timeout.aborted ? "MODEL_GATEWAY_TIMEOUT" : "MODEL_GATEWAY_UNAVAILABLE");
  }
  let parsed: PreflightEnvelope | null = null;
  try {
    parsed = await response.json() as PreflightEnvelope;
  } catch {
    parsed = null;
  }
  if (!response.ok || parsed?.ok !== true) {
    throw mapPreflightFailure(response.status, parsed);
  }
}

export function isOnlineModelGatewayExpected(): boolean {
  return isAccountVaultAuthorityExpected();
}

export function isCustomModelGatewayExpected(): boolean {
  return isProviderVaultAuthorityExpected();
}

export async function preflightOnlineModel(input: {
  modelId: string;
  tenant: TenantId;
  epoch: string | number;
  protocol: ModelGatewayProtocol;
  signal?: AbortSignal;
}): Promise<void> {
  const connection = requireConnection("online");
  await postPreflight(
    connection,
    "/_control/model/online/preflight",
    {
      modelId: input.modelId,
      tenant: input.tenant,
      epoch: String(input.epoch),
      protocol: input.protocol,
    },
    input.signal,
  );
}

export async function preflightCustomModel(input: {
  providerId: string;
  modelId: string;
  protocol: ModelGatewayProtocol;
  deviceAccess: ModelGatewayDeviceAccess;
  signal?: AbortSignal;
}): Promise<void> {
  const connection = requireConnection("custom");
  await postPreflight(
    connection,
    "/_control/model/custom/preflight",
    {
      providerId: input.providerId,
      modelId: input.modelId,
      protocol: input.protocol,
      deviceAccess: input.deviceAccess,
    },
    input.signal,
  );
}

export function onlineModelEndpoint(): { url: string; proxyToken: string } {
  const { proxyUrl, proxyToken } = requireConnection("online");
  return { url: `${proxyUrl}/m/online/v1`, proxyToken };
}

export function customModelEndpoint(
  providerId: string,
  family: ModelGatewayCustomFamily,
): { url: string; proxyToken: string } {
  const { proxyUrl, proxyToken } = requireConnection("custom");
  return { url: `${proxyUrl}/m/custom/${encodeURIComponent(providerId)}/${family}`, proxyToken };
}

export async function cancelModelRequest(requestId: string): Promise<boolean> {
  const trimmed = requestId.trim();
  if (!trimmed) return false;
  const connections: Array<{ proxyUrl: string; proxyToken: string }> = [];
  const seen = new Set<string>();
  for (const getter of [requireProviderVaultProxyConnection, requireAccountVaultProxyConnection]) {
    try {
      const conn = getter();
      if (!seen.has(conn.proxyUrl)) {
        seen.add(conn.proxyUrl);
        connections.push(conn);
      }
    } catch {
      // 该侧代理尚未连接或已关闭，跳过并尝试下一个可用连接。
    }
  }
  for (const connection of connections) {
    try {
      const response = await fetch(`${connection.proxyUrl}/_control/model/cancel`, {
        method: "POST",
        headers: {
          Accept: "application/json",
          "Content-Type": "application/json",
          [accountVaultProxyTokenHeader]: connection.proxyToken,
        },
        body: JSON.stringify({ requestId: trimmed }),
        redirect: "error",
        signal: AbortSignal.timeout(cancelTimeoutMs),
      });
      if (!response.ok) continue;
      const parsed = await response.json().catch(() => null) as { cancelled?: unknown } | null;
      return parsed?.cancelled === true;
    } catch {
      // 取消通知属于尽力而为，不抛出未捕获异常。
    }
  }
  return false;
}

export function isModelGatewayProxyError(headers: Headers): boolean {
  return Boolean(
    headers.get(providerProxyErrorHeader)
    || headers.get(accountProxyErrorHeader)
    || headers.get(modelErrorCodeHeader),
  );
}
