import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, randomBytes, sign, timingSafeEqual, verify, type KeyObject } from "node:crypto";
import { lookup } from "node:dns/promises";
import { Agent as HttpAgent, request as httpRequest } from "node:http";
import { Agent as HttpsAgent, request as httpsRequest } from "node:https";
import { connect as connectTcp, isIP, type Socket } from "node:net";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { checkServerIdentity, connect as connectTls } from "node:tls";
import { z } from "zod";
import type { TenantId } from "./types";

export type { TenantId };

export type OidcPublicJwk = {
  kty: "EC";
  crv: "P-256";
  x: string;
  y: string;
  kid: string;
  use: "sig";
  alg: "ES256";
};

export type OidcPrivateJwk = OidcPublicJwk & {
  d: string;
};

export type OidcTokenAudience = "codaGateway" | "codaWorkbench" | "oidcUserinfo";

const baseClaimsSchema = z.object({
  iss: z.string().min(1).max(512),
  sub: z.string().min(1).max(256),
  sid: z.string().min(1).max(256),
  tenant: z.enum(["coda", "siteA", "siteB"]),
  aud: z.union([z.string().min(1).max(256), z.array(z.string().min(1).max(256)).min(1).max(8)]),
  azp: z.string().min(1).max(128),
  jti: z.string().min(1).max(128),
  iat: z.number().int().nonnegative(),
  nbf: z.number().int().nonnegative(),
  exp: z.number().int().positive(),
});

export const oidcAccessTokenClaimsSchema = baseClaimsSchema.extend({
  aud: z.enum(["codaGateway", "codaWorkbench", "oidcUserinfo"]),
  scope: z.string().min(1).max(512),
  familyId: z.uuid().optional(),
});

export type OidcAccessTokenClaims = z.infer<typeof oidcAccessTokenClaimsSchema>;

export const oidcIdTokenClaimsSchema = baseClaimsSchema.extend({
  nonce: z.string().min(1).max(256).optional(),
  auth_time: z.number().int().nonnegative().optional(),
  email: z.string().max(320).optional(),
  email_verified: z.boolean().optional(),
  preferred_username: z.string().min(1).max(256),
  name: z.string().min(1).max(256),
});

export type OidcIdTokenClaims = z.infer<typeof oidcIdTokenClaimsSchema>;

export const oidcUserInfoSchema = z.object({
  sub: z.string().min(1).max(256),
  tenant: z.enum(["coda", "siteA", "siteB"]),
  email: z.string().max(320).optional(),
  email_verified: z.boolean().optional(),
  preferred_username: z.string().min(1).max(256),
  name: z.string().min(1).max(256),
});

export type OidcUserInfo = z.infer<typeof oidcUserInfoSchema>;

export const oidcTokenResponseSchema = z.object({
  access_token: z.string().min(1).max(16384),
  token_type: z.literal("Bearer"),
  expires_in: z.number().int().positive(),
  refresh_token: z.string().min(43).max(256).optional(),
  id_token: z.string().min(1).max(16384).optional(),
  scope: z.string().min(1).max(512),
});

export type OidcTokenResponse = z.infer<typeof oidcTokenResponseSchema>;

export const oidcIntrospectionSchema = z.object({
  active: z.boolean(),
  sub: z.string().optional(),
  sid: z.string().optional(),
  tenant: z.enum(["coda", "siteA", "siteB"]).optional(),
  aud: z.string().optional(),
  client_id: z.string().optional(),
  scope: z.string().optional(),
  exp: z.number().int().optional(),
  iat: z.number().int().optional(),
  jti: z.string().optional(),
  username: z.string().optional(),
  displayName: z.string().optional(),
});

export type OidcIntrospectionResult = z.infer<typeof oidcIntrospectionSchema>;

const headerSchema = z.object({
  alg: z.literal("ES256"),
  typ: z.enum(["at+jwt", "JWT"]),
  kid: z.string().min(1).max(128),
});

function unauthorized(message: string) {
  return Object.assign(new Error(message), { status: 401 });
}

export function readJwtKid(token: string): string | null {
  if (typeof token !== "string" || token.length > 16384) return null;
  const header = token.split(".", 1)[0];
  if (!header || !/^[A-Za-z0-9_-]+$/.test(header)) return null;
  try {
    const parsed = JSON.parse(Buffer.from(header, "base64url").toString("utf8")) as { kid?: unknown };
    return typeof parsed.kid === "string" && parsed.kid.length > 0 && parsed.kid.length <= 128 ? parsed.kid : null;
  } catch {
    return null;
  }
}

const keyObjectCacheLimit = 16;
const keyObjectCacheTtlMs = 30_000;
const publicKeyObjects = new Map<string, { key: KeyObject; expiresAt: number }>();
const privateKeyObjects = new Map<string, { key: KeyObject; expiresAt: number }>();

function cachedKeyObject(cache: Map<string, { key: KeyObject; expiresAt: number }>, id: string, create: () => KeyObject): KeyObject {
  const now = Date.now();
  const hit = cache.get(id);
  if (hit && hit.expiresAt > now) return hit.key;
  if (hit) cache.delete(id);
  for (const [key, entry] of cache) {
    if (entry.expiresAt <= now) cache.delete(key);
  }
  const created = create();
  if (cache.size >= keyObjectCacheLimit) {
    const oldest = cache.keys().next().value;
    if (oldest !== undefined) cache.delete(oldest);
  }
  cache.set(id, { key: created, expiresAt: now + keyObjectCacheTtlMs });
  return created;
}

export function createOidcRandom(): string {
  return randomBytes(32).toString("base64url");
}

export function oidcTokenHash(token: string): string {
  if (!/^[A-Za-z0-9_-]{43,128}$/.test(token)) throw unauthorized("令牌格式无效");
  return createHash("sha256").update(token).digest("hex");
}

