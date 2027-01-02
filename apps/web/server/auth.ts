import type { Request, Response, RequestHandler } from "express";
import { createIdentityHttp } from "@coda/identity/express";
import { identityTokenHash } from "@coda/identity/service";
import {
  createOidcClient, createOidcRandom, createPkcePair, createSafeOutboundFetch, verifyEs256Jwt,
  type OidcTokenResponse, type TenantId,
} from "@coda/identity/oidc";
import { z } from "zod";
import type { Account } from "../src/types";

export function reject(status: number, message: string): never {
  throw Object.assign(new Error(message), { status });
}

function root(name: string) {
  const value = process.env[name]?.trim();
  if (!value) throw new Error(`请配置 ${name}`);
  const url = new URL(value);
  const local = process.env.NODE_ENV === "development" && ["127.0.0.1", "localhost"].includes(url.hostname);
  if (url.origin !== value || !(url.protocol === "https:" || (local && url.protocol === "http:"))) {
    throw new Error(`${name} 必须为 HTTPS 根地址`);
  }
  return url.origin;
}

export const origin = root("CODA_CLOUD_ORIGIN");
export const gateway = root("CODA_GATEWAY_ORIGIN");
const sso = root("CODA_SSO_ORIGIN");
const issuer = sso + "/oidc";
const clientId = "codaWorkbench";
const clientSecret = process.env.CODA_WORKBENCH_CLIENT_SECRET;
if (!clientSecret || clientSecret.length < 16 || clientSecret !== clientSecret.trim()) {
  throw new Error("请配置工作台机密客户端凭据");
}
const fetchSso = createSafeOutboundFetch([sso], 512 * 1024, { timeoutMs: 15000 });
const oidc = createOidcClient({
  issuer, clientId, clientSecret, redirectUri: origin + "/api/cloud/auth/callback", fetchRequest: fetchSso,
});

const meta = z.object({
  issuer: z.literal(issuer),
  gatewayOrigin: z.literal(gateway),
  modelSources: z.boolean().default(false),
});
let metaCache: { until: number; value: Promise<z.infer<typeof meta>> } | undefined;
async function loadMeta() {
  const response = await fetchSso(sso + "/api/meta");
  if (!response.ok) reject(503, "账号服务暂时不可用");
  const result = meta.safeParse(await response.json());
  if (!result.success) reject(503, "账号服务与网关配置不一致");
  return result.data;
}

function readMeta() {
  if (!metaCache || Date.now() >= metaCache.until) {
    const value = loadMeta().catch(cause => {
      if (metaCache?.value === value) metaCache = undefined;
      throw cause;
    });
    metaCache = { until: Date.now() + 60000, value };
  }
  return metaCache.value;
}

type Flow = {
  state: string;
  nonce: string;
  verifier: string;
  expiresAt: number;
};
// 关联的站点账号，由它自己的额度付费。`key` 是模型编号的前缀，重新关联后会变。`media` 表示现在能用来生成。
export type Source = { key: string; id: string; version: number; tenant: TenantId; label: string; account: string; media: boolean };
export const unavailableSource = "关联账号已解除或暂不可用，请核对后重试";
// 一张只留在服务端的令牌，以及它的持有者。
export type Grant = { token: string; expiresAt: number; userId: string; tenant: TenantId; sid: string };
export type Session = {
  account: Account;
  sid: string;
  expiresAt: number;
  refreshToken: string;
  // 登录时是否取得了管理关联来源的权限。
  linked: boolean;
  grants: Map<string, { ready?: Grant; pending?: Promise<Grant> }>;
  rotating: Promise<unknown>;
  lifetime: AbortController;
};
const flows = new Map<string, Flow>();
const sessions = new Map<string, Session>();

function lookup(token: string) {
  const session = sessions.get(identityTokenHash(token));
  if (!session || session.expiresAt <= Date.now() || session.lifetime.signal.aborted) reject(401, "请重新登录");
  return session;
}

export const http = createIdentityHttp({ authenticate: async token => lookup(token) }, origin);

function endSession(key: string, session: Session) {
  sessions.delete(key);
  session.lifetime.abort();
  return session.rotating.then(() => oidc.revoke(session.refreshToken));
}

setInterval(() => {
  const now = Date.now();
  for (const [key, flow] of flows) if (flow.expiresAt <= now) flows.delete(key);
  for (const [key, session] of sessions) {
    if (session.expiresAt <= now || session.lifetime.signal.aborted) {
      void endSession(key, session).catch(() => console.warn("过期会话撤销失败"));
    }
  }
}, 60000).unref();

