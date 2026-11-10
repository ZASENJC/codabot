import { createHash, timingSafeEqual } from "node:crypto";
import { z } from "zod";
import {
  createOidcClient,
  createOidcRandom,
  createPkcePair,
  createSafeOutboundFetch,
  readJwtKid,
  readResponseTextLimited,
  verifyEs256Jwt,
} from "@coda/identity/oidc";
import type { OidcPublicJwk, TenantId } from "@coda/identity/oidc";
import { identityTokenHash } from "@coda/identity/service";
import type { IdentitySession, SiteEntitlement } from "@coda/identity/types";
import type { CloudDatabase } from "@/utils/cloud/database";
import type { ProjectChannel } from "@/utils/cloud/types";

const uuidRegex = /^[0-9a-f]{8}-[0-9a-f]{4}-[1-8][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i;
const nonceFormatRegex = /^[A-Za-z0-9_-]{43}$/;
const tenantSchema = z.enum(["coda", "siteA", "siteB"]);
const maxSsoResponseBytes = 2 * 1024 * 1024;
// 站点模型在多个分组时每组各占一条，权益响应按桌面端同样放宽到 8 MiB。
const maxSsoEntitlementBytes = 8 * 1024 * 1024;

export type CallbackErrorCode = "invalid_callback" | "expired" | "access_denied" | "upstream_error";

const entitlementEnvelopeSchema = z.object({
  code: z.number().int(),
  data: z.object({
    status: z.enum(["active", "expired", "disabled"]),
    plan: z.object({ code: z.string(), name: z.string() }),
    modelIds: z.array(z.string()),
    modelMetadata: z.record(z.string(), z.unknown()).optional(),
    quota: z.object({ unit: z.string(), remaining: z.string(), resetAt: z.number().nullable() }).nullable(),
    manageUrl: z.string(),
    rechargeUrl: z.string(),
  }).nullable(),
  message: z.string().optional(),
});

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

export function createCloudIdentity(
  store: CloudDatabase["identityStore"],
  database: CloudDatabase,
  options: { cloudOrigin: string; ssoOrigin?: string; gatewayOrigin?: string; workbenchClientSecret?: string } = {
    cloudOrigin: process.env.CODA_CLOUD_ORIGIN ?? "",
    ssoOrigin: process.env.CODA_SSO_ORIGIN,
    gatewayOrigin: process.env.CODA_GATEWAY_ORIGIN,
    workbenchClientSecret: process.env.CODA_WORKBENCH_CLIENT_SECRET,
  },
) {
  const cloudOrigin = options.cloudOrigin.trim();
  const ssoOrigin = readRootOrigin((options.ssoOrigin ?? process.env.CODA_SSO_ORIGIN)?.trim() ?? "", "CODA_SSO_ORIGIN");
  // 网关可部署在独立域名；未配置时与 SSO 同源。
  const gatewayValue = (options.gatewayOrigin ?? process.env.CODA_GATEWAY_ORIGIN)?.trim();
  const gatewayOrigin = gatewayValue ? readRootOrigin(gatewayValue, "CODA_GATEWAY_ORIGIN") : ssoOrigin;
  const clientSecret = options.workbenchClientSecret ?? process.env.CODA_WORKBENCH_CLIENT_SECRET ?? "";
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
  const gatewayTokens = new Map<string, { token: string; expiresAt: number }>();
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

  async function verifyWorkbenchJwt(token: string, audience: "codaWorkbench" | "codaGateway" = "codaWorkbench") {
    return verifyEs256Jwt({ token, keys: await keysForToken(token), issuer: oidcIssuer, audience, expectedTyp: "at+jwt" });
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

  async function beginLogin(loginNonce: string, tenantHint?: TenantId, prompt?: "select_account" | "login") {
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
      tenantHint,
      audience: "codaWorkbench",
      ...(prompt ? { prompt } : {}),
    });
    return { authorizeUrl };
  }

  async function completeCallback(query: {
    code?: string;
    state?: string;
    error?: string;
    error_description?: string;
  }): Promise<{ commitTicket: string }> {
    if (!query.state || !nonceFormatRegex.test(query.state)) {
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
      const stagedSession: Omit<IdentitySession, "id"> = {
        userId: idClaims.sub,
        profile: {
          issuer: oidcIssuer,
          subject: idClaims.sub,
          username: idClaims.preferred_username,
          displayName: idClaims.name,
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
    if (session.credentials.expiresAt <= Date.now() + 30000) {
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
        if ((error as { status?: number })?.status === 401) await store.deleteSession(id);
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
    const checking = serializeSession(id, () => refreshStoredSessionUnlocked(id));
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

  async function gatewayAccessToken(sessionId: string): Promise<string> {
    if (!/^[a-f0-9]{64}$/.test(sessionId)) throw Object.assign(new Error("登录已失效"), { status: 401 });
    return serializeSession(sessionId, async () => {
      const session = await refreshStoredSessionUnlocked(sessionId);
      await verifyIntrospectedSession(sessionId, session);
      const cached = gatewayTokens.get(sessionId);
      if (cached && cached.expiresAt > Date.now() + 30000) {
        return cached.token;
      }
      if (!session.credentials.refreshToken) {
        throw Object.assign(new Error("工作台会话缺少刷新令牌，请重新登录"), { status: 401 });
      }
      const refreshed = await oidcClient.refreshToken({
        refreshToken: session.credentials.refreshToken,
        audience: "codaGateway",
      });
      session.credentials = {
        ...session.credentials,
        refreshToken: refreshed.refresh_token ?? session.credentials.refreshToken,
      };
      if (!(await store.saveSession(session, false))) {
        throw Object.assign(new Error("工作台会话已失效"), { status: 401 });
      }
      const claims = await verifyWorkbenchJwt(refreshed.access_token, "codaGateway");
      const expectedTenant = sessionTenant(session);
      if (
        claims.sub !== session.userId ||
        claims.sid !== session.credentials.sessionId ||
        claims.tenant !== expectedTenant ||
        claims.azp !== "codaWorkbench" ||
        !claims.scope.split(" ").includes("coda.gateway")
      ) {
        await store.deleteSession(sessionId);
        throw Object.assign(new Error("网关访问令牌声明不匹配"), { status: 401 });
      }
      const expiresAt = Date.now() + refreshed.expires_in * 1000;
      gatewayTokens.set(sessionId, { token: refreshed.access_token, expiresAt });
      return refreshed.access_token;
    });
  }

  async function authenticateBearer(accessToken: string, authOptions: { requireIntrospect?: boolean } = {}): Promise<IdentitySession & { isDevice: true; deviceToken: string }> {
    const claims = await verifyWorkbenchJwt(accessToken);
    if (!uuidRegex.test(claims.sub) || !claims.sid) {
      throw Object.assign(new Error("访问令牌主体无效"), { status: 401 });
    }
    if (claims.azp !== "codaDesktop") {
      throw Object.assign(new Error("Bearer 路径仅限桌面设备客户端使用"), { status: 403 });
    }
    if (!claims.scope.split(" ").includes("coda.workbench")) {
      throw Object.assign(new Error("访问令牌缺少工作台权限"), { status: 403 });
    }
    let username = claims.sub;
    let displayName = claims.sub;
    if (authOptions.requireIntrospect) {
      const intro = await oidcClient.introspect(accessToken);
      if (
        !intro.active ||
        intro.sub !== claims.sub ||
        intro.sid !== claims.sid ||
        intro.aud !== "codaWorkbench" ||
        intro.client_id !== "codaDesktop" ||
        intro.tenant !== claims.tenant ||
        !intro.scope?.split(" ").includes("coda.workbench")
      ) {
        throw Object.assign(new Error("客户端登录凭据已失效"), { status: 401 });
      }
      if (intro.username) username = intro.username;
      if (intro.displayName) displayName = intro.displayName;
    }
    database.upsertShadowUser(claims.sub);
    return {
      id: claims.sid,
      userId: claims.sub,
      profile: { issuer: oidcIssuer, subject: claims.sub, username, displayName, tenant: claims.tenant },
      credentials: { accessToken, expiresAt: claims.exp * 1000, sessionId: claims.sid },
      expiresAt: claims.exp * 1000,
      isDevice: true,
      deviceToken: claims.sid,
    };
  }

  async function logout(token: string) {
    const id = identityTokenHash(token);
    gatewayTokens.delete(id);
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
    return session?.userId;
  }

  async function storedSession(token: string) {
    return store.getSession(identityTokenHash(token));
  }

  function assertDeviceAccess(data: { sessionId: string; channel?: ProjectChannel; deviceId?: string }) {
    if (data.channel !== "device") return;
    if (!data.deviceId) {
      throw Object.assign(new Error("旧设备任务缺少授权关联，已停止执行"), { status: 409, taskAccessRevoked: true });
    }
  }

  async function entitlement(session: IdentitySession): Promise<SiteEntitlement> {
    const current = session.credentials.refreshToken
      ? await authenticateStoredSession(session.id)
      : session;
    sessionTenant(current);
    const response = await fetchRequest(`${ssoOrigin}/api/sso/account/entitlement`, {
      method: "GET",
      headers: {
        Authorization: `Bearer ${current.credentials.accessToken}`,
        Accept: "application/json",
      },
      redirect: "error",
    }).catch(() => {
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
    });
    const text = await readResponseTextLimited(response, maxSsoEntitlementBytes);
    let parsed: z.infer<typeof entitlementEnvelopeSchema>;
    try {
      parsed = entitlementEnvelopeSchema.parse(JSON.parse(text));
    } catch {
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502 });
    }
    if (!response.ok || parsed.code !== 200 || !parsed.data) {
      if (response.status >= 500) throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
      throw Object.assign(new Error(parsed.message || "获取权益信息失败"), { status: response.status === 401 ? 401 : 502 });
    }
    return parsed.data as SiteEntitlement;
  }

  const sessionQueues = new Map<string, Promise<unknown>>();

  function serializeSession<T>(sessionId: string, run: () => Promise<T>) {
    const previous = sessionQueues.get(sessionId) ?? Promise.resolve();
    const result = previous.then(run, run);
    const settled = result.catch(() => {});
    sessionQueues.set(sessionId, settled);
    void settled.then(() => { if (sessionQueues.get(sessionId) === settled) sessionQueues.delete(sessionId); });
    return result;
  }

  return {
    ssoOrigin,
    gatewayOrigin,
    oidcIssuer,
    fetchRequest,
    sessionTenant,
    beginLogin,
    completeCallback,
    commitCallback,
    authenticate,
    authenticateStoredSession,
    authenticateBearer,
    gatewayAccessToken,
    sessionUser,
    storedSession,
    logout,
    entitlement,
    assertDeviceAccess,
    id: "oidc" as const,
  };
}

export type CloudIdentity = ReturnType<typeof createCloudIdentity>;
