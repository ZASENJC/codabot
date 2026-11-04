import { isIP } from "node:net";
import { isPrivateOrReservedIp } from "@coda/identity/oidc";

export function assertHttpsOrLoopbackOrigin(raw: string, label: string): URL {
  let url: URL;
  try { url = new URL(raw); }
  catch { throw new Error(`${label} 必须是合法的 URL`); }
  const isDev = process.env.NODE_ENV !== "production";
  const isLoopback = ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
  if (
    url.origin !== raw ||
    url.username ||
    url.password ||
    url.search ||
    url.hash ||
    url.pathname !== "/" ||
    (isLoopback ? (!isDev || (url.protocol !== "https:" && url.protocol !== "http:")) : url.protocol !== "https:")
  ) {
    throw new Error(`${label} 必须是 HTTPS 根地址；仅非生产本机验证允许 loopback 地址`);
  }
  if (!isLoopback && isPrivateOrReservedIp(url.hostname)) {
    throw new Error(`${label} 禁止使用私网或保留 IP 地址`);
  }
  return url;
}

// 解析 Express trust proxy 白名单：逗号分隔的 IP 或 CIDR，未配置时不信任任何代理。
export function parseTrustedProxies(raw: string | undefined, label: string): string[] | false {
  const entries = (raw ?? "").split(",").map(item => item.trim()).filter(Boolean);
  if (entries.length === 0) return false;
  for (const entry of entries) {
    const parts = entry.split("/");
    if (parts.length > 2) throw new Error(`${label} 包含无效代理地址: ${entry}`);
    const family = isIP(parts[0]!);
    if (family === 0) throw new Error(`${label} 必须为 IP 或 CIDR: ${entry}`);
    if (parts.length === 2) {
      const prefixText = parts[1]!;
      if (!/^\d+$/.test(prefixText)) throw new Error(`${label} CIDR 掩码无效: ${entry}`);
      const prefix = Number(prefixText);
      if (prefix <= 0 || prefix > (family === 4 ? 32 : 128)) throw new Error(`${label} CIDR 掩码范围无效: ${entry}`);
    }
  }
  return entries;
}

// IPv4 原样返回；IPv4 映射地址还原为 IPv4；IPv6 按 /64 聚合，防止单主机轮换地址绕过限流。
export function normalizeClientIp(raw: string | undefined): string {
  const ip = (raw ?? "").trim().replace(/%.*$/, "");
  if (!ip) return "unknown";
  const mapped = /^::ffff:(\d{1,3}(?:\.\d{1,3}){3})$/i.exec(ip);
  if (mapped) return mapped[1]!;
  if (isIP(ip) !== 6) return ip;
  return `${expandIpv6(ip).slice(0, 4).map(part => parseInt(part, 16).toString(16)).join(":")}::/64`;
}

function expandIpv6(ip: string): string[] {
  let text = ip.toLowerCase();
  const dotted = /(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(text);
  if (dotted) {
    const [a, b, c, d] = dotted.slice(1).map(Number) as [number, number, number, number];
    text = `${text.slice(0, dotted.index)}${((a << 8) | b).toString(16)}:${((c << 8) | d).toString(16)}`;
  }
  const [head = "", tail] = text.split("::");
  const headParts = head ? head.split(":") : [];
  if (tail === undefined) return headParts;
  const tailParts = tail ? tail.split(":") : [];
  return [...headParts, ...new Array<string>(8 - headParts.length - tailParts.length).fill("0"), ...tailParts];
}