export async function begin(res: Response) {
  const { modelSources } = await readMeta();
  if (flows.size >= 4096) reject(429, "请稍后再登录");
  const { verifier, challenge } = createPkcePair();
  const token = createOidcRandom();
  const state = createOidcRandom();
  const nonce = createOidcRandom();
  const expiresAt = Date.now() + 600000;
  flows.set(identityTokenHash(token), { state, nonce, verifier, expiresAt });
  http.replyLogin(res, { kind: "challenge", token, expiresAt });
  // 身份服务没有开放关联账号时，带上来源权限会被拒绝登录。
  const scope = "openid profile email offline_access coda.workbench coda.gateway" + (modelSources ? " coda.sources" : "");
  return oidc.buildAuthorizeUrl({
    state, nonce, codeChallenge: challenge, scope, audience: clientId, prompt: "login",
  });
}

const audienceScopes = { codaWorkbench: "coda.workbench", codaGateway: "coda.gateway", codaSources: "coda.sources" } as const;

function verifyAccess(tokens: OidcTokenResponse, keys: Awaited<ReturnType<typeof oidc.jwks>>["keys"],
  audience: keyof typeof audienceScopes, account: Account, sid: string): Grant {
  const claims = verifyEs256Jwt({ token: tokens.access_token, keys, issuer, audience, expectedTyp: "at+jwt" });
  if (claims.azp !== clientId || claims.tenant !== account.tenant || claims.sub !== account.id ||
      claims.sid !== sid || !claims.scope.split(" ").includes(audienceScopes[audience])) reject(401, "登录身份校验失败");
  return { token: tokens.access_token, expiresAt: claims.exp * 1000, userId: claims.sub, tenant: claims.tenant, sid };
}

export async function callback(req: Request, res: Response) {
  const key = identityTokenHash(http.readToken(req, true));
  const flow = flows.get(key);
  if (!flow || flow.expiresAt <= Date.now() || req.query.state !== flow.state || req.query.iss !== issuer) {
    reject(401, "登录请求已失效");
  }
  flows.delete(key);
  const code = z.string().min(1).max(2048).parse(req.query.code);
  if (req.query.error || sessions.size >= 10000) reject(403, "无法完成登录");
  const [tokens, { keys }] = await Promise.all([
    oidc.exchangeCode({ code, codeVerifier: flow.verifier, audience: clientId }), oidc.jwks(),
  ]);
  if (!tokens.id_token || !tokens.refresh_token) reject(401, "授权不完整");
  const id = verifyEs256Jwt({
    token: tokens.id_token, keys, issuer, audience: clientId, expectedTyp: "JWT", expectedNonce: flow.nonce,
  });
  if (id.azp !== clientId || id.tenant !== "coda" || !z.uuid().safeParse(id.sub).success) {
    reject(401, "请使用 Coda 账号登录");
  }
  const account = { id: id.sub, issuer, tenant: id.tenant, name: id.name || id.preferred_username || id.email || "Coda" };
  verifyAccess(tokens, keys, clientId, account, id.sid);
  let previous: string | undefined;
  try { previous = http.readToken(req); } catch { /* 初次登录没有会话。 */ }
  if (previous) {
    const oldKey = identityTokenHash(previous);
    const old = sessions.get(oldKey);
    if (old) await endSession(oldKey, old).catch(() => console.warn("旧会话撤销失败"));
  }
  const token = createOidcRandom();
  const expiresAt = Date.now() + 7 * 86400000;
  sessions.set(identityTokenHash(token), {
    account, sid: id.sid, refreshToken: tokens.refresh_token, expiresAt,
    linked: tokens.scope.split(" ").includes("coda.sources"),
    grants: new Map(), rotating: Promise.resolve(), lifetime: new AbortController(),
  });
  http.replyLogin(res, { kind: "authenticated", token, expiresAt });
}

async function rotate(session: Session, audience: "codaGateway" | "codaSources") {
  session.lifetime.signal.throwIfAborted();
  const { keys } = await oidc.jwks();
  session.lifetime.signal.throwIfAborted();
  try {
    const tokens = await oidc.refreshToken({ refreshToken: session.refreshToken, audience }).catch(cause => {
      const { oauthError } = cause as { oauthError?: string };
      if (audience === "codaGateway" || oauthError === "invalid_grant") throw cause;
      // 换不到来源权限不影响登录。刷新令牌要是已经用掉，下次换主令牌时会要求重新登录。
      throw Object.assign(new Error(unavailableSource), { status: oauthError ? 403 : 503, refreshUnconsumed: true });
    });
    if (!tokens.refresh_token) reject(401, "需要重新登录");
    session.refreshToken = tokens.refresh_token;
    const grant = verifyAccess(tokens, keys, audience, session.account, session.sid);
    session.lifetime.signal.throwIfAborted();
    return grant;
  } catch (cause) {
    const failure = cause as { refreshUnconsumed?: boolean; oauthError?: string };
    if (failure.oauthError !== "invalid_target" && failure.refreshUnconsumed) throw cause;
    session.lifetime.abort();
    reject(401, "授权已失效，请重新登录");
  }
}

