import { decoder, encoder, fromBase64Url, RelayError, unavailableMessage, uuidPattern, type Env, type Identity, type Tenant } from "./shared";

// 直接向 SSO 核验工作台访问令牌：本地按 SSO 公钥验 ES256（锁定算法、已知 kid 与各项声明），需要时再调 SSO 实时核验会话与账号状态。
// 出站只访问配置的 SSO HTTPS 根地址，不跟随重定向。

type PublicJwk = JsonWebKey & { kid?: unknown; alg?: unknown; use?: unknown };
type KeySet = { origin: string; fetchedAt: number; keys: Map<string, Promise<CryptoKey>> };

const audience = "codaWorkbench";
const scope = "coda.workbench";
const tenants = new Set<Tenant>(["coda", "siteA", "siteB"]);
const jwksTtlMs = 10 * 60_000;
// 遇到未知 kid 时最多每 30 秒重取一次公钥；SSO 暂时不可达时沿用不超过 1 小时的旧公钥。
const jwksRefreshMs = 30_000;
const jwksStaleMs = 60 * 60_000;
const clockToleranceSeconds = 30;
const invalidToken = "登录凭据无效或已过期，请重新登录";

let keySet: KeySet | undefined;
let loading: Promise<KeySet> | undefined;

function ssoOrigin(env: Env) {
  if (!/^https:\/\/[a-z0-9.-]+(?::\d{1,5})?$/i.test(env.SSO_ORIGIN ?? "")) throw new RelayError(503, unavailableMessage);
  return env.SSO_ORIGIN;
}

async function ssoFetch(env: Env, path: string, init: RequestInit = {}) {
  try {
    return await fetch(`${ssoOrigin(env)}${path}`, { ...init, redirect: "manual", signal: AbortSignal.timeout(10_000) });
  } catch {
    throw new RelayError(503, unavailableMessage);
  }
}

async function fetchKeys(env: Env): Promise<KeySet> {
  const origin = ssoOrigin(env);
  const response = await ssoFetch(env, "/oidc/jwks", { headers: { accept: "application/json" } });
  const body = response.ok ? await response.json().catch(() => null) as { keys?: unknown } | null : null;
  if (!body || !Array.isArray(body.keys)) throw new RelayError(503, unavailableMessage);
  const keys = new Map<string, Promise<CryptoKey>>();
  for (const raw of body.keys.slice(0, 16) as PublicJwk[]) {
    if (typeof raw?.kid !== "string" || raw.kty !== "EC" || raw.crv !== "P-256" || raw.alg !== "ES256" || typeof raw.x !== "string" || typeof raw.y !== "string") continue;
    keys.set(raw.kid, crypto.subtle.importKey("jwk", { kty: "EC", crv: "P-256", x: raw.x, y: raw.y }, { name: "ECDSA", namedCurve: "P-256" }, false, ["verify"]));
  }
  return { origin, fetchedAt: Date.now(), keys };
}

async function loadKeys(env: Env, force: boolean) {
  const now = Date.now();
  const cached = keySet?.origin === env.SSO_ORIGIN ? keySet : undefined;
  if (cached && now - cached.fetchedAt < (force ? jwksRefreshMs : jwksTtlMs)) return cached.keys;
  loading ??= fetchKeys(env).finally(() => { loading = undefined; });
  try {
    keySet = await loading;
    return keySet.keys;
  } catch (error) {
    if (cached && now - cached.fetchedAt < jwksStaleMs) return cached.keys;
    throw error;
  }
}

async function keyFor(env: Env, kid: string) {
  let keys = await loadKeys(env, false);
  if (!keys.has(kid)) keys = await loadKeys(env, true);
  const key = keys.get(kid);
  if (!key) throw new RelayError(401, invalidToken);
  return key;
}

function decodeJson(part: string): Record<string, unknown> | null {
  try {
    const value = JSON.parse(decoder.decode(fromBase64Url(part))) as unknown;
    return value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : null;
  } catch { return null; }
}

