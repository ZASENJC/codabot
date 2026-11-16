import { isPartnerSession, partnerSessionPrefix } from "@coda/identity/partnerSignature";
import type { GatewaySites } from "./host";

// 发往站点的鉴权头：伙伴会话（`pts_`）按 Coda 合作站点协议走 S2S 签名 + `X-Partner-Session`，不发 Authorization；
// 其他凭据（站点登录令牌、`sk-`）仍走 Bearer。签名覆盖实际发送的字节，调用方必须把同一份 body 交给 fetch。
export function createSiteAuth(sites: GatewaySites) {
  return function siteRequestHeaders(origin: string, credential: string, method: string, pathWithQuery: string, body?: Uint8Array): Record<string, string> {
    // 按前缀分流：凡 `pts_` 开头一律视为伙伴会话，格式不符或网关未配置该站点的伙伴客户端时不发请求，绝不退回 Bearer。
    if (!credential.startsWith(partnerSessionPrefix)) return { Authorization: `Bearer ${credential}` };
    const signer = sites.sites.find(site => site.origin === origin)?.partnerSigner;
    if (!signer || !isPartnerSession(credential)) throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, upstreamNotAccepted: true });
    return { ...signer.headers(method, pathWithQuery, body), "X-Partner-Session": credential };
  };
}