// 令牌在到期前一分钟换新，同一张同时只换一次。
async function grantOf(session: Session, key: string, load: () => Promise<Grant>) {
  if (session.expiresAt <= Date.now() || session.lifetime.signal.aborted) reject(401, "请重新登录");
  const slot = session.grants.get(key) ?? {};
  session.grants.set(key, slot);
  if (slot.ready && slot.ready.expiresAt > Date.now() + 60000) return slot.ready;
  slot.pending ??= load().then(grant => slot.ready = grant).finally(() => { slot.pending = undefined; });
  return slot.pending;
}

export function access(session: Session, audience: "codaGateway" | "codaSources" = "codaGateway") {
  return grantOf(session, audience, () => {
    // 刷新令牌每次都会换新，两种用途排队使用。
    const turn = session.rotating.then(() => rotate(session, audience));
    session.rotating = turn.catch(() => {});
    return turn;
  });
}

export function forget(session: Session, key: string, token: string) {
  const slot = session.grants.get(key);
  if (slot?.ready?.token === token) slot.ready = undefined;
}

// 用管理令牌向身份服务读取关联来源。失败时页面不能当作已退出登录，所以不转达 401。
export async function askSources(session: Session, path = "", body?: unknown): Promise<unknown> {
  const { token } = await access(session, "codaSources");
  const response = await fetchSso(sso + "/api/modelSources" + path, {
    method: body === undefined ? "GET" : "POST",
    headers: { Authorization: `Bearer ${token}`, ...(body === undefined ? {} : { "Content-Type": "application/json" }) },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: session.lifetime.signal,
  });
  if (response.ok) return response.json();
  await response.body?.cancel();
  if (response.status === 401) forget(session, "codaSources", token);
  if (response.status === 429) reject(429, "请求过于频繁，请稍后再试");
  reject(response.status >= 500 ? 503 : 403, unavailableSource);
}

// 某条关联的执行令牌，由站点账号持有，只在签发它的登录会话里使用。
export function sourceAccess(session: Session, { key, id, version, tenant }: Source) {
  return grantOf(session, key, async () => {
    const reply = await askSources(session, `/${id}/token`, { version });
    const { keys } = await oidc.jwks();
    try {
      const { accessToken: token } = z.object({ accessToken: z.string() }).parse(reply);
      const claims = verifyEs256Jwt({ token, keys, issuer, audience: "codaGateway", expectedTyp: "coda-source+jwt" });
      if (claims.azp !== clientId || claims.actorId !== session.account.id || claims.tenant !== tenant ||
          claims.linkId !== id || claims.linkVersion !== version) throw new Error(unavailableSource);
      return { token, expiresAt: claims.exp * 1000, userId: claims.sub, tenant, sid: claims.sid };
    } catch { reject(502, unavailableSource); }
  });
}

export async function current(req: Request) {
  let session: Session;
  try { session = lookup(http.readToken(req)); } catch { return null; }
  const grant = await access(session).catch(cause => {
    if (session.lifetime.signal.aborted) return null;
    throw cause;
  });
  if (!grant) return null;
  const info = await oidc.introspect(grant.token);
  if (!info.active || info.sub !== session.account.id || info.tenant !== session.account.tenant ||
      info.sid !== session.sid || info.aud !== "codaGateway" || info.client_id !== clientId) {
    session.lifetime.abort();
    return null;
  }
  return session.account;
}

export const requireAccount: RequestHandler = (req, res, next) => {
  const session = lookup(http.readToken(req));
  if (req.get("x-coda-tenant") !== session.account.tenant || req.get("x-coda-user") !== session.account.id) {
    res.set("x-coda-identity", "mismatch");
    reject(409, "账号已切换，请重新载入画布");
  }
  res.locals.session = session;
  next();
};

export async function logout(req: Request, res: Response) {
  const session: Session = res.locals.session;
  http.clearSession(res);
  await endSession(identityTokenHash(http.readToken(req)), session);
}
