import { createHash, timingSafeEqual } from "node:crypto";
import { z } from "zod";
import {
  createOidcClient,
  createOidcRandom,
  createPkcePair,
  createSafeOutboundFetch,
  readJwtKid,
  verifyEs256Jwt,
} from "@coda/identity/oidc";
import type { OidcPublicJwk, TenantId } from "@coda/identity/oidc";
import { identityTokenHash } from "@coda/identity/service";
import type { IdentitySession, IdentityStore } from "@coda/identity/types";

const uuidRegex = /^[0-9a-f]{8}-[0-9a-f]{4}-[1-8][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i;
const nonceFormatRegex = /^[A-Za-z0-9_-]{43}$/;
const tenantSchema = z.enum(["coda", "siteA", "siteB"]);
const maxSsoResponseBytes = 2 * 1024 * 1024;

export type CallbackErrorCode = "invalid_callback" | "expired" | "access_denied" | "upstream_error";

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function sameString(left: string, right: string): boolean {
  const a = Buffer.from(left, "utf8");
  const b = Buffer.from(right, "utf8");
  return a.length === b.length && a.length > 0 && timingSafeEqual(a, b);
}

function callbackFailure(reasonCode: CallbackErrorCode, status = 401): Error & { status: number; reasonCode: CallbackErrorCode } {
  return Object.assign(new Error(reasonCode), { status, reasonCode });
}

function readRootOrigin(value: string, name: string): string {
  if (!value) throw new Error(`${name} 必须配置`);
  let url: URL;
  try { url = new URL(value); }
  catch { throw new Error(`${name} 必须是合法的 URL`); }
  const isLoopback = ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
  if (
    url.origin !== value ||
    url.username ||
    url.password ||
    url.search ||
    url.hash ||
    url.pathname !== "/" ||
    (isLoopback
      ? process.env.NODE_ENV === "production" || (url.protocol !== "https:" && url.protocol !== "http:")
      : url.protocol !== "https:")
  ) {
    throw new Error(`${name} 必须是 HTTPS 根地址；仅非生产本机调试允许 loopback HTTP`);
  }
  return value;
}

export function createRelayIdentity(store: IdentityStore, origin: string) {
  const cloudOrigin = readRootOrigin(origin, "CODA_CLOUD_ORIGIN");
  const ssoOrigin = readRootOrigin(process.env.CODA_SSO_ORIGIN?.trim() ?? "", "CODA_SSO_ORIGIN");
  const clientSecret = process.env.CODA_WORKBENCH_CLIENT_SECRET ?? "";
  if (clientSecret.length < 16 || clientSecret !== clientSecret.trim()) {
    throw new Error("工作台必须配置长度至少 16 位且无首尾空白的 CODA_WORKBENCH_CLIENT_SECRET");
  }

  const fetchRequest = createSafeOutboundFetch([ssoOrigin], maxSsoResponseBytes, { timeoutMs: 15000 });
  const oidcIssuer = `${ssoOrigin}/oidc`;
  const redirectUri = `${cloudOrigin}/api/cloud/auth/callback`;
  const oidcClient = createOidcClient({
    issuer: oidcIssuer,
    clientId: "codaWorkbench",
    clientSecret,
    redirectUri,
    fetchRequest,
  });

  let cachedJwks: { keys: OidcPublicJwk[]; expiresAt: number } | undefined;
  let pendingJwks: Promise<OidcPublicJwk[]> | undefined;
  const checks = new Map<string, Promise<IdentitySession>>();
  const flowLocks = new Set<string>();

  async function loadJwks(force = false): Promise<OidcPublicJwk[]> {
    if (!force && cachedJwks && cachedJwks.expiresAt > Date.now()) return cachedJwks.keys;
    if (pendingJwks) return pendingJwks;
    const fetching = oidcClient.jwks().then(res => {
      cachedJwks = { keys: res.keys, expiresAt: Date.now() + 60000 };
      return res.keys;
    }).finally(() => {
      if (pendingJwks === fetching) pendingJwks = undefined;
    });
    pendingJwks = fetching;
    return fetching;
  }

  const jwksForcedRefreshCooldownMs = 30_000;
  let lastForcedJwksAt = 0;

  // 只有令牌 kid 不在缓存中、且距上次强制刷新超过冷却时间时才重新拉取，防止无效令牌放大对 SSO 的请求。
  async function keysForToken(token: string): Promise<OidcPublicJwk[]> {
    const keys = await loadJwks(false);
    const kid = readJwtKid(token);
    if (!kid || keys.some(key => key.kid === kid) || Date.now() - lastForcedJwksAt < jwksForcedRefreshCooldownMs) return keys;
    lastForcedJwksAt = Date.now();
    return loadJwks(true);
  }

  async function verifyWorkbenchJwt(token: string) {
    return verifyEs256Jwt({ token, keys: await keysForToken(token), issuer: oidcIssuer, audience: "codaWorkbench", expectedTyp: "at+jwt" });
  }

  async function verifyWorkbenchIdToken(token: string, expectedNonce: string) {
    return verifyEs256Jwt({ token, keys: await keysForToken(token), issuer: oidcIssuer, audience: "codaWorkbench", expectedTyp: "JWT", expectedNonce });
  }

  function sessionTenant(session: Pick<IdentitySession, "profile">): TenantId {
    if (session.profile.issuer !== oidcIssuer) {
      throw Object.assign(new Error("登录身份签发方无效，请重新登录"), { status: 401 });
    }
    const parsed = tenantSchema.safeParse(session.profile.tenant);
    if (!parsed.success) {
      throw Object.assign(new Error("登录租户信息缺失，请重新登录"), { status: 401 });
    }
    return parsed.data;
  }

  async function beginLogin(loginNonce: string, prompt?: "select_account" | "login") {
    if (!nonceFormatRegex.test(loginNonce)) {
      throw Object.assign(new Error("登录防伪随机数无效"), { status: 400 });
    }
    const pkce = createPkcePair();
    const state = createOidcRandom();
    const nonce = createOidcRandom();
    const flowId = sha256Hex(`oidcFlow:${state}`);
    const expiresAt = Date.now() + 10 * 60 * 1000;
    await store.saveChallenge({
      id: flowId,
      issuer: oidcIssuer,
      challenge: {
        token: JSON.stringify({
          stage: "init",
          state,
          nonce,
          codeVerifier: pkce.verifier,
          loginNonceHash: sha256Hex(`loginNonce:${loginNonce}`),
        }),
        expiresAt,
        methods: [],
      },
      attempts: 0,
    });
    const authorizeUrl = oidcClient.buildAuthorizeUrl({
      state,
      nonce,
      codeChallenge: pkce.challenge,
      scope: "openid profile email offline_access coda.workbench coda.gateway",
      audience: "codaWorkbench",
      ...(prompt ? { prompt } : {}),
    });
    return { authorizeUrl };
  }

  async function completeCallback(query: {
    code?: string;
    state?: string;
    iss?: string;
    error?: string;
    error_description?: string;
  }): Promise<{ commitTicket: string }> {
    if (!query.state || !nonceFormatRegex.test(query.state)) {
      throw callbackFailure("invalid_callback", 400);
    }
    if (!query.iss || query.iss !== oidcIssuer) {
      throw callbackFailure("invalid_callback", 400);
    }
    const hasCode = Boolean(query.code);
    const hasError = Boolean(query.error);
    if ((hasCode && hasError) || (!hasCode && !hasError)) {
      throw callbackFailure("invalid_callback", 400);
    }
    const flowId = sha256Hex(`oidcFlow:${query.state}`);
    if (flowLocks.has(flowId)) throw callbackFailure("invalid_callback", 409);
    flowLocks.add(flowId);
    try {
      const flow = await store.getChallenge(flowId);
      if (!flow || flow.issuer !== oidcIssuer || flow.challenge.expiresAt <= Date.now()) {
        if (flow) await store.deleteChallenge(flowId);
        throw callbackFailure("expired", 401);
      }
      let saved: { stage: string; state: string; nonce: string; codeVerifier: string; loginNonceHash: string };
      try {
        saved = JSON.parse(flow.challenge.token) as typeof saved;
      } catch {
        await store.deleteChallenge(flowId);
        throw callbackFailure("expired", 401);
      }
      if (saved.stage !== "init" || !sameString(query.state, saved.state)) {
        throw callbackFailure("invalid_callback", 401);
      }
      await store.deleteChallenge(flowId);
      if (query.error) {
        throw callbackFailure("access_denied", 401);
      }

      let tokenRes;
      try {
        tokenRes = await oidcClient.exchangeCode({
          code: query.code!,
          codeVerifier: saved.codeVerifier,
          audience: "codaWorkbench",
        });
      } catch (err) {
        const status = (err as { status?: number })?.status ?? 500;
        throw callbackFailure(status >= 500 ? "upstream_error" : "access_denied", status);
      }
      if (!tokenRes.id_token) {
        throw callbackFailure("upstream_error", 502);
      }
      let idClaims;
      let accessClaims;
      try {
        idClaims = await verifyWorkbenchIdToken(tokenRes.id_token, saved.nonce);
        accessClaims = await verifyWorkbenchJwt(tokenRes.access_token);
      } catch {
        throw callbackFailure("access_denied", 401);
      }
      if (
        !uuidRegex.test(idClaims.sub) ||
        idClaims.sub !== accessClaims.sub ||
        !idClaims.sid ||
        idClaims.sid !== accessClaims.sid ||
        idClaims.tenant !== accessClaims.tenant ||
        idClaims.azp !== "codaWorkbench" ||
        accessClaims.azp !== "codaWorkbench" ||
        !accessClaims.scope.split(" ").includes("coda.workbench")
      ) {
        throw callbackFailure("access_denied", 401);
      }

      const sessionExpiresAt = Date.now() + 7 * 24 * 3600 * 1000;
      const username = idClaims.preferred_username?.trim() || idClaims.email?.trim() || idClaims.sub;
      const displayName = idClaims.name?.trim() || username;
      const stagedSession: Omit<IdentitySession, "id"> = {
        userId: idClaims.sub,
        profile: {
          issuer: oidcIssuer,
          subject: idClaims.sub,
          username,
          displayName,
          tenant: idClaims.tenant,
        },
        credentials: {
          accessToken: tokenRes.access_token,
          expiresAt: Date.now() + tokenRes.expires_in * 1000,
          refreshToken: tokenRes.refresh_token,
          refreshExpiresAt: sessionExpiresAt,
          sessionId: idClaims.sid,
        },
        expiresAt: sessionExpiresAt,
      };

      const commitTicket = createOidcRandom();
      const ticketId = sha256Hex(`oidcCommit:${commitTicket}`);
      await store.saveChallenge({
        id: ticketId,
        issuer: oidcIssuer,
        challenge: {
          token: JSON.stringify({
            stage: "ready",
            loginNonceHash: saved.loginNonceHash,
            stagedSession,
          }),
          expiresAt: Date.now() + 60 * 1000,
          methods: [],
        },
        attempts: 0,
      });
      return { commitTicket };
    } finally {
      flowLocks.delete(flowId);
    }
  }

  async function commitCallback(commitTicket: string, loginNonce: string) {
    if (!nonceFormatRegex.test(commitTicket) || !nonceFormatRegex.test(loginNonce)) {
      throw Object.assign(new Error("登录确认凭据无效"), { status: 400 });
    }
    const ticketId = sha256Hex(`oidcCommit:${commitTicket}`);
    if (flowLocks.has(ticketId)) throw Object.assign(new Error("登录正在确认"), { status: 409 });
    flowLocks.add(ticketId);
    try {
      const record = await store.getChallenge(ticketId);
      if (!record || record.issuer !== oidcIssuer || record.challenge.expiresAt <= Date.now()) {
        if (record) await store.deleteChallenge(ticketId);
        throw Object.assign(new Error("登录确认已过期，请重新登录"), { status: 401 });
      }
      let parsed: { stage: string; loginNonceHash: string; stagedSession: Omit<IdentitySession, "id"> };
      try {
        parsed = JSON.parse(record.challenge.token) as typeof parsed;
      } catch {
        await store.deleteChallenge(ticketId);
        throw Object.assign(new Error("登录确认记录无效"), { status: 401 });
      }
      const expectedHash = sha256Hex(`loginNonce:${loginNonce}`);
      if (parsed.stage !== "ready" || !sameString(expectedHash, parsed.loginNonceHash)) {
        throw Object.assign(new Error("登录请求与当前页面不匹配，请重新登录"), { status: 401 });
      }
      await store.deleteChallenge(ticketId);
      const token = createOidcRandom();
      const id = identityTokenHash(token);
      const session: IdentitySession = { id, ...parsed.stagedSession };
      if (!(await store.saveSession(session, true))) {
        throw new Error("工作台登录会话保存失败");
      }
      return {
        kind: "authenticated" as const,
        token,
        expiresAt: session.expiresAt,
        user: {
          id: session.userId,
          username: session.profile.username,
          displayName: session.profile.displayName,
        },
      };
    } finally {
      flowLocks.delete(ticketId);
    }
  }

  async function refreshStoredSessionUnlocked(id: string): Promise<IdentitySession> {
    const session = await store.getSession(id);
    if (!session || session.expiresAt <= Date.now() || !uuidRegex.test(session.userId) || !session.credentials.sessionId) {
      await store.deleteSession(id);
      throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
    }
    const expectedTenant = sessionTenant(session);
    if (session.credentials.expiresAt <= Date.now() + 60000) {
      if (!session.credentials.refreshToken) {
        await store.deleteSession(id);
        throw Object.assign(new Error("登录已过期，请重新登录"), { status: 401 });
      }
      let refreshed;
      try {
        refreshed = await oidcClient.refreshToken({
          refreshToken: session.credentials.refreshToken,
          audience: "codaWorkbench",
        });
      } catch (error) {
        const oauthError = (error as { oauthError?: unknown })?.oauthError;
        if ((error as { status?: number })?.status === 401 || oauthError === "invalid_target") {
          await store.deleteSession(id);
        }
        if (oauthError === "invalid_target") {
          throw Object.assign(new Error("登录权限已更新，请重新登录"), { status: 401, code: "invalid_target" });
        }
        throw error;
      }
      const nextRefreshToken = refreshed.refresh_token ?? session.credentials.refreshToken;
      if (refreshed.refresh_token && refreshed.refresh_token !== session.credentials.refreshToken) {
        session.credentials = {
          ...session.credentials,
          refreshToken: refreshed.refresh_token,
        };
        if (!(await store.saveSession(session, false))) {
          throw Object.assign(new Error("登录已退出"), { status: 401 });
        }
      }
      const claims = await verifyWorkbenchJwt(refreshed.access_token);
      if (
        claims.sub !== session.userId ||
        claims.sid !== session.credentials.sessionId ||
        claims.tenant !== expectedTenant ||
        claims.azp !== "codaWorkbench" ||
        !claims.scope.split(" ").includes("coda.workbench")
      ) {
        await store.deleteSession(id);
        throw Object.assign(new Error("登录身份不一致，请重新登录"), { status: 401 });
      }
      session.credentials = {
        accessToken: refreshed.access_token,
        expiresAt: Date.now() + refreshed.expires_in * 1000,
        refreshToken: nextRefreshToken,
        refreshExpiresAt: session.credentials.refreshExpiresAt,
        sessionId: claims.sid,
      };
      if (!(await store.saveSession(session, false))) {
        throw Object.assign(new Error("登录已退出"), { status: 401 });
      }
    }
    const claims = await verifyWorkbenchJwt(session.credentials.accessToken);
    if (
      claims.sub !== session.userId ||
      claims.sid !== session.credentials.sessionId ||
      claims.tenant !== expectedTenant ||
      claims.azp !== "codaWorkbench" ||
      !claims.scope.split(" ").includes("coda.workbench")
    ) {
      await store.deleteSession(id);
      throw Object.assign(new Error("登录凭据无效，请重新登录"), { status: 401 });
    }
    return session;
  }

  async function refreshStoredSession(id: string): Promise<IdentitySession> {
    if (!/^[a-f0-9]{64}$/.test(id)) throw Object.assign(new Error("登录已失效"), { status: 401 });
    const pending = checks.get(id);
    if (pending) return pending;
    const checking = refreshStoredSessionUnlocked(id);
    checks.set(id, checking);
    try {
      return await checking;
    } finally {
      if (checks.get(id) === checking) checks.delete(id);
    }
  }

  async function verifyIntrospectedSession(id: string, session: IdentitySession): Promise<void> {
    let expectedTenant: TenantId;
    try {
      expectedTenant = sessionTenant(session);
    } catch (error) {
      await store.deleteSession(id);
      throw error;
    }
    const intro = await oidcClient.introspect(session.credentials.accessToken);
    if (
      !intro.active ||
      intro.sub !== session.userId ||
      intro.sid !== session.credentials.sessionId ||
      intro.aud !== "codaWorkbench" ||
      intro.client_id !== "codaWorkbench" ||
      intro.tenant !== expectedTenant ||
      !intro.scope?.split(" ").includes("coda.workbench")
    ) {
      await store.deleteSession(id);
      throw Object.assign(new Error("登录会话已失效，请重新登录"), { status: 401 });
    }
  }

  async function authenticateStoredSession(id: string, authOptions: { requireIntrospect?: boolean } = {}): Promise<IdentitySession> {
    const session = await refreshStoredSession(id);
    if (authOptions.requireIntrospect) {
      await verifyIntrospectedSession(id, session);
    }
    return session;
  }

  function authenticate(token: string, authOptions: { requireIntrospect?: boolean } = {}) {
    return authenticateStoredSession(identityTokenHash(token), authOptions);
  }

  async function logout(token: string) {
    const id = identityTokenHash(token);
    const session = await store.getSession(id);
    await store.deleteSession(id);
    if (!session?.credentials.refreshToken) {
      return { upstreamSignedOut: true, relayTokensRevoked: true };
    }
    try {
      await oidcClient.revoke(session.credentials.refreshToken);
      return { upstreamSignedOut: true, relayTokensRevoked: true };
    } catch {
      return { upstreamSignedOut: false, relayTokensRevoked: true };
    }
  }

  async function sessionUser(token: string) {
    const session = await store.getSession(identityTokenHash(token));
    return session && { id: session.userId, tenant: session.profile.tenant };
  }

  return {
    ssoOrigin, fetchRequest, beginLogin, completeCallback, commitCallback,
    authenticate, authenticateStoredSession, sessionUser, logout,
  };
}

export type RelayIdentity = ReturnType<typeof createRelayIdentity>;