export function createPkcePair(): { verifier: string; challenge: string; method: "S256" } {
  const verifier = createOidcRandom();
  const challenge = createHash("sha256").update(verifier).digest("base64url");
  return { verifier, challenge, method: "S256" };
}

export function verifyPkceS256(verifier: string, challenge: string): boolean {
  if (!/^[A-Za-z0-9._~-]{43,128}$/.test(verifier) || !/^[A-Za-z0-9_-]{43}$/.test(challenge)) return false;
  const computed = Buffer.from(createHash("sha256").update(verifier).digest("base64url"), "utf8");
  const expected = Buffer.from(challenge, "utf8");
  if (computed.length !== expected.length) return false;
  return timingSafeEqual(computed, expected);
}

export function generateEs256SigningKey(): { kid: string; publicJwk: OidcPublicJwk; privateJwk: OidcPrivateJwk } {
  const { publicKey, privateKey } = generateKeyPairSync("ec", { namedCurve: "P-256" });
  const pub = publicKey.export({ format: "jwk" }) as { x: string; y: string };
  const priv = privateKey.export({ format: "jwk" }) as { x: string; y: string; d: string };
  const kid = createHash("sha256").update(`${pub.x}.${pub.y}`).digest("base64url").slice(0, 22);
  const publicJwk: OidcPublicJwk = { kty: "EC", crv: "P-256", x: pub.x, y: pub.y, kid, use: "sig", alg: "ES256" };
  const privateJwk: OidcPrivateJwk = { ...publicJwk, d: priv.d };
  return { kid, publicJwk, privateJwk };
}

export function signEs256Jwt({
  kid,
  privateJwk,
  typ,
  payload,
}: {
  kid: string;
  privateJwk: OidcPrivateJwk;
  typ: "at+jwt" | "JWT";
  payload: Record<string, unknown>;
}): string {
  const headerPart = Buffer.from(JSON.stringify({ alg: "ES256", typ, kid }), "utf8").toString("base64url");
  const payloadPart = Buffer.from(JSON.stringify(payload), "utf8").toString("base64url");
  const signingInput = `${headerPart}.${payloadPart}`;
  const key = cachedKeyObject(privateKeyObjects, `${privateJwk.kid}.${privateJwk.x}.${privateJwk.y}`, () => createPrivateKey({ key: privateJwk, format: "jwk" }));
  const signature = sign("SHA256", Buffer.from(signingInput, "utf8"), { key, dsaEncoding: "ieee-p1363" }).toString("base64url");
  return `${signingInput}.${signature}`;
}

export function verifyEs256Jwt(input: {
  token: string;
  keys: OidcPublicJwk[];
  issuer: string;
  audience: string;
  expectedTyp: "at+jwt";
  clockToleranceSeconds?: number;
  nowSeconds?: number;
  ignoreExpiration?: boolean;
}): OidcAccessTokenClaims;
export function verifyEs256Jwt(input: {
  token: string;
  keys: OidcPublicJwk[];
  issuer: string;
  audience: string;
  expectedTyp: "JWT";
  expectedNonce?: string;
  clockToleranceSeconds?: number;
  nowSeconds?: number;
  ignoreExpiration?: boolean;
}): OidcIdTokenClaims;
export function verifyEs256Jwt({
  token,
  keys,
  issuer,
  audience,
  expectedTyp,
  expectedNonce,
  clockToleranceSeconds = 30,
  nowSeconds = Math.floor(Date.now() / 1000),
  ignoreExpiration = false,
}: {
  token: string;
  keys: OidcPublicJwk[];
  issuer: string;
  audience: string;
  expectedTyp: "at+jwt" | "JWT";
  expectedNonce?: string;
  clockToleranceSeconds?: number;
  nowSeconds?: number;
  ignoreExpiration?: boolean;
}): OidcAccessTokenClaims | OidcIdTokenClaims {
  if (typeof token !== "string" || token.length > 16384) throw unauthorized("令牌无效");
  const parts = token.split(".");
  if (parts.length !== 3 || parts.some(part => !part || !/^[A-Za-z0-9_-]+$/.test(part))) {
    throw unauthorized("令牌结构无效");
  }
  let header: z.infer<typeof headerSchema>;
  let rawPayload: unknown;
  try {
    header = headerSchema.parse(JSON.parse(Buffer.from(parts[0]!, "base64url").toString("utf8")));
    rawPayload = JSON.parse(Buffer.from(parts[1]!, "base64url").toString("utf8"));
  } catch {
    throw unauthorized("令牌解析失败");
  }
  if (header.typ !== expectedTyp) throw unauthorized("令牌类型不匹配");
  const jwk = keys.find(item => item.kid === header.kid && item.kty === "EC" && item.crv === "P-256" && item.alg === "ES256");
  if (!jwk) throw unauthorized("签名密钥未知或已过期");
  const signingInput = Buffer.from(`${parts[0]}.${parts[1]}`, "utf8");
  const signature = Buffer.from(parts[2]!, "base64url");
  if (signature.length !== 64) throw unauthorized("令牌签名长度无效");
  const verified = verify("SHA256", signingInput, { key: cachedKeyObject(publicKeyObjects, `${jwk.kid}.${jwk.x}.${jwk.y}`, () => createPublicKey({ key: jwk, format: "jwk" })), dsaEncoding: "ieee-p1363" }, signature);
  if (!verified) throw unauthorized("令牌签名校验失败");

  const tolerance = Math.min(Math.max(0, clockToleranceSeconds), 30);
  const parsed = (expectedTyp === "at+jwt" ? oidcAccessTokenClaimsSchema : oidcIdTokenClaimsSchema).safeParse(rawPayload);
  if (!parsed.success) throw unauthorized("令牌声明不完整");
  const claims = parsed.data;
  if (claims.iss !== issuer) throw unauthorized("令牌签发方不匹配");
  const audMatch = Array.isArray(claims.aud) ? claims.aud.includes(audience) : claims.aud === audience;
  if (!audMatch) throw unauthorized("令牌受众不匹配");
  if (!ignoreExpiration && claims.exp <= nowSeconds - tolerance) throw unauthorized("令牌已过期");
  if (claims.iat > nowSeconds + tolerance) throw unauthorized("令牌签发时间无效");
  if (claims.nbf > nowSeconds + tolerance) throw unauthorized("令牌尚未生效");
  if (expectedNonce !== undefined && (claims as OidcIdTokenClaims).nonce !== expectedNonce) {
    throw unauthorized("令牌 nonce 不匹配");
  }
  return claims;
}

