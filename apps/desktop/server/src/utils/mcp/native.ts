// 桌面缺省由 Rust 宿主（N3-A）负责外部 MCP 的连接、解析与解包，Android 继续使用 Bun 客户端。
import { requireProviderVaultProxyConnection } from "@/utils/desktop/providerVaultAuthority";

let nativeMcpManaged = false;

export function setNativeMcpManaged(enabled: boolean) {
  nativeMcpManaged = enabled;
}

export function usesNativeMcp() {
  return nativeMcpManaged;
}

type Envelope<T> = { ok?: boolean; value?: T; status?: number; message?: string };

/** 经外壳的回环受信代理调用。试连与解包比普通控制请求慢，时限单独放宽。 */
export async function nativeMcp<T>(op: string, args: object = {}, timeoutMs = 60_000): Promise<T> {
  const { proxyUrl, proxyToken } = requireProviderVaultProxyConnection();
  let status = 503;
  let result: Envelope<T> | undefined;
  try {
    const response = await fetch(new URL("/_control/mcpClient", proxyUrl), {
      method: "POST",
      headers: { "Content-Type": "application/json", "x-coda-vault-proxy-token": proxyToken },
      body: JSON.stringify({ op, ...args }),
      redirect: "error",
      signal: AbortSignal.timeout(timeoutMs),
    });
    status = response.status;
    result = await response.json() as Envelope<T>;
  } catch {
    result = undefined;
  }
  if (result?.ok !== true) {
    const failure = result?.status ?? (status >= 400 ? status : 503);
    throw Object.assign(new Error(failure < 500 && result?.message ? result.message : "服务暂时不可用，请稍后再试"), { status: failure });
  }
  return result.value as T;
}
