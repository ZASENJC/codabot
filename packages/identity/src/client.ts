import type { TenantId } from "./types";

export type IdentityUser = {
  id: string;
  username: string;
  displayName: string;
  email?: string;
  tenant?: TenantId;
  issuer?: string;
};

// Cookie 由浏览器持有；客户端不读取或保存本站令牌、上游凭据。
export function createIdentityClient(fetchRequest: typeof fetch = fetch, basePath = "/api/cloud/auth") {
  async function request<T>(path: string, body?: unknown): Promise<T> {
    const response = await fetchRequest(`${basePath}/${path}`, {
      method: body === undefined ? "GET" : "POST", credentials: "same-origin", cache: "no-store",
      ...(body === undefined ? {} : { headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }),
      signal: AbortSignal.timeout(30000),
    });
    const result = await response.json().catch(() => null) as { code?: number; data?: T; message?: string } | null;
    if (!response.ok || !result || result.code !== 200) throw Object.assign(new Error(result?.message || "账号请求失败"), { status: response.status });
    return result.data as T;
  }
  function query(siteId: TenantId) { return new URLSearchParams({ siteId }).toString(); }
  return {
    // 网页会话由 Cookie 决定站点；桌面按站点读取本机记录时才需要显式查询参数。
    me: (siteId?: TenantId) => request<IdentityUser>(siteId ? `me?${query(siteId)}` : "me"),
    logout: (siteId?: TenantId) => request<{ upstreamSignedOut: boolean }>("logout", siteId ? { siteId } : {}),
  };
}