// 只接受 SSO 签发给 allowedClients 的工作台访问令牌（aud=codaWorkbench、typ=at+jwt、scope 含 coda.workbench）。
export async function verifyToken(env: Env, token: string, allowedClients: readonly string[]): Promise<Identity> {
  if (token.length > 16384 || !/^[\w-]+\.[\w-]+\.[\w-]+$/.test(token)) throw new RelayError(401, invalidToken);
  const [headerPart, payloadPart, signaturePart] = token.split(".") as [string, string, string];
  const header = decodeJson(headerPart);
  const claims = decodeJson(payloadPart);
  if (!header || !claims || header.alg !== "ES256" || header.typ !== "at+jwt" || typeof header.kid !== "string") throw new RelayError(401, invalidToken);
  let signature: Uint8Array;
  try { signature = fromBase64Url(signaturePart); } catch { throw new RelayError(401, invalidToken); }
  if (signature.byteLength !== 64) throw new RelayError(401, invalidToken);
  const key = await keyFor(env, header.kid);
  const verified = await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, await key, signature, encoder.encode(`${headerPart}.${payloadPart}`));
  if (!verified) throw new RelayError(401, invalidToken);
  const now = Math.floor(Date.now() / 1000);
  const { iss, aud, scope: grantedScope, sub, tenant, sid, azp, exp, iat, nbf } = claims;
  if (
    iss !== `${ssoOrigin(env)}/oidc`
    || aud !== audience
    || typeof grantedScope !== "string" || !grantedScope.split(" ").includes(scope)
    || typeof sub !== "string" || !uuidPattern.test(sub)
    || typeof tenant !== "string" || !tenants.has(tenant as Tenant)
    || typeof sid !== "string" || !sid || sid.length > 256
    || typeof azp !== "string"
    || typeof exp !== "number" || exp <= now
    || typeof iat !== "number" || iat > now + clockToleranceSeconds
    || typeof nbf !== "number" || nbf > now + clockToleranceSeconds
  ) {
    throw new RelayError(401, invalidToken);
  }
  if (!allowedClients.includes(azp)) throw new RelayError(403, "客户端权限无效");
  return { sub: sub.toLowerCase(), tenant: tenant as Tenant, sid, azp, exp: exp * 1000 };
}

// 实时核验：由 SSO 检查会话、用户与客户端状态，并确认令牌仍属于同一账号。
export async function liveCheck(env: Env, token: string, identity: Identity) {
  const response = await ssoFetch(env, "/api/sso/auth/me", { headers: { authorization: `Bearer ${token}`, accept: "application/json" } });
  if (response.status === 401) throw new RelayError(401, "登录已失效，请重新登录");
  if (response.status === 403) throw new RelayError(403, "账号权限无效，请重新登录");
  if (!response.ok) throw new RelayError(503, unavailableMessage);
  const body = await response.json().catch(() => null) as { code?: unknown; data?: { id?: unknown; tenant?: unknown } } | null;
  if (body?.code !== 200 || typeof body.data?.id !== "string") throw new RelayError(503, unavailableMessage);
  if (body.data.id.toLowerCase() !== identity.sub || body.data.tenant !== identity.tenant) throw new RelayError(403, "登录账号已变化，请重新登录");
}

export function bearerToken(request: Request) {
  const header = request.headers.get("authorization") ?? "";
  return header.length <= 16400 ? /^Bearer ([\w.~-]{16,16384})$/.exec(header)?.[1] : undefined;
}

export async function authenticate(env: Env, request: Request, allowedClients: readonly string[], live: boolean) {
  const token = bearerToken(request);
  if (!token) throw new RelayError(401, "缺少登录凭据");
  const identity = await verifyToken(env, token, allowedClients);
  if (live) await liveCheck(env, token, identity);
  return { token, identity };
}
