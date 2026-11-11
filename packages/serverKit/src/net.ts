import { lookup } from "node:dns/promises";
import { isIP } from "node:net";

export type NetworkTargetKind = "public" | "private" | "fakeIp";

const privateHostSuffixes = [".localhost", ".local", ".internal", ".localdomain", ".home.arpa", ".lan", ".metadata.goog"];
const privateExactHosts = new Set([
  "localhost", "local", "internal", "localdomain", "home.arpa", "lan",
  "metadata", "instance-data", "metadata.goog", "metadata.tencentyun.com",
]);

function classifyIpv4Octets(parts: readonly number[]): NetworkTargetKind | "invalid" {
  if (parts.length !== 4 || parts.some(n => !Number.isInteger(n) || n < 0 || n > 255)) return "invalid";
  const [a = 0, b = 0, c = 0] = parts;
  // Clash/Mihomo/Surge 等 TUN 代理的默认 Fake-IP 网段（RFC 2544 198.18.0.0/15），单独标记供 DNS 解析结果判别。
  if (a === 198 && (b === 18 || b === 19)) return "fakeIp";
  if (a === 0 || a === 10 || a === 127) return "private";
  if (a === 100 && b >= 64 && b <= 127) return "private";
  if (a === 169 && b === 254) return "private";
  if (a === 172 && b >= 16 && b <= 31) return "private";
  if (a === 192 && b === 0 && (c === 0 || c === 2)) return "private";
  if (a === 192 && b === 88 && c === 99) return "private";
  if (a === 192 && b === 168) return "private";
  if (a === 198 && b === 51 && c === 100) return "private";
  if (a === 203 && b === 0 && c === 113) return "private";
  if (a >= 224) return "private";
  return "public";
}

function parseIpv6Bytes(rawHost: string): Uint8Array | null {
  let canonical: string;
  try {
    const unwrapped = rawHost.startsWith("[") && rawHost.endsWith("]") ? rawHost.slice(1, -1) : rawHost;
    const zoneIndex = unwrapped.indexOf("%");
    const clean = zoneIndex === -1 ? unwrapped : unwrapped.slice(0, zoneIndex);
    if (!clean || clean.includes("[") || clean.includes("]")) return null;
    const parsed = new URL(`http://[${clean}]`);
    if (!parsed.hostname.startsWith("[") || !parsed.hostname.endsWith("]")) return null;
    canonical = parsed.hostname.slice(1, -1).toLowerCase();
  } catch {
    return null;
  }
  const halves = canonical.split("::");
  if (halves.length > 2) return null;
  const parseSide = (side: string): number[] | null => {
    if (!side) return [];
    const words: number[] = [];
    for (const token of side.split(":")) {
      if (token.includes(".")) {
        const octets = token.split(".").map(Number);
        if (octets.length !== 4 || octets.some(n => !Number.isInteger(n) || n < 0 || n > 255)) return null;
        words.push(((octets[0]! << 8) | octets[1]!) & 0xffff, ((octets[2]! << 8) | octets[3]!) & 0xffff);
      } else {
        if (!/^[0-9a-f]{1,4}$/.test(token)) return null;
        words.push(parseInt(token, 16));
      }
    }
    return words;
  };
  const left = parseSide(halves[0] ?? "");
  const right = halves.length === 2 ? parseSide(halves[1] ?? "") : [];
  if (!left || !right) return null;
  const missing = 8 - (left.length + right.length);
  if ((halves.length === 1 && missing !== 0) || (halves.length === 2 && missing < 1)) return null;
  const words = [...left, ...new Array<number>(missing).fill(0), ...right];
  if (words.length !== 8) return null;
  const bytes = new Uint8Array(16);
  for (let i = 0; i < 8; i++) {
    bytes[i * 2] = (words[i]! >>> 8) & 0xff;
    bytes[i * 2 + 1] = words[i]! & 0xff;
  }
  return bytes;
}

function classifyIpv6Bytes(bytes: Uint8Array): NetworkTargetKind {
  const b0 = bytes[0]!;
  const b1 = bytes[1]!;
  const b2 = bytes[2]!;
  const b3 = bytes[3]!;
  // IPv4 映射地址 ::ffff:0:0/96 按内嵌 IPv4 判别（含回环、私网、链路本地、CGNAT、Fake-IP 等）。
  if (bytes.slice(0, 10).every(v => v === 0) && bytes[10] === 0xff && bytes[11] === 0xff) {
    const mapped = classifyIpv4Octets([bytes[12]!, bytes[13]!, bytes[14]!, bytes[15]!]);
    return mapped === "invalid" ? "private" : mapped;
  }
  // NAT64 转换前缀 64:ff9b::/96 按内嵌 IPv4 判别。
  if (b0 === 0x00 && b1 === 0x64 && b2 === 0xff && b3 === 0x9b && bytes.slice(4, 12).every(v => v === 0)) {
    return classifyIpv4Octets([bytes[12]!, bytes[13]!, bytes[14]!, bytes[15]!]) === "public" ? "public" : "private";
  }
  // 非全球单播 2000::/3（含 :: 未指定、::1 回环、::/96、100::/64、fc00::/7 唯一本地、fe80::/10 链路本地、ff00::/8 组播）一律算内网。
  if ((b0 & 0xe0) !== 0x20) return "private";
  if (b0 === 0x20 && b1 === 0x01) {
    if ((b2 & 0xfe) === 0x00) return "private";
    if (b2 === 0x0d && b3 === 0xb8) return "private";
  }
  if (b0 === 0x20 && b1 === 0x02) {
    return classifyIpv4Octets([b2, b3, bytes[4]!, bytes[5]!]) === "public" ? "public" : "private";
  }
  if (b0 === 0x3f && (b1 & 0xf0) === 0xf0) return "private";
  return "public";
}