const maxControlPlaneBytes = 2 * 1024 * 1024;

function isPrivateOrReservedIpv4Parts(parts: readonly number[]): boolean {
  if (parts.length !== 4 || parts.some(n => !Number.isInteger(n) || n < 0 || n > 255)) return true;
  const [a = 0, b = 0, c = 0] = parts;
  if (a === 0 || a === 10 || a === 127) return true;
  if (a === 169 && b === 254) return true;
  if (a === 172 && b >= 16 && b <= 31) return true;
  if (a === 192 && b === 168) return true;
  if (a === 192 && b === 0 && (c === 0 || c === 2)) return true;
  if (a === 198 && (b === 18 || b === 19 || (b === 51 && c === 100))) return true;
  if (a === 203 && b === 0 && c === 113) return true;
  if (a === 100 && b >= 64 && b <= 127) return true;
  if (a >= 224) return true;
  return false;
}

function parseIpv6Bytes(rawHost: string): Uint8Array | null {
  let canonical: string;
  try {
    const bracketed = rawHost.startsWith("[") && rawHost.endsWith("]") ? rawHost : `[${rawHost}]`;
    const parsed = new URL(`http://${bracketed}`);
    if (!parsed.hostname.startsWith("[") || !parsed.hostname.endsWith("]")) return null;
    canonical = parsed.hostname.slice(1, -1).toLowerCase();
  } catch {
    return null;
  }
  const halves = canonical.split("::");
  if (halves.length > 2) return null;
  const parseSide = (side: string): number[] | null => {
    if (!side) return [];
    const tokens = side.split(":");
    const words: number[] = [];
    for (const token of tokens) {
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

export function isPrivateOrReservedIp(host: string): boolean {
  const unwrapped = host.startsWith("[") && host.endsWith("]") ? host.slice(1, -1) : host;
  const version = isIP(unwrapped);
  if (version === 4) {
    return isPrivateOrReservedIpv4Parts(unwrapped.split(".").map(Number));
  }
  if (version === 6 || host.startsWith("[")) {
    const bytes = parseIpv6Bytes(unwrapped);
    if (!bytes) return true;
    const b0 = bytes[0]!;
    const b1 = bytes[1]!;
    const b2 = bytes[2]!;
    const b3 = bytes[3]!;
    if (
      b0 === 0x00 && b1 === 0x64 && b2 === 0xff && b3 === 0x9b &&
      bytes.slice(4, 12).every(v => v === 0)
    ) {
      return isPrivateOrReservedIpv4Parts([bytes[12]!, bytes[13]!, bytes[14]!, bytes[15]!]);
    }
    if ((b0 & 0xe0) !== 0x20) return true;
    if (b0 === 0x20 && b1 === 0x01) {
      if (b2 === 0x00 && b3 === 0x00) return true;
      if (b2 === 0x00 && b3 === 0x02 && bytes[4] === 0x00 && bytes[5] === 0x00) return true;
      if (b2 === 0x00 && ((b3 & 0xf0) === 0x10 || (b3 & 0xf0) === 0x20)) return true;
      if (b2 === 0x0d && b3 === 0xb8) return true;
    }
    if (b0 === 0x20 && b1 === 0x02) {
      return isPrivateOrReservedIpv4Parts([b2, b3, bytes[4]!, bytes[5]!]);
    }
    return false;
  }
  return false;
}

// 只收录连接或 TLS 握手阶段失败的错误码，这类错误下上游不可能收到请求；其他错误一律按“可能已送达”处理。
const notDispatchedErrorCodes = new Set([
  "ECONNREFUSED", "ConnectionRefused", "ENOTFOUND", "EAI_AGAIN", "EHOSTUNREACH", "ENETUNREACH", "FailedToOpenSocket",
  "CERT_HAS_EXPIRED", "DEPTH_ZERO_SELF_SIGNED_CERT", "SELF_SIGNED_CERT_IN_CHAIN", "UNABLE_TO_VERIFY_LEAF_SIGNATURE",
  "UNABLE_TO_GET_ISSUER_CERT_LOCALLY", "ERR_TLS_CERT_ALTNAME_INVALID",
]);

function markNotDispatched<T extends object>(error: T): T & { upstreamNotAccepted: true } {
  return Object.assign(error, { upstreamNotAccepted: true as const });
}

// TUN 代理（Clash/Mihomo/Surge）Fake-IP 模式把域名解析到 RFC 2544 基准测试段 198.18.0.0/15，再按域名转发。
// ACT: 只覆盖常用的 IPv4 默认段；自定义 fake-ip-range 或 IPv6 Fake-IP 仍按保留地址拦截，需要时在此扩展。
function isFakeIpAddress(address: string): boolean {
  if (isIP(address) !== 4) return false;
  const [a, b] = address.split(".").map(Number);
  return a === 198 && (b === 18 || b === 19);
}

export function createSafeOutboundFetch(
  allowedOrigins: readonly string[],
  maxBytes = maxControlPlaneBytes,
  // allowFakeIp 只给桌面本机出站使用：仅放行域名解析得到的 Fake-IP，IP 字面量仍拦截，且仍强制 HTTPS 与证书主机名校验；服务端不得开启。
  options: {
    forbiddenStatus?: number;
    forbiddenMessage?: string;
    timeoutMs?: number;
    headersTimeoutMs?: number;
    bodyIdleTimeoutMs?: number;
    connectTimeoutMs?: number;
    allowFakeIp?: boolean;
  } = {},
): typeof fetch {
  const allowed = new Set(allowedOrigins);
  const rejectStatus = options.forbiddenStatus ?? 503;
  const rejectMsg = options.forbiddenMessage ?? "出站请求目标不在允许的 Origin 白名单内";
  const preferredFamilyByHost = new Map<string, 4 | 6>();
  const maxConnectCandidates = 4;
  const perCandidateConnectMs = Math.max(1000, options.connectTimeoutMs ?? 4000);
  const lastCandidateConnectMs = Math.max(perCandidateConnectMs, 6000);
  const maxConnectPhaseMs = Math.max(lastCandidateConnectMs, perCandidateConnectMs * 3);
  const responseBudgetMs = Math.max(1000, options.timeoutMs ?? 20000);
  const headersBudgetMs = options.headersTimeoutMs !== undefined ? Math.max(1000, options.headersTimeoutMs) : undefined;
  const bodyIdleBudgetMs = options.bodyIdleTimeoutMs !== undefined ? Math.max(1000, options.bodyIdleTimeoutMs) : undefined;

  function orderCandidates(hostKey: string, records: readonly { address: string; family: number }[]) {
    const v4: { address: string; family: 4 | 6 }[] = [];
    const v6: { address: string; family: 4 | 6 }[] = [];
    const seen = new Set<string>();
    for (const record of records) {
      const family: 4 | 6 = record.family === 6 ? 6 : 4;
      const key = `${family}:${record.address}`;
      if (seen.has(key)) continue;
      seen.add(key);
      if (family === 6) v6.push({ address: record.address, family: 6 });
      else v4.push({ address: record.address, family: 4 });
    }
    const preferV6 = preferredFamilyByHost.get(hostKey) === 6 || (!preferredFamilyByHost.has(hostKey) && records[0]?.family === 6);
    const first = preferV6 ? v6 : v4;
    const second = preferV6 ? v4 : v6;
    const ordered: { address: string; family: 4 | 6 }[] = [];
    const maxLen = Math.max(first.length, second.length);
    for (let i = 0; i < maxLen && ordered.length < maxConnectCandidates; i++) {
      if (first[i]) ordered.push(first[i]!);
      if (ordered.length < maxConnectCandidates && second[i]) ordered.push(second[i]!);
    }
    return ordered;
  }

  function connectVerifiedSocket({
    address,
    family,
    port,
    isHttps,
    unwrappedHost,
    signal,
    connectBudgetMs,
  }: {
    address: string;
    family: 4 | 6;
    port: number;
    isHttps: boolean;
    unwrappedHost: string;
    signal: AbortSignal;
    connectBudgetMs?: number;
  }): Promise<Socket> {
    return new Promise<Socket>((resolveSocket, rejectSocket) => {
      if (signal.aborted) {
        rejectSocket(markNotDispatched(new Error("出站请求已中止")));
        return;
      }
      let settled = false;
      let timer: ReturnType<typeof setTimeout> | undefined;
      const socket: Socket = isHttps
        ? connectTls({
            host: address,
            port,
            servername: isIP(unwrappedHost) ? undefined : unwrappedHost,
            rejectUnauthorized: true,
            checkServerIdentity: (_servername, cert) => checkServerIdentity(unwrappedHost, cert),
            ALPNProtocols: ["http/1.1"],
          })
        : connectTcp({ host: address, port, family });
      const readyEvent = isHttps ? "secureConnect" : "connect";
      const cleanup = () => {
        if (timer !== undefined) clearTimeout(timer);
        signal.removeEventListener("abort", onAbort);
        socket.removeListener(readyEvent, onReady);
        socket.removeListener("error", onError);
      };
      const failConnect = (err: Error) => {
        if (settled) return;
        settled = true;
        cleanup();
        socket.destroy();
        rejectSocket(markNotDispatched(err));
      };
      const onAbort = () => failConnect(new Error("出站请求超时或已中止"));
      const onError = (err: Error) => failConnect(err);
      const onReady = () => {
        if (settled) {
          socket.destroy();
          return;
        }
        settled = true;
        cleanup();
        resolveSocket(socket);
      };
      socket.once(readyEvent, onReady);
      socket.once("error", onError);
      signal.addEventListener("abort", onAbort, { once: true });
      if (connectBudgetMs !== undefined && connectBudgetMs > 0) {
        timer = setTimeout(() => failConnect(new Error("出站连接建立超时")), connectBudgetMs);
      }
    });
  }

  const wrapped = async (input: string | URL | Request, init?: RequestInit): Promise<Response> => {
    const rawUrl = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    const url = new URL(rawUrl);
    if (!allowed.has(url.origin) || url.username || url.password) {
      throw Object.assign(new Error(rejectMsg), { status: rejectStatus, upstreamNotAccepted: true });
    }
    if (url.protocol !== "https:" && url.protocol !== "http:") {
      throw Object.assign(new Error(rejectMsg), { status: rejectStatus, upstreamNotAccepted: true });
    }

    const callerSignal = init?.signal ?? (input instanceof Request ? input.signal : undefined);
    if (callerSignal?.aborted) {
      throw markNotDispatched(new Error("出站请求已中止"));
    }
    const connectPhaseStartedAt = Date.now();
    const connectPhaseTimeout = AbortSignal.timeout(maxConnectPhaseMs);
    const connectSignal = callerSignal ? AbortSignal.any([callerSignal, connectPhaseTimeout]) : connectPhaseTimeout;

    const unwrappedHost = url.hostname.startsWith("[") && url.hostname.endsWith("]") ? url.hostname.slice(1, -1) : url.hostname;
    const isDevLoopback = process.env.NODE_ENV !== "production" && ["localhost", "127.0.0.1", "::1"].includes(unwrappedHost);
    let candidates: { address: string; family: 4 | 6 }[] = [
      { address: unwrappedHost, family: isIP(unwrappedHost) === 6 ? 6 : 4 },
    ];
    if (isDevLoopback) {
      if (unwrappedHost === "localhost") {
        candidates = [{ address: "127.0.0.1", family: 4 }];
      }
    } else {
      if (url.protocol !== "https:") {
        throw Object.assign(new Error(rejectMsg), { status: rejectStatus, upstreamNotAccepted: true });
      }
      if (isIP(unwrappedHost)) {
        if (isPrivateOrReservedIp(unwrappedHost)) {
          throw Object.assign(new Error(rejectMsg), { status: rejectStatus, upstreamNotAccepted: true });
        }
      } else {
        let onLookupAbort = () => {};
        const records = await Promise.race([
          lookup(unwrappedHost, { all: true }),
          new Promise<never>((_, reject) => {
            onLookupAbort = () => reject(new Error("出站请求超时或已中止"));
            connectSignal.addEventListener("abort", onLookupAbort, { once: true });
            if (connectSignal.aborted) onLookupAbort();
          }),
        ]).finally(() => connectSignal.removeEventListener("abort", onLookupAbort)).catch((error: unknown) => {
          throw markNotDispatched(error instanceof Error ? error : new Error("出站请求 DNS 解析失败"));
        });
        if (!records.length || records.some(record => isPrivateOrReservedIp(record.address) && !(options.allowFakeIp && isFakeIpAddress(record.address)))) {
          throw Object.assign(new Error(rejectMsg), { status: rejectStatus, upstreamNotAccepted: true });
        }
        candidates = orderCandidates(unwrappedHost.toLowerCase(), records);
      }
    }

    const method = init?.method ?? (input instanceof Request ? input.method : "GET");
    const headers = new Headers(input instanceof Request ? input.headers : undefined);
    if (init?.headers) {
      const extra = new Headers(init.headers);
      extra.forEach((value, key) => headers.set(key, value));
    }
    headers.set("host", url.host);

    let bodyBuffer: Buffer | undefined;
    let bodyStream: ReadableStream<Uint8Array> | undefined;
    if (init?.body !== undefined && init?.body !== null) {
      if (typeof init.body === "string") bodyBuffer = Buffer.from(init.body, "utf8");
      else if (init.body instanceof URLSearchParams) bodyBuffer = Buffer.from(init.body.toString(), "utf8");
      else if (init.body instanceof Uint8Array) bodyBuffer = Buffer.from(init.body.buffer, init.body.byteOffset, init.body.byteLength);
      else if (init.body instanceof ArrayBuffer) bodyBuffer = Buffer.from(init.body);
      else if (init.body instanceof ReadableStream) bodyStream = init.body as ReadableStream<Uint8Array>;
      else throw new TypeError("不支持的出站请求体类型");
      if (bodyBuffer && !headers.has("content-length")) headers.set("content-length", String(bodyBuffer.byteLength));
    } else if (input instanceof Request && input.body !== null) {
      bodyStream = input.body;
    }

    const headerObj: Record<string, string> = {};
    headers.forEach((value, key) => { headerObj[key] = value; });
    const isHttps = url.protocol === "https:";
    const port = url.port ? Number(url.port) : isHttps ? 443 : 80;
    const reqFn = isHttps ? httpsRequest : httpRequest;

    // 先在零业务字节阶段建立受控连接，支持双栈/多 Anycast 候选回退且不消费 bodyStream；一旦握手成功即不再重放。
    let connectedSocket: Socket | undefined;
    let lastConnectError: unknown;
    for (let index = 0; index < candidates.length; index++) {
      if (connectSignal.aborted) {
        throw markNotDispatched(new Error("出站请求超时或已中止"));
      }
      const candidate = candidates[index]!;
      const hasMoreCandidates = index < candidates.length - 1;
      const remainingConnectMs = Math.max(500, maxConnectPhaseMs - (Date.now() - connectPhaseStartedAt));
      const connectBudgetMs = hasMoreCandidates
        ? Math.min(perCandidateConnectMs, remainingConnectMs)
        : Math.min(lastCandidateConnectMs, remainingConnectMs);
      try {
        connectedSocket = await connectVerifiedSocket({
          address: candidate.address,
          family: candidate.family,
          port,
          isHttps,
          unwrappedHost,
          signal: connectSignal,
          connectBudgetMs,
        });
        if (!isIP(unwrappedHost)) {
          preferredFamilyByHost.set(unwrappedHost.toLowerCase(), candidate.family);
        }
        break;
      } catch (connectErr) {
        lastConnectError = connectErr;
        if (!hasMoreCandidates || callerSignal?.aborted || connectSignal.aborted) {
          throw markNotDispatched(connectErr instanceof Error ? connectErr : new Error("出站连接建立失败"));
        }
      }
    }
    if (!connectedSocket) {
      throw markNotDispatched(lastConnectError instanceof Error ? lastConnectError : new Error("出站连接建立失败"));
    }

    // 连接握手完成后独立启动响应阶段预算，避免慢握手挤占发送与响应等待窗口。
    const responseTimeoutSignal = AbortSignal.timeout(responseBudgetMs);
    const signal = callerSignal ? AbortSignal.any([callerSignal, responseTimeoutSignal]) : responseTimeoutSignal;

    return new Promise<Response>((resolvePromise, rejectPromise) => {
      const activeSocket = connectedSocket!;
      let socketHandedOff = false;
      const swallowIdleSocketError = () => {};
      activeSocket.on("error", swallowIdleSocketError);
      if (signal.aborted) {
        activeSocket.destroy();
        rejectPromise(markNotDispatched(new Error("出站请求已中止")));
        return;
      }
      let settled = false;
      let responseRes: import("node:http").IncomingMessage | undefined;
      let req: import("node:http").ClientRequest | undefined;
      let headersTimer: ReturnType<typeof setTimeout> | undefined;
      let bodyIdleTimer: ReturnType<typeof setTimeout> | undefined;
      const clearHeadersTimer = () => {
        if (headersTimer !== undefined) {
          clearTimeout(headersTimer);
          headersTimer = undefined;
        }
      };
      const clearBodyIdleTimer = () => {
        if (bodyIdleTimer !== undefined) {
          clearTimeout(bodyIdleTimer);
          bodyIdleTimer = undefined;
        }
      };
      const singleUseAgent = isHttps
        ? new HttpsAgent({ keepAlive: false, maxSockets: 1 })
        : new HttpAgent({ keepAlive: false, maxSockets: 1 });
      singleUseAgent.createConnection = () => {
        socketHandedOff = true;
        activeSocket.removeListener("error", swallowIdleSocketError);
        return activeSocket;
      };
      const cleanupAbort = () => {
        clearHeadersTimer();
        clearBodyIdleTimer();
        signal.removeEventListener("abort", onAbort);
      };
      const abortWithError = (abortErr: Error) => {
        responseRes?.destroy(abortErr);
        req?.destroy(abortErr);
        if (!socketHandedOff && !activeSocket.destroyed) activeSocket.destroy();
        if (!settled) {
          settled = true;
          cleanupAbort();
          rejectPromise(socketHandedOff ? abortErr : markNotDispatched(abortErr));
        }
      };
      const onAbort = () => {
        abortWithError(new Error("出站请求超时或已中止"));
      };
      if (headersBudgetMs !== undefined && headersBudgetMs < responseBudgetMs) {
        headersTimer = setTimeout(() => {
          headersTimer = undefined;
          abortWithError(new Error("等待上游响应头超时"));
        }, headersBudgetMs);
      }
      try {
        req = reqFn(
        {
          host: unwrappedHost,
          port,
          method,
          path: `${url.pathname}${url.search}`,
          headers: headerObj,
          agent: singleUseAgent,
          ...(isHttps
            ? {
                servername: isIP(unwrappedHost) ? undefined : unwrappedHost,
                rejectUnauthorized: true,
                checkServerIdentity: (_servername, cert) => checkServerIdentity(unwrappedHost, cert),
              }
            : {}),
        },
        res => {
          clearHeadersTimer();
          responseRes = res;
          const status = res.statusCode ?? 502;
          if (status >= 300 && status < 400 && status !== 304) {
            const location = typeof res.headers.location === "string" ? res.headers.location : undefined;
            cleanupAbort();
            res.destroy();
            req?.destroy();
            settled = true;
            rejectPromise(Object.assign(new Error("禁止跟随上游重定向"), {
              status: 502,
              code: "upstream_redirect_rejected",
              ...(location ? { location } : {}),
            }));
            return;
          }
          const declared = Number(res.headers["content-length"]);
          if (Number.isFinite(declared) && declared > maxBytes) {
            cleanupAbort();
            res.destroy();
            req?.destroy();
            settled = true;
            rejectPromise(Object.assign(new Error("上游响应体超出大小上限"), { status: 502, code: "upstream_response_too_large" }));
            return;
          }
          const resHeaders = new Headers();
          for (const [k, v] of Object.entries(res.headers)) {
            if (Array.isArray(v)) {
              for (const item of v) resHeaders.append(k, item);
            } else if (typeof v === "string") {
              resHeaders.set(k, v);
            }
          }
          const nullBodyStatus = status === 204 || status === 205 || status === 304 || method.toUpperCase() === "HEAD";
          if (nullBodyStatus) {
            cleanupAbort();
            res.resume();
            settled = true;
            resolvePromise(new Response(null, { status, statusText: res.statusMessage ?? "", headers: resHeaders }));
            return;
          }

          const iterator = res[Symbol.asyncIterator]();
          let total = 0;
          const body = new ReadableStream<Uint8Array>(
            {
              async pull(controller) {
                try {
                  if (signal.aborted) {
                    throw new Error("出站请求超时或已中止");
                  }
                  if (bodyIdleBudgetMs !== undefined) {
                    clearBodyIdleTimer();
                    bodyIdleTimer = setTimeout(() => {
                      bodyIdleTimer = undefined;
                      const idleErr = new Error("上游流式响应空闲超时");
                      cleanupAbort();
                      res.destroy(idleErr);
                      req?.destroy(idleErr);
                    }, bodyIdleBudgetMs);
                  }
                  const { done, value } = await iterator.next();
                  clearBodyIdleTimer();
                  if (done) {
                    if (!res.complete) {
                      throw new Error("上游响应异常中断");
                    }
                    cleanupAbort();
                    controller.close();
                    return;
                  }
                  const chunk = value instanceof Uint8Array ? value : Buffer.from(value);
                  total += chunk.byteLength;
                  if (total > maxBytes) {
                    const limitErr = Object.assign(new Error("上游响应体超出大小上限"), { status: 502, code: "upstream_response_too_large" });
                    cleanupAbort();
                    res.destroy(limitErr);
                    req?.destroy(limitErr);
                    controller.error(limitErr);
                    return;
                  }
                  controller.enqueue(new Uint8Array(chunk.buffer, chunk.byteOffset, chunk.byteLength));
                } catch (err) {
                  cleanupAbort();
                  res.destroy();
                  req?.destroy();
                  controller.error(err);
                }
              },
              async cancel() {
                cleanupAbort();
                res.destroy();
                req?.destroy();
                await iterator.return?.().catch(() => {});
              },
            },
            new ByteLengthQueuingStrategy({ highWaterMark: 64 * 1024 }),
          );

          settled = true;
          resolvePromise(new Response(body, { status, statusText: res.statusMessage ?? "", headers: resHeaders }));
        },
      );
      } catch (syncErr) {
        cleanupAbort();
        if (!activeSocket.destroyed) activeSocket.destroy();
        rejectPromise(socketHandedOff ? syncErr : markNotDispatched(syncErr instanceof Error ? syncErr : new Error("创建出站请求失败")));
        return;
      }
      req.on("error", err => {
        if (!settled) {
          settled = true;
          cleanupAbort();
          if (!socketHandedOff && !activeSocket.destroyed) activeSocket.destroy();
          const notDispatched = !socketHandedOff && (
            notDispatchedErrorCodes.has(String((err as { code?: unknown }).code)) ||
            (err as { upstreamNotAccepted?: boolean }).upstreamNotAccepted === true
          );
          rejectPromise(notDispatched ? markNotDispatched(err) : err);
        } else {
          responseRes?.destroy(err);
        }
      });
      signal.addEventListener("abort", onAbort, { once: true });
      if (signal.aborted) {
        onAbort();
        return;
      }
      if (bodyStream) {
        const nodeReadable = Readable.fromWeb(bodyStream as unknown as import("node:stream/web").ReadableStream);
        void pipeline(nodeReadable, req, { signal }).catch(err => {
          nodeReadable.destroy();
          req.destroy(err instanceof Error ? err : new Error("出站请求体传输失败"));
        });
        return;
      }
      if (bodyBuffer) req.write(bodyBuffer);
      req.end();
    });
  };
  return Object.assign(wrapped, fetch);
}

export async function readResponseTextLimited(response: Response, maxBytes = maxControlPlaneBytes): Promise<string> {
  const declared = Number(response.headers.get("content-length"));
  if (Number.isFinite(declared) && declared > maxBytes) {
    await response.body?.cancel().catch(() => {});
    throw Object.assign(new Error("上游响应体超出大小上限"), { status: 502, code: "upstream_response_too_large" });
  }
  if (!response.body) return "";
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (value) {
        total += value.byteLength;
        if (total > maxBytes) {
          await reader.cancel().catch(() => {});
          throw Object.assign(new Error("上游响应体超出大小上限"), { status: 502, code: "upstream_response_too_large" });
        }
        chunks.push(value);
      }
    }
  } finally {
    reader.releaseLock();
  }
  return Buffer.concat(chunks, total).toString("utf8");
}

export function createOidcClient({
  issuer,
  clientId,
  clientSecret,
  redirectUri,
  fetchRequest = fetch,
}: {
  issuer: string;
  clientId: string;
  clientSecret?: string;
  redirectUri?: string;
  fetchRequest?: typeof fetch;
}) {
  const issuerUrl = new URL(issuer);
  const isLoopback = ["localhost", "127.0.0.1", "[::1]"].includes(issuerUrl.hostname);
  if (
    issuerUrl.username ||
    issuerUrl.password ||
    (isLoopback
      ? process.env.NODE_ENV === "production" || (issuerUrl.protocol !== "https:" && issuerUrl.protocol !== "http:")
      : issuerUrl.protocol !== "https:")
  ) {
    throw new Error("OIDC issuer 必须为 HTTPS 地址；仅非生产本机调试允许 loopback HTTP");
  }
  const base = issuer.replace(/\/$/, "");

  function authHeader(): Record<string, string> {
    if (!clientSecret) return {};
    const encoded = Buffer.from(`${encodeURIComponent(clientId)}:${encodeURIComponent(clientSecret)}`, "utf8").toString("base64");
    return { Authorization: `Basic ${encoded}` };
  }

  async function postForm<T>(path: string, params: Record<string, string | undefined>, schema: z.ZodType<T>, useBasicAuth = true): Promise<T> {
    const body = new URLSearchParams();
    for (const [key, value] of Object.entries(params)) {
      if (value !== undefined) body.set(key, value);
    }
    body.set("client_id", clientId);
    let response: Response | undefined;
    let text: string;
    try {
      response = await fetchRequest(`${base}${path}`, {
        method: "POST",
        headers: {
          "Content-Type": "application/x-www-form-urlencoded",
          Accept: "application/json",
          ...(useBasicAuth ? authHeader() : {}),
        },
        body: body.toString(),
        redirect: "error",
        signal: AbortSignal.timeout(45000),
      });
      text = await readResponseTextLimited(response);
    } catch (error) {
      const headerUnconsumed = Boolean(response && !response.ok && response.headers.get("x-coda-refresh-unconsumed") === "1");
      if ((error as { status?: number })?.status === 502) {
        if (headerUnconsumed && error && typeof error === "object") {
          Object.assign(error, { refreshUnconsumed: true as const });
        }
        throw error;
      }
      const notAccepted = (error as { upstreamNotAccepted?: boolean })?.upstreamNotAccepted === true;
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), {
        status: 503,
        ...(notAccepted ? { upstreamNotAccepted: true as const } : {}),
        ...(headerUnconsumed ? { refreshUnconsumed: true as const } : {}),
      });
    }
    const refreshUnconsumed = !response.ok && response.headers.get("x-coda-refresh-unconsumed") === "1";
    let json: unknown;
    try { json = text ? JSON.parse(text) : {}; }
    catch {
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), {
        status: 502,
        ...(refreshUnconsumed ? { refreshUnconsumed: true as const } : {}),
      });
    }
    if (!response.ok) {
      if (response.status >= 500) {
        throw Object.assign(new Error("服务暂时不可用，请稍后再试"), {
          status: 503,
          ...(refreshUnconsumed ? { refreshUnconsumed: true as const } : {}),
        });
      }
      if (response.status === 429) {
        const rawRetryAfter = response.headers.get("retry-after")?.trim();
        const parsedRetryAfter = rawRetryAfter && /^\d{1,10}$/.test(rawRetryAfter) ? Number(rawRetryAfter) : undefined;
        const retryAfterSeconds = parsedRetryAfter !== undefined && Number.isSafeInteger(parsedRetryAfter) && parsedRetryAfter > 0
          ? parsedRetryAfter
          : undefined;
        throw Object.assign(new Error("请求过于频繁，请稍后再试"), {
          status: 429,
          ...(retryAfterSeconds ? { retryAfterSeconds } : {}),
          ...(refreshUnconsumed ? { refreshUnconsumed: true as const } : {}),
        });
      }
      const rawOauthError = json && typeof json === "object" && typeof (json as { error?: unknown }).error === "string"
        ? (json as { error: string }).error
        : undefined;
      throw Object.assign(new Error("登录凭证校验失败"), {
        status: response.status === 400 || response.status === 401 ? 401 : response.status,
        httpStatus: response.status,
        ...(rawOauthError ? { oauthError: rawOauthError } : {}),
        ...(refreshUnconsumed && rawOauthError !== "invalid_grant" && response.status !== 401 ? { refreshUnconsumed: true as const } : {}),
      });
    }
    const parsed = schema.safeParse(json);
    if (!parsed.success) {
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502 });
    }
    return parsed.data;
  }

  function buildAuthorizeUrl({
    state,
    nonce,
    codeChallenge,
    scope = "openid profile email offline_access",
    tenantHint,
    audience,
    prompt,
    overrideRedirectUri,
  }: {
    state: string;
    nonce?: string;
    codeChallenge: string;
    scope?: string;
    tenantHint?: TenantId;
    audience?: OidcTokenAudience;
    prompt?: "login" | "consent" | "select_account";
    overrideRedirectUri?: string;
  }): string {
    const targetRedirect = overrideRedirectUri ?? redirectUri;
    if (!targetRedirect) throw new Error("缺少 OIDC redirect_uri");
    const url = new URL(`${base}/authorize`);
    url.searchParams.set("response_type", "code");
    url.searchParams.set("client_id", clientId);
    url.searchParams.set("redirect_uri", targetRedirect);
    url.searchParams.set("scope", scope);
    url.searchParams.set("state", state);
    url.searchParams.set("code_challenge", codeChallenge);
    url.searchParams.set("code_challenge_method", "S256");
    if (nonce) url.searchParams.set("nonce", nonce);
    if (tenantHint) url.searchParams.set("tenant_hint", tenantHint);
    if (audience) url.searchParams.set("audience", audience);
    if (prompt) url.searchParams.set("prompt", prompt);
    return url.toString();
  }

  function exchangeCode({
    code,
    codeVerifier,
    overrideRedirectUri,
    audience,
  }: {
    code: string;
    codeVerifier: string;
    overrideRedirectUri?: string;
    audience?: OidcTokenAudience;
  }): Promise<OidcTokenResponse> {
    const targetRedirect = overrideRedirectUri ?? redirectUri;
    if (!targetRedirect) throw new Error("缺少 OIDC redirect_uri");
    return postForm("/token", {
      grant_type: "authorization_code",
      code,
      redirect_uri: targetRedirect,
      code_verifier: codeVerifier,
      audience,
    }, oidcTokenResponseSchema);
  }

  function refreshToken({
    refreshToken: token,
    scope,
    audience,
  }: {
    refreshToken: string;
    scope?: string;
    audience?: OidcTokenAudience;
  }): Promise<OidcTokenResponse> {
    return postForm("/token", {
      grant_type: "refresh_token",
      refresh_token: token,
      scope,
      audience,
    }, oidcTokenResponseSchema);
  }

  async function userInfo(accessToken: string): Promise<OidcUserInfo> {
    let response: Response;
    let text: string;
    try {
      response = await fetchRequest(`${base}/userinfo`, {
        method: "GET",
        headers: { Authorization: `Bearer ${accessToken}`, Accept: "application/json" },
        redirect: "error",
        signal: AbortSignal.timeout(45000),
      });
      text = await readResponseTextLimited(response);
    } catch (error) {
      if ((error as { status?: number })?.status === 502) throw error;
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
    }
    if (!response.ok) {
      if (response.status >= 500) throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
      throw unauthorized("获取用户信息失败");
    }
    let json: unknown;
    try { json = JSON.parse(text); }
    catch { throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502 }); }
    const parsed = oidcUserInfoSchema.safeParse(json);
    if (!parsed.success) throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502 });
    return parsed.data;
  }

  function introspect(token: string): Promise<OidcIntrospectionResult> {
    if (!clientSecret) throw new Error("introspect 仅机密客户端可用");
    return postForm("/introspect", { token }, oidcIntrospectionSchema, true);
  }

  async function revoke(token: string): Promise<void> {
    await postForm("/revoke", { token }, z.record(z.string(), z.unknown()).or(z.object({})), Boolean(clientSecret));
  }

  async function jwks(): Promise<{ keys: OidcPublicJwk[] }> {
    let response: Response;
    let text: string;
    try {
      response = await fetchRequest(`${base}/jwks`, {
        method: "GET",
        headers: { Accept: "application/json" },
        redirect: "error",
        signal: AbortSignal.timeout(45000),
      });
      text = await readResponseTextLimited(response);
    } catch (error) {
      if ((error as { status?: number })?.status === 502) throw error;
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
    }
    if (!response.ok) throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
    let data: { keys?: OidcPublicJwk[] };
    try { data = JSON.parse(text) as { keys?: OidcPublicJwk[] }; }
    catch { throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502 }); }
    if (!Array.isArray(data?.keys)) throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502 });
    return { keys: data.keys };
  }

  return { issuer: base, buildAuthorizeUrl, exchangeCode, refreshToken, userInfo, introspect, revoke, jwks };
}