export function classifyIpAddress(rawIp: string): NetworkTargetKind | "invalid" {
  const trimmed = rawIp.trim().toLowerCase();
  if (!trimmed) return "invalid";
  if (trimmed.startsWith("[") || trimmed.includes(":")) {
    const bytes = parseIpv6Bytes(trimmed);
    return bytes ? classifyIpv6Bytes(bytes) : "invalid";
  }
  const stripped = trimmed.replace(/\.+$/, "");
  if (!stripped || stripped.startsWith(".") || stripped.includes("..")) return "invalid";
  if (isIP(stripped) === 4) return classifyIpv4Octets(stripped.split(".").map(Number));
  try {
    const parsed = new URL(`http://${stripped}`);
    if (parsed.port || parsed.username || parsed.password || parsed.pathname !== "/" || parsed.search || parsed.hash) return "invalid";
    if (isIP(parsed.hostname) === 4) return classifyIpv4Octets(parsed.hostname.split(".").map(Number));
  } catch {
    return "invalid";
  }
  return "invalid";
}

export function isFakeIpAddress(rawIp: string): boolean {
  return classifyIpAddress(rawIp) === "fakeIp";
}

export function isPrivateOrReservedIp(rawIp: string): boolean {
  const kind = classifyIpAddress(rawIp);
  return kind === "private" || kind === "fakeIp";
}

export function classifyNetworkHost(rawHostOrUrl: string | URL): { kind: NetworkTargetKind; hostname: string; isIpLiteral: boolean } {
  let raw = "";
  if (rawHostOrUrl instanceof URL) {
    if (!["http:", "https:"].includes(rawHostOrUrl.protocol) || rawHostOrUrl.username || rawHostOrUrl.password) {
      return { kind: "private", hostname: "", isIpLiteral: false };
    }
    raw = rawHostOrUrl.hostname;
  } else {
    const trimmed = rawHostOrUrl.trim();
    if (/^[a-z][a-z0-9+.-]*:\/\//i.test(trimmed)) {
      try {
        const parsed = new URL(trimmed);
        if (!["http:", "https:"].includes(parsed.protocol) || parsed.username || parsed.password) {
          return { kind: "private", hostname: "", isIpLiteral: false };
        }
        raw = parsed.hostname;
      } catch {
        return { kind: "private", hostname: "", isIpLiteral: false };
      }
    } else {
      raw = trimmed;
    }
  }
  const lowered = raw.trim().toLowerCase();
  if (!lowered || lowered.includes("/") || lowered.includes("?") || lowered.includes("#") || lowered.includes("@") || /\s/.test(lowered)) {
    return { kind: "private", hostname: "", isIpLiteral: false };
  }
  if (lowered.startsWith("[") || lowered.includes(":")) {
    if (lowered.startsWith("[") !== lowered.endsWith("]")) return { kind: "private", hostname: "", isIpLiteral: false };
    const bytes = parseIpv6Bytes(lowered);
    if (!bytes) return { kind: "private", hostname: "", isIpLiteral: true };
    const unwrapped = lowered.startsWith("[") ? lowered.slice(1, -1) : lowered;
    const clean = unwrapped.replace(/%.*$/, "");
    const canonical = new URL(`http://[${clean}]`).hostname.toLowerCase();
    return { kind: classifyIpv6Bytes(bytes), hostname: canonical, isIpLiteral: true };
  }
  const stripped = lowered.replace(/\.+$/, "");
  if (!stripped || stripped.startsWith(".") || stripped.includes("..")) {
    return { kind: "private", hostname: "", isIpLiteral: false };
  }
  let canonical: string;
  try {
    const parsed = new URL(`http://${stripped}`);
    if (parsed.port || parsed.username || parsed.password || parsed.pathname !== "/" || parsed.search || parsed.hash) {
      return { kind: "private", hostname: "", isIpLiteral: false };
    }
    canonical = parsed.hostname.toLowerCase().replace(/\.+$/, "");
  } catch {
    return { kind: "private", hostname: "", isIpLiteral: false };
  }
  if (!canonical) return { kind: "private", hostname: "", isIpLiteral: false };
  if (isIP(canonical) === 4) {
    const kind = classifyIpv4Octets(canonical.split(".").map(Number));
    return { kind: kind === "invalid" ? "private" : kind, hostname: canonical, isIpLiteral: true };
  }
  const lastLabel = canonical.split(".").pop() ?? "";
  if (/^\d+$/.test(lastLabel) || /^0x/i.test(lastLabel) || !canonical.includes(".")) {
    return { kind: "private", hostname: canonical, isIpLiteral: false };
  }
  if (privateExactHosts.has(canonical) || privateHostSuffixes.some(suffix => canonical.endsWith(suffix))) {
    return { kind: "private", hostname: canonical, isIpLiteral: false };
  }
  return { kind: "public", hostname: canonical, isIpLiteral: false };
}

export function isPrivateNetworkHost(rawHostOrUrl: string | URL): boolean {
  return classifyNetworkHost(rawHostOrUrl).kind !== "public";
}

// ACT: DNS 预检与调用方实际发起连接之间仍存在 DNS rebinding 窗口；Fake-IP（198.18.0.0/15）下解析结果只含公网地址或 Fake-IP 时按交给代理的公网域名放行，若局域网域名在代理中被规则直连仍可能到达内网。IP 字面量即使是 Fake-IP 也一律拦截。
export async function resolvePublicNetworkUrl(
  rawUrl: string | URL,
  options: {
    signal?: AbortSignal;
    allowPrivateNetwork?: boolean;
    forbiddenMessage?: string;
    forbiddenStatus?: number;
  } = {},
): Promise<{ url: URL; addresses: { address: string; family: number }[]; fakeIp: boolean }> {
  let url: URL;
  try { url = new URL(typeof rawUrl === "string" ? rawUrl : rawUrl.href); }
  catch { throw Object.assign(new Error("目标地址无效，请使用完整的 HTTP/HTTPS 地址"), { status: 400 }); }
  if (!["http:", "https:"].includes(url.protocol) || url.username || url.password) {
    throw Object.assign(new Error("仅支持不含账号密码的 HTTP/HTTPS 地址"), { status: 400 });
  }
  url.hash = "";
  const hostInfo = classifyNetworkHost(url.hostname);
  if (!hostInfo.hostname) {
    throw Object.assign(new Error("目标主机名无效"), { status: 400 });
  }
  url.hostname = hostInfo.hostname;
  if (hostInfo.kind === "fakeIp") {
    throw Object.assign(new Error(options.forbiddenMessage ?? "禁止访问字面 Fake-IP 地址"), { status: options.forbiddenStatus ?? 403 });
  }
  if (options.allowPrivateNetwork) {
    return { url, addresses: [], fakeIp: false };
  }
  const reject = () => {
    throw Object.assign(
      new Error(options.forbiddenMessage ?? "已拦截访问本机、内网或保留网络地址"),
      { status: options.forbiddenStatus ?? 403 },
    );
  };
  if (hostInfo.kind !== "public") reject();
  if (hostInfo.isIpLiteral) {
    const unwrapped = hostInfo.hostname.replace(/^\[|\]$/g, "");
    return { url, addresses: [{ address: unwrapped, family: isIP(unwrapped) === 6 ? 6 : 4 }], fakeIp: false };
  }
  options.signal?.throwIfAborted();
  const lookupFn = (hostname: string) => lookup(hostname, { all: true, verbatim: true });
  let onAbort = () => {};
  let records: readonly { address: string; family: number }[];
  try {
    records = await (options.signal
      ? Promise.race([
          lookupFn(hostInfo.hostname),
          new Promise<never>((_, rejectAbort) => {
            onAbort = () => rejectAbort(options.signal!.reason ?? new Error("请求已中止"));
            options.signal!.addEventListener("abort", onAbort, { once: true });
            if (options.signal!.aborted) onAbort();
          }),
        ]).finally(() => options.signal?.removeEventListener("abort", onAbort))
      : lookupFn(hostInfo.hostname));
  } catch (cause) {
    if (options.signal?.aborted) throw options.signal.reason ?? cause;
    throw Object.assign(new Error(`无法解析目标主机地址：${hostInfo.hostname}`), { status: 502, cause });
  }
  if (!records.length) {
    throw Object.assign(new Error(`无法解析目标主机地址：${hostInfo.hostname}`), { status: 502 });
  }
  const kinds = records.map(record => classifyIpAddress(record.address));
  // 双栈或代理部分劫持时可能同时返回公网与 Fake-IP；两者都可放行，任一内网或无效解析结果即拒绝。
  if (kinds.some(kind => kind !== "public" && kind !== "fakeIp")) reject();
  return { url, addresses: records.map(item => ({ address: item.address, family: item.family })), fakeIp: kinds.some(kind => kind === "fakeIp") };
}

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
