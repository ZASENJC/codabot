import { createHash, randomUUID, timingSafeEqual } from "node:crypto";
import type { Request } from "express";
import {
  createOidcRandom,
  oidcTokenHash,
  signEs256Jwt,
  verifyEs256Jwt,
  verifyPkceS256,
} from "@coda/identity/oidc";
import type { OidcIdTokenClaims, OidcTokenAudience, TenantId } from "@coda/identity/oidc";
import { createAccessTokenVerifier, getClientFromSql, OidcError, type OidcClientRecord } from "@coda/sso-data/accessToken";
import type { SsoDatabase } from "@/utils/sso/database";
import { isPrivateOrReservedIp, lockSessionGraph } from "@/utils/sso/database";
import type { SsoIdentity } from "@/utils/sso/identity";

export { OidcError, type OidcClientRecord, type OidcErrorCode } from "@coda/sso-data/accessToken";

const accessTokenTtlSeconds = 300;
const idTokenTtlSeconds = 300;
const authCodeTtlMs = 60 * 1000;
const tokenFormatRegex = /^[A-Za-z0-9_-]{43,128}$/;

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function sameHex(left: string, right: string): boolean {
  const a = Buffer.from(left, "hex");
  const b = Buffer.from(right, "hex");
  return a.length === b.length && a.length > 0 && timingSafeEqual(a, b);
}

function audienceScope(audience: OidcTokenAudience): string | undefined {
  if (audience === "codaGateway") return "coda.gateway";
  if (audience === "codaWorkbench") return "coda.workbench";
  return undefined;
}

function accessTokenScopeForAudience(grantedScope: string, audience: OidcTokenAudience): string {
  const target = audienceScope(audience);
  const scopes = grantedScope.split(" ").filter(item => {
    if (item === "coda.gateway" || item === "coda.workbench") return item === target;
    return true;
  });
  return scopes.join(" ");
}


function markRefreshUnconsumed(cause: unknown): Error {
  const err = cause instanceof Error ? cause : Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
  return Object.assign(err, { refreshUnconsumed: true as const });
}

export function parseClientBasicAuth(req: Request): { clientId: string; clientSecret: string } | undefined {
  const header = req.get("authorization");
  if (!header) return undefined;
  if (!header.startsWith("Basic ")) {
    throw new OidcError("invalid_client", "仅支持 HTTP Basic 客户端认证", 401, "Basic");
  }
  const raw = header.slice("Basic ".length).trim();
  if (!raw || raw.length > 2048 || !/^[A-Za-z0-9+/]+=*$/.test(raw)) {
    throw new OidcError("invalid_client", "Basic 认证头编码无效", 401, "Basic");
  }
  let decoded: string;
  try {
    decoded = Buffer.from(raw, "base64").toString("utf8");
  } catch {
    throw new OidcError("invalid_client", "Basic 认证头解码失败", 401, "Basic");
  }
  const sep = decoded.indexOf(":");
  if (sep <= 0) throw new OidcError("invalid_client", "Basic 认证头格式无效", 401, "Basic");
  try {
    return {
      clientId: decodeURIComponent(decoded.slice(0, sep)),
      clientSecret: decodeURIComponent(decoded.slice(sep + 1)),
    };
  } catch {
    throw new OidcError("invalid_client", "Basic 认证头 URL 编码无效", 401, "Basic");
  }
}

export function createSsoOidc({
  database,
  ssoOrigin,
  identity,
}: {
  database: SsoDatabase;
  ssoOrigin: string;
  identity: SsoIdentity;
}) {
  const issuer = `${ssoOrigin}/oidc`;
  const sql = database.sql;

  const { getClient, keysForToken, verifyAccessToken } = createAccessTokenVerifier({ database, issuer });

  function sameAuthenticatedClient(current: OidcClientRecord | undefined, caller: OidcClientRecord): current is OidcClientRecord {
    if (!current || current.clientId !== caller.clientId || current.clientType !== caller.clientType) return false;
    if (current.clientType === "confidential") {
      if (!current.secretHash || !caller.secretHash || !sameHex(current.secretHash, caller.secretHash)) return false;
    }
    return true;
  }

  function isAllowedHttpsRedirectUri(uri: string): boolean {
    let parsed: URL;
    try { parsed = new URL(uri); }
    catch { return false; }
    if (parsed.protocol !== "https:" || parsed.username || parsed.password || parsed.hash) return false;
    if (parsed.hostname === "localhost" || isPrivateOrReservedIp(parsed.hostname)) return false;
    return true;
  }

  function matchRedirectUri(client: OidcClientRecord, redirectUri: string): boolean {
    if (client.clientType !== "public" || client.clientId !== "codaDesktop") {
      return isAllowedHttpsRedirectUri(redirectUri) && client.redirectUris.includes(redirectUri);
    }
    let parsed: URL;
    try { parsed = new URL(redirectUri); }
    catch { return false; }
    if (
      parsed.protocol !== "http:" ||
      parsed.hostname !== "127.0.0.1" ||
      parsed.pathname !== "/oidc/callback" ||
      parsed.username ||
      parsed.password ||
      parsed.search ||
      parsed.hash
    ) {
      return false;
    }
    if (!/^\d{1,5}$/.test(parsed.port) || Number(parsed.port) < 1024 || Number(parsed.port) > 65535) return false;
    const portless = `http://127.0.0.1${parsed.pathname}`;
    return client.redirectUris.includes(portless);
  }

  function matchPostLogoutRedirectUri(client: OidcClientRecord, postLogoutRedirectUri: string): boolean {
    return isAllowedHttpsRedirectUri(postLogoutRedirectUri) && client.postLogoutRedirectUris.includes(postLogoutRedirectUri);
  }

  async function authenticateClient(clientId: string, clientSecret: string | undefined): Promise<OidcClientRecord> {
    const client = await getClient(clientId);
    if (!client) throw new OidcError("invalid_client", "客户端认证失败", 401, "Basic");
    if (client.clientType === "confidential") {
      if (!clientSecret || !client.secretHash || !sameHex(sha256Hex(clientSecret), client.secretHash)) {
        throw new OidcError("invalid_client", "客户端认证失败", 401, "Basic");
      }
    } else if (clientSecret !== undefined) {
      throw new OidcError("invalid_client", "公开客户端不得携带密钥", 401, "Basic");
    }
    return client;
  }

  function normalizeScope(client: OidcClientRecord, requested: string | undefined, audience: OidcTokenAudience): string {
    const scopes = Array.from(new Set((requested ?? "openid").split(/\s+/).filter(Boolean)));
    const required = audienceScope(audience);
    if (required && !scopes.includes(required)) scopes.push(required);
    if (!scopes.length || scopes.some(item => !client.allowedScopes.includes(item))) {
      throw new OidcError("invalid_scope", "请求的权限范围无效");
    }
    if (audience === "oidcUserinfo" && scopes.some(item => item.startsWith("coda.") || item === "offline_access")) {
      throw new OidcError("invalid_scope", "UserInfo 受众不允许请求网关、工作台或离线刷新权限");
    }
    return scopes.join(" ");
  }

  function resolveAudience(client: OidcClientRecord, requested: string | undefined): OidcTokenAudience {
    const audience = (requested ?? client.defaultAudience) as OidcTokenAudience;
    if (!client.allowedAudiences.includes(audience)) throw new OidcError("invalid_request", "目标资源不允许");
    return audience;
  }

  async function validateAuthorizeRequest(query: Record<string, unknown>) {
    for (const [key, value] of Object.entries(query)) {
      if (Array.isArray(value)) throw new OidcError("invalid_request", `参数 ${key} 不允许重复传入`);
      if (value !== undefined && typeof value !== "string") throw new OidcError("invalid_request", `参数 ${key} 格式无效`);
    }
    const get = (key: string) => (typeof query[key] === "string" ? (query[key] as string) : undefined);
    for (const forbidden of ["request", "request_uri"]) {
      if (query[forbidden] !== undefined) throw new OidcError("invalid_request", "不支持 request 参数");
    }
    const clientId = get("client_id") ?? "";
    const client = await getClient(clientId);
    if (!client) throw new OidcError("invalid_client", "客户端不存在或已停用");
    const redirectUri = get("redirect_uri") ?? "";
    if (!matchRedirectUri(client, redirectUri)) throw new OidcError("invalid_request", "redirect_uri 未登记");
    const state = get("state");
    if (!state || state.length > 512) throw new OidcError("invalid_request", "缺少 state");
    if (get("response_type") !== "code") throw new OidcError("unsupported_response_type", "仅支持 response_type=code");
    if (get("response_mode") && get("response_mode") !== "query") throw new OidcError("invalid_request", "仅支持 response_mode=query");
    const codeChallenge = get("code_challenge") ?? "";
    if (get("code_challenge_method") !== "S256" || !/^[A-Za-z0-9_-]{43}$/.test(codeChallenge)) {
      throw new OidcError("invalid_request", "必须使用规范 43 字符 PKCE S256 code_challenge");
    }
    const audience = resolveAudience(client, get("audience"));
    const scope = normalizeScope(client, get("scope"), audience);
    const nonce = get("nonce");
    if (scope.split(" ").includes("openid") && (!nonce || nonce.length > 256)) {
      throw new OidcError("invalid_request", "请求 openid 时必须提供 nonce");
    }
    const promptRaw = get("prompt");
    let prompts: ("none" | "login" | "consent" | "select_account")[] = [];
    if (promptRaw !== undefined) {
      const parts = promptRaw.split(/\s+/).filter(Boolean);
      if (!parts.length || parts.some(item => !["none", "login", "consent", "select_account"].includes(item))) {
        throw new OidcError("invalid_request", "不支持的 prompt 参数");
      }
      if (parts.includes("none") && parts.length > 1) {
        throw new OidcError("invalid_request", "prompt=none 不能与其他值同时使用");
      }
      prompts = parts as ("none" | "login" | "consent" | "select_account")[];
    }
    const maxAgeRaw = get("max_age");
    let maxAge: number | undefined;
    if (maxAgeRaw !== undefined) {
      if (!/^\d{1,10}$/.test(maxAgeRaw)) throw new OidcError("invalid_request", "max_age 必须为非负整数");
      maxAge = Number(maxAgeRaw);
    }
    const reauthTicket = get("reauth_ticket");
    if (reauthTicket !== undefined && (reauthTicket.length < 16 || reauthTicket.length > 2048)) {
      throw new OidcError("invalid_request", "reauth_ticket 无效");
    }
    const tenantHint = get("tenant_hint");
    const hint = tenantHint && ["coda", "siteA", "siteB"].includes(tenantHint) ? tenantHint as TenantId : undefined;
    return { client, redirectUri, state, codeChallenge, audience, scope, nonce, prompts, maxAge, reauthTicket, tenantHint: hint };
  }

  function createReauthTicket(authReq: { client: OidcClientRecord; state: string }, previousSessionId?: string): string {
    return database.seal(
      {
        clientId: authReq.client.clientId,
        state: authReq.state,
        previousSessionId: previousSessionId ?? null,
        issuedAtMs: Date.now(),
      },
      `oidcReauth:${authReq.client.clientId}:${authReq.state}`,
    );
  }

  async function hasConsent(userId: string, clientId: string, scope: string): Promise<boolean> {
    const rows = await sql`
      SELECT "scope" FROM "oidcConsents" WHERE "userId" = ${userId}::uuid AND "clientId" = ${clientId}
    ` as { scope: string }[];
    if (!rows[0]) return false;
    const granted = new Set(rows[0].scope.split(" "));
    return scope.split(" ").every(item => granted.has(item));
  }

  async function grantConsent(userId: string, clientId: string, scope: string) {
    await sql`
      INSERT INTO "oidcConsents" ("userId", "clientId", "scope", "updatedAt")
      VALUES (${userId}::uuid, ${clientId}, ${scope}, now())
      ON CONFLICT ("userId", "clientId") DO UPDATE SET "scope" = EXCLUDED."scope", "updatedAt" = now()
    `;
  }

  async function sessionCreatedAtMs(sessionId: string): Promise<number | undefined> {
    const rows = await sql`SELECT "createdAt" FROM "sessions" WHERE "id" = ${sessionId}` as { createdAt: Date }[];
    return rows[0]?.createdAt.getTime();
  }

  async function verifySessionFreshness(authReq: Awaited<ReturnType<typeof validateAuthorizeRequest>>, sessionId: string): Promise<boolean> {
    const createdAtMs = await sessionCreatedAtMs(sessionId);
    if (createdAtMs === undefined) return false;
    const nowMs = Date.now();
    let validReauthTicket = false;
    if (authReq.reauthTicket) {
      try {
        const ticket = database.unseal<{
          clientId: string;
          state: string;
          previousSessionId: string | null;
          issuedAtMs: number;
        }>(authReq.reauthTicket, `oidcReauth:${authReq.client.clientId}:${authReq.state}`);
        if (
          ticket.clientId === authReq.client.clientId &&
          ticket.state === authReq.state &&
          (ticket.previousSessionId === null || ticket.previousSessionId !== sessionId) &&
          createdAtMs >= ticket.issuedAtMs &&
          nowMs - ticket.issuedAtMs <= 10 * 60 * 1000 &&
          nowMs - createdAtMs <= 60 * 1000
        ) {
          validReauthTicket = true;
        }
      } catch {
        validReauthTicket = false;
      }
    }
    if (authReq.prompts.includes("login") && !validReauthTicket) {
      return false;
    }
    if (authReq.maxAge !== undefined) {
      if (authReq.maxAge === 0) return validReauthTicket;
      if (nowMs - createdAtMs > authReq.maxAge * 1000) return false;
    }
    return true;
  }

  async function issueAuthorizationCode(input: {
    client: OidcClientRecord;
    userId: string;
    sessionId: string;
    tenant: TenantId;
    redirectUri: string;
    scope: string;
    audience: OidcTokenAudience;
    codeChallenge: string;
    nonce?: string;
  }): Promise<string> {
    return sql.begin(async tx => {
      const currentClient = await getClientFromSql(tx, input.client.clientId, "share");
      if (!currentClient) {
        throw new OidcError("invalid_client", "客户端不存在或已停用");
      }
      if (!matchRedirectUri(currentClient, input.redirectUri)) {
        throw new OidcError("invalid_request", "redirect_uri 未登记");
      }
      if (!currentClient.allowedTenants.includes(input.tenant)) {
        throw new OidcError("access_denied", "当前账号类型不允许登录此应用", 403);
      }
      const resolvedAud = resolveAudience(currentClient, input.audience);
      const normalizedScope = normalizeScope(currentClient, input.scope, resolvedAud);
      const sessionRows = await tx`
        SELECT s."revoked", s."expiresAt", s."tenant", u."status", u."tenant" AS "userTenant"
        FROM "sessions" s JOIN "users" u ON u."id" = s."userId"
        WHERE s."id" = ${input.sessionId} AND s."userId" = ${input.userId}::uuid
        FOR UPDATE OF s
      ` as { revoked: boolean; expiresAt: Date; tenant: TenantId; status: string; userTenant: TenantId }[];
      const session = sessionRows[0];
      if (
        !session ||
        session.revoked ||
        session.status !== "active" ||
        session.expiresAt.getTime() <= Date.now() ||
        session.tenant !== input.tenant ||
        session.userTenant !== input.tenant
      ) {
        throw new OidcError("login_required", "登录会话已失效");
      }
      const code = createOidcRandom();
      await tx`
        INSERT INTO "oidcAuthCodes" (
          "codeHash", "clientId", "userId", "sessionId", "tenant", "redirectUri", "scope", "audience",
          "codeChallenge", "nonce", "familyId", "consumed", "invalidated", "expiresAt"
        ) VALUES (
          ${oidcTokenHash(code)}, ${currentClient.clientId}, ${input.userId}::uuid, ${input.sessionId}, ${input.tenant},
          ${input.redirectUri}, ${normalizedScope}, ${resolvedAud}, ${input.codeChallenge}, ${input.nonce ?? null},
          ${randomUUID()}::uuid, false, false, ${new Date(Date.now() + authCodeTtlMs)}
        )
      `;
      return code;
    });
  }

  async function userClaims(userId: string) {
    const rows = await sql`
      SELECT "id", "tenant", "email", "emailVerified", "username", "displayName", "status"
      FROM "users" WHERE "id" = ${userId}::uuid
    ` as { id: string; tenant: TenantId; email: string | null; emailVerified: boolean; username: string; displayName: string; status: string }[];
    const row = rows[0];
    if (!row || row.status !== "active") throw new OidcError("invalid_grant", "账号已停用或不存在");
    return row;
  }

  async function signTokens(input: {
    clientId: string;
    userId: string;
    sessionId: string;
    tenant: TenantId;
    scope: string;
    audience: OidcTokenAudience;
    familyId?: string;
    nonce?: string | null;
    authTime?: number;
    includeIdToken: boolean;
  }) {
    const key = await database.activeSigningKey();
    const now = Math.floor(Date.now() / 1000);
    const effectiveAccessScope = accessTokenScopeForAudience(input.scope, input.audience);
    const accessToken = signEs256Jwt({
      kid: key.kid,
      privateJwk: key.privateJwk,
      typ: "at+jwt",
      payload: {
        iss: issuer,
        sub: input.userId,
        sid: input.sessionId,
        tenant: input.tenant,
        aud: input.audience,
        azp: input.clientId,
        scope: effectiveAccessScope,
        ...(input.familyId ? { familyId: input.familyId } : {}),
        jti: randomUUID(),
        iat: now,
        nbf: now,
        exp: now + accessTokenTtlSeconds,
      },
    });
    let idToken: string | undefined;
    if (input.includeIdToken && input.scope.split(" ").includes("openid")) {
      const user = await userClaims(input.userId);
      const scopes = input.scope.split(" ");
      idToken = signEs256Jwt({
        kid: key.kid,
        privateJwk: key.privateJwk,
        typ: "JWT",
        payload: {
          iss: issuer,
          sub: input.userId,
          sid: input.sessionId,
          tenant: input.tenant,
          aud: input.clientId,
          azp: input.clientId,
          jti: randomUUID(),
          iat: now,
          nbf: now,
          exp: now + idTokenTtlSeconds,
          ...(input.nonce ? { nonce: input.nonce } : {}),
          ...(input.authTime !== undefined ? { auth_time: input.authTime } : {}),
          preferred_username: user.username,
          name: user.displayName,
          ...(scopes.includes("email") && user.email ? { email: user.email, email_verified: user.emailVerified } : {}),
        },
      });
    }
    return { accessToken, idToken, expiresIn: accessTokenTtlSeconds, effectiveAccessScope };
  }

  function refreshLifetime(tenant: TenantId, sessionExpiresAtMs: number) {
    const now = Date.now();
    if (tenant === "coda") {
      return {
        idle: new Date(now + 30 * 24 * 3600 * 1000),
        absolute: new Date(now + 90 * 24 * 3600 * 1000),
      };
    }
    const cap = Math.min(now + 7 * 24 * 3600 * 1000, sessionExpiresAtMs);
    return { idle: new Date(cap), absolute: new Date(cap) };
  }

  async function exchangeAuthorizationCode(input: {
    client: OidcClientRecord;
    code: string;
    redirectUri: string;
    codeVerifier: string;
  }) {
    if (!tokenFormatRegex.test(input.code)) throw new OidcError("invalid_grant", "授权码格式无效");
    const codeHash = oidcTokenHash(input.code);
    const grant = await sql.begin(async tx => {
      const currentClient = await getClientFromSql(tx, input.client.clientId, "share");
      if (!sameAuthenticatedClient(currentClient, input.client)) {
        return { ok: false as const, oauthError: "invalid_client" as const, status: 401, scheme: "Basic" as const, error: "客户端认证失败" };
      }
      const lookupRows = await tx`
        SELECT "sessionId", "userId" FROM "oidcAuthCodes" WHERE "codeHash" = ${codeHash}
      ` as { sessionId: string; userId: string }[];
      const lookup = lookupRows[0];
      if (!lookup) return { ok: false as const, error: "授权码无效" };

      await lockSessionGraph(tx, lookup.sessionId);
      const sessionRows = await tx`
        SELECT s."revoked", s."expiresAt", s."createdAt", u."status"
        FROM "sessions" s JOIN "users" u ON u."id" = s."userId"
        WHERE s."id" = ${lookup.sessionId} AND s."userId" = ${lookup.userId}::uuid
      ` as { revoked: boolean; expiresAt: Date; createdAt: Date; status: string }[];

      const rows = await tx`
        SELECT "codeHash", "clientId", "userId", "sessionId", "tenant", "redirectUri", "scope", "audience",
               "codeChallenge", "nonce", "familyId", "consumed", "invalidated", "expiresAt"
        FROM "oidcAuthCodes"
        WHERE "codeHash" = ${codeHash}
      ` as {
        codeHash: string; clientId: string; userId: string; sessionId: string; tenant: TenantId; redirectUri: string;
        scope: string; audience: OidcTokenAudience; codeChallenge: string; nonce: string | null; familyId: string;
        consumed: boolean; invalidated: boolean; expiresAt: Date;
      }[];
      const row = rows[0];
      if (!row) return { ok: false as const, error: "授权码无效" };
      if (row.clientId !== currentClient.clientId || row.redirectUri !== input.redirectUri || !matchRedirectUri(currentClient, row.redirectUri)) {
        return { ok: false as const, error: "授权码与客户端或回调地址不匹配" };
      }
      if (!currentClient.allowedTenants.includes(row.tenant)) {
        return { ok: false as const, error: "当前客户端不允许该站点" };
      }
      if (
        !currentClient.allowedAudiences.includes(row.audience) ||
        row.scope.split(" ").some(s => !currentClient.allowedScopes.includes(s))
      ) {
        return { ok: false as const, error: "客户端权限配置已变更，授权码已失效" };
      }
      if (!verifyPkceS256(input.codeVerifier, row.codeChallenge)) {
        return { ok: false as const, error: "PKCE 校验失败" };
      }
      if (row.invalidated) {
        return { ok: false as const, error: "客户端安全配置已更新，请重新发起授权" };
      }
      if (row.consumed) {
        await tx`UPDATE "sessions" SET "revoked" = true WHERE "id" = ${row.sessionId}`;
        await tx`UPDATE "oidcRefreshTokens" SET "state" = 'revoked' WHERE "sessionId" = ${row.sessionId}`;
        return { ok: false as const, error: "授权码已被使用，相关会话已撤销" };
      }
      await tx`UPDATE "oidcAuthCodes" SET "consumed" = true WHERE "codeHash" = ${codeHash}`;
      if (row.expiresAt.getTime() <= Date.now()) return { ok: false as const, error: "授权码已过期" };
      const session = sessionRows[0];
      if (!session || session.revoked || session.status !== "active" || session.expiresAt.getTime() <= Date.now()) {
        return { ok: false as const, error: "登录会话已失效" };
      }
      let refreshToken: string | undefined;
      if (row.scope.split(" ").includes("offline_access") && row.audience !== "oidcUserinfo") {
        refreshToken = createOidcRandom();
        const lifetime = refreshLifetime(row.tenant, session.expiresAt.getTime());
        await tx`
          INSERT INTO "oidcRefreshTokens" (
            "tokenHash", "familyId", "clientId", "userId", "sessionId", "tenant", "scope", "audience",
            "state", "invalidated", "idleExpiresAt", "absoluteExpiresAt"
          ) VALUES (
            ${oidcTokenHash(refreshToken)}, ${row.familyId}::uuid, ${row.clientId}, ${row.userId}::uuid, ${row.sessionId},
            ${row.tenant}, ${row.scope}, ${row.audience}, 'active', false, ${lifetime.idle}, ${lifetime.absolute}
          )
        `;
      }
      return { ok: true as const, row, refreshToken, authTime: Math.floor(session.createdAt.getTime() / 1000) };
    });
    if (!grant.ok) {
      throw new OidcError(grant.oauthError ?? "invalid_grant", grant.error, grant.status ?? 400, grant.scheme);
    }
    const tokens = await signTokens({
      clientId: grant.row.clientId,
      userId: grant.row.userId,
      sessionId: grant.row.sessionId,
      tenant: grant.row.tenant,
      scope: grant.row.scope,
      audience: grant.row.audience,
      ...(grant.refreshToken ? { familyId: grant.row.familyId } : {}),
      nonce: grant.row.nonce,
      authTime: grant.authTime,
      includeIdToken: true,
    });
    return {
      access_token: tokens.accessToken,
      token_type: "Bearer" as const,
      expires_in: tokens.expiresIn,
      scope: tokens.effectiveAccessScope,
      ...(grant.refreshToken ? { refresh_token: grant.refreshToken } : {}),
      ...(tokens.idToken ? { id_token: tokens.idToken } : {}),
    };
  }

  async function rotateRefreshToken(input: {
    client: OidcClientRecord;
    refreshToken: string;
    scope?: string;
    audience?: string;
  }) {
    if (!tokenFormatRegex.test(input.refreshToken)) throw new OidcError("invalid_grant", "刷新令牌格式无效");
    const tokenHash = oidcTokenHash(input.refreshToken);

    let precheckMutated = false;
    const precheck = await sql.begin(async tx => {
      const currentClient = await getClientFromSql(tx, input.client.clientId, "share");
      if (!sameAuthenticatedClient(currentClient, input.client)) {
        return { ok: false as const, oauthError: "invalid_client" as const, status: 401, scheme: "Basic" as const, error: "客户端认证失败" };
      }
      const lookupRows = await tx`
        SELECT "sessionId", "familyId", "userId", "clientId", "tenant", "state"
        FROM "oidcRefreshTokens"
        WHERE "tokenHash" = ${tokenHash}
      ` as { sessionId: string; familyId: string; userId: string; clientId: string; tenant: TenantId; state: "active" | "consumed" | "revoked" }[];
      const lookup = lookupRows[0];
      if (!lookup || lookup.clientId !== currentClient.clientId) return { ok: false as const, error: "刷新令牌无效" };
      if (!currentClient.allowedTenants.includes(lookup.tenant)) return { ok: false as const, error: "当前客户端不允许该站点" };

      await lockSessionGraph(tx, lookup.sessionId);

      const currentRows = await tx`
        SELECT "state", "invalidated", "sessionId", "scope", "audience" FROM "oidcRefreshTokens" WHERE "tokenHash" = ${tokenHash}
      ` as { state: "active" | "consumed" | "revoked"; invalidated: boolean; sessionId: string; scope: string; audience: OidcTokenAudience }[];
      const current = currentRows[0];
      if (!current) return { ok: false as const, error: "刷新令牌无效" };
      if (current.invalidated) {
        return { ok: false as const, error: "客户端安全配置已更新，请重新登录授权" };
      }
      if (current.state !== "active") {
        precheckMutated = true;
        await tx`UPDATE "sessions" SET "revoked" = true WHERE "id" = ${current.sessionId}`;
        await tx`UPDATE "oidcRefreshTokens" SET "state" = 'revoked' WHERE "sessionId" = ${current.sessionId}`;
        return { ok: false as const, error: "刷新令牌已被使用，相关会话已撤销" };
      }
      if (
        !currentClient.allowedAudiences.includes(current.audience) ||
        current.scope.split(" ").some(s => !currentClient.allowedScopes.includes(s))
      ) {
        return { ok: false as const, error: "客户端权限配置已变更，刷新令牌已失效" };
      }
      return { ok: true as const, sessionId: lookup.sessionId, tenant: lookup.tenant };
    }).catch(err => {
      if (!precheckMutated && !(err instanceof OidcError)) throw markRefreshUnconsumed(err);
      throw err;
    });
    if (!precheck.ok) {
      throw new OidcError(precheck.oauthError ?? "invalid_grant", precheck.error, precheck.status ?? 400, precheck.scheme);
    }

    if (precheck.tenant !== "coda") {
      try {
        await identity.authenticateStoredSession(precheck.sessionId);
      } catch (cause) {
        let upstreamMutated = false;
        const upstreamCheck = await sql.begin(async tx => {
          await getClientFromSql(tx, input.client.clientId, "share");
          await lockSessionGraph(tx, precheck.sessionId);
          const rows = await tx`
            SELECT "state", "invalidated" FROM "oidcRefreshTokens" WHERE "tokenHash" = ${tokenHash}
          ` as { state: string; invalidated: boolean }[];
          if (!rows[0]) return "missing" as const;
          if (rows[0].invalidated) return "invalidated" as const;
          if (rows[0].state !== "active") {
            upstreamMutated = true;
            await tx`UPDATE "sessions" SET "revoked" = true WHERE "id" = ${precheck.sessionId}`;
            await tx`UPDATE "oidcRefreshTokens" SET "state" = 'revoked' WHERE "sessionId" = ${precheck.sessionId}`;
            return "reused" as const;
          }
          return "none" as const;
        }).catch(checkErr => {
          if (!upstreamMutated && !(checkErr instanceof OidcError)) throw markRefreshUnconsumed(checkErr);
          throw checkErr;
        });
        if (upstreamCheck === "missing") {
          throw new OidcError("invalid_grant", "刷新令牌无效");
        }
        if (upstreamCheck === "invalidated") {
          throw new OidcError("invalid_grant", "客户端安全配置已更新，请重新登录授权");
        }
        if (upstreamCheck === "reused") {
          throw new OidcError("invalid_grant", "刷新令牌已被使用，相关会话已撤销");
        }
        const status = (cause as { status?: number })?.status ?? 500;
        if (status !== 401 && status !== 403) throw markRefreshUnconsumed(cause);
        throw new OidcError("invalid_grant", "上游登录会话已失效");
      }
    }

    let rotationMutated = false;
    const result = await sql.begin(async tx => {
      const currentClient = await getClientFromSql(tx, input.client.clientId, "share");
      if (!sameAuthenticatedClient(currentClient, input.client)) {
        return { ok: false as const, oauthError: "invalid_client" as const, status: 401, scheme: "Basic" as const, error: "客户端认证失败" };
      }
      const lookupRows = await tx`
        SELECT "sessionId", "familyId", "userId"
        FROM "oidcRefreshTokens"
        WHERE "tokenHash" = ${tokenHash}
      ` as { sessionId: string; familyId: string; userId: string }[];
      const lookup = lookupRows[0];
      if (!lookup) return { ok: false as const, error: "刷新令牌无效" };

      await lockSessionGraph(tx, lookup.sessionId);
      const sessionRows = await tx`
        SELECT s."revoked", s."expiresAt", s."tenant", s."sealed",
               u."status", u."tenant" AS "userTenant", u."authVersion"
        FROM "sessions" s JOIN "users" u ON u."id" = s."userId"
        WHERE s."id" = ${lookup.sessionId} AND s."userId" = ${lookup.userId}::uuid
      ` as {
        revoked: boolean;
        expiresAt: Date;
        tenant: TenantId;
        sealed: string;
        status: string;
        userTenant: TenantId;
        authVersion: string;
      }[];

      const rows = await tx`
        SELECT "tokenHash", "familyId", "clientId", "userId", "sessionId", "tenant", "scope", "audience",
               "state", "invalidated", "idleExpiresAt", "absoluteExpiresAt"
        FROM "oidcRefreshTokens"
        WHERE "tokenHash" = ${tokenHash}
      ` as {
        tokenHash: string; familyId: string; clientId: string; userId: string; sessionId: string; tenant: TenantId;
        scope: string; audience: OidcTokenAudience; state: "active" | "consumed" | "revoked";
        invalidated: boolean; idleExpiresAt: Date; absoluteExpiresAt: Date;
      }[];
      const row = rows[0];
      if (!row || row.clientId !== currentClient.clientId) return { ok: false as const, error: "刷新令牌无效" };
      if (!currentClient.allowedTenants.includes(row.tenant)) return { ok: false as const, error: "当前客户端不允许该站点" };
      if (row.invalidated) {
        return { ok: false as const, error: "客户端安全配置已更新，请重新登录授权" };
      }
      if (row.state !== "active") {
        rotationMutated = true;
        await tx`UPDATE "sessions" SET "revoked" = true WHERE "id" = ${row.sessionId}`;
        await tx`UPDATE "oidcRefreshTokens" SET "state" = 'revoked' WHERE "sessionId" = ${row.sessionId}`;
        return { ok: false as const, error: "刷新令牌已被使用，相关会话已撤销" };
      }
      const now = Date.now();
      if (row.idleExpiresAt.getTime() <= now || row.absoluteExpiresAt.getTime() <= now) {
        rotationMutated = true;
        await tx`UPDATE "oidcRefreshTokens" SET "state" = 'revoked' WHERE "tokenHash" = ${tokenHash}`;
        return { ok: false as const, error: "刷新令牌已过期" };
      }
      const session = sessionRows[0];
      const sessionExpiredForTenant = row.tenant !== "coda" && (session?.expiresAt.getTime() ?? 0) <= now;
      let codaAuthValid = true;
      if (session && row.tenant === "coda") {
        try {
          const unsealed = database.unseal<{ credentials?: { accessToken?: string } }>(
            session.sealed,
            `session:${row.sessionId}:${row.userId}:coda`,
          );
          codaAuthValid = unsealed.credentials?.accessToken === `coda:${row.userId}:${session.authVersion}`;
        } catch {
          codaAuthValid = false;
        }
      }
      if (
        !session ||
        session.revoked ||
        session.status !== "active" ||
        session.tenant !== row.tenant ||
        session.userTenant !== row.tenant ||
        sessionExpiredForTenant ||
        !codaAuthValid
      ) {
        rotationMutated = true;
        await tx`UPDATE "oidcRefreshTokens" SET "state" = 'revoked' WHERE "familyId" = ${row.familyId}::uuid`;
        return { ok: false as const, error: "登录会话已失效" };
      }
      const audience = input.audience ? resolveAudience(currentClient, input.audience) : row.audience;
      if (!currentClient.allowedAudiences.includes(audience)) {
        return { ok: false as const, error: "刷新请求的目标资源未被客户端允许" };
      }
      const originalGranted = new Set(row.scope.split(" "));
      const reqAudScope = audienceScope(audience);
      if (reqAudScope && !originalGranted.has(reqAudScope)) {
        return { ok: false as const, error: "刷新请求的目标资源超出原授权范围" };
      }
      let nextStoredScope = row.scope;
      if (input.scope !== undefined) {
        const normalized = normalizeScope(currentClient, input.scope, audience);
        if (normalized.split(" ").some(item => !originalGranted.has(item))) {
          return { ok: false as const, error: "刷新请求的权限超出原授权范围" };
        }
        nextStoredScope = normalized;
      } else if (nextStoredScope.split(" ").some(item => !currentClient.allowedScopes.includes(item))) {
        return { ok: false as const, error: "客户端权限配置已变更，刷新令牌已失效" };
      }
      rotationMutated = true;
      await tx`UPDATE "oidcRefreshTokens" SET "state" = 'consumed' WHERE "tokenHash" = ${tokenHash}`;
      const nextToken = createOidcRandom();
      const idle = new Date(Math.min(
        row.absoluteExpiresAt.getTime(),
        row.tenant === "coda" ? now + 30 * 24 * 3600 * 1000 : Math.min(row.idleExpiresAt.getTime(), session.expiresAt.getTime()),
      ));
      await tx`
        INSERT INTO "oidcRefreshTokens" (
          "tokenHash", "familyId", "clientId", "userId", "sessionId", "tenant", "scope", "audience",
          "state", "invalidated", "idleExpiresAt", "absoluteExpiresAt"
        ) VALUES (
          ${oidcTokenHash(nextToken)}, ${row.familyId}::uuid, ${row.clientId}, ${row.userId}::uuid, ${row.sessionId},
          ${row.tenant}, ${nextStoredScope}, ${audience}, 'active', false, ${idle}, ${row.absoluteExpiresAt}
        )
      `;
      return { ok: true as const, row, scope: nextStoredScope, audience, nextToken };
    }).catch(err => {
      if (!rotationMutated && !(err instanceof OidcError)) throw markRefreshUnconsumed(err);
      throw err;
    });
    if (!result.ok) {
      throw new OidcError(result.oauthError ?? "invalid_grant", result.error, result.status ?? 400, result.scheme);
    }
    const tokens = await signTokens({
      clientId: result.row.clientId,
      userId: result.row.userId,
      sessionId: result.row.sessionId,
      tenant: result.row.tenant,
      scope: result.scope,
      audience: result.audience,
      familyId: result.row.familyId,
      includeIdToken: false,
    });
    return {
      access_token: tokens.accessToken,
      token_type: "Bearer" as const,
      expires_in: tokens.expiresIn,
      scope: tokens.effectiveAccessScope,
      refresh_token: result.nextToken,
    };
  }


  async function introspect(callerClient: OidcClientRecord, token: string) {
    if (callerClient.clientType !== "confidential" || callerClient.clientId !== "codaWorkbench") {
      throw new OidcError("unauthorized_client", "当前客户端无权调用 introspect", 403);
    }
    try {
      const claims = await verifyAccessToken(token, callerClient.defaultAudience, { requireScope: "coda.workbench" });
      if (!callerClient.allowedTenants.includes(claims.tenant)) return { active: false };
      const user = await userClaims(claims.sub);
      return {
        active: true,
        sub: claims.sub,
        sid: claims.sid,
        tenant: claims.tenant,
        aud: claims.aud,
        client_id: claims.azp,
        scope: claims.scope,
        exp: claims.exp,
        iat: claims.iat,
        jti: claims.jti,
        username: user.username,
        displayName: user.displayName,
      };
    } catch (error) {
      if (error instanceof OidcError && (error.status === 400 || error.status === 401 || error.status === 403)) {
        return { active: false };
      }
      throw error;
    }
  }

  async function revokeRefreshToken(client: OidcClientRecord, token: string) {
    if (!tokenFormatRegex.test(token)) return;
    const tokenHash = oidcTokenHash(token);
    await sql.begin(async tx => {
      const currentClient = await getClientFromSql(tx, client.clientId, "share");
      if (!sameAuthenticatedClient(currentClient, client)) {
        throw new OidcError("invalid_client", "客户端认证失败", 401, "Basic");
      }
      const lookupRows = await tx`
        SELECT "sessionId", "familyId", "clientId" FROM "oidcRefreshTokens" WHERE "tokenHash" = ${tokenHash}
      ` as { sessionId: string; familyId: string; clientId: string }[];
      const lookup = lookupRows[0];
      if (!lookup || lookup.clientId !== currentClient.clientId) return;
      await lockSessionGraph(tx, lookup.sessionId);
      const currentRows = await tx`
        SELECT "sessionId", "clientId", "invalidated"
        FROM "oidcRefreshTokens"
        WHERE "tokenHash" = ${tokenHash}
      ` as { sessionId: string; clientId: string; invalidated: boolean }[];
      const current = currentRows[0];
      if (!current || current.invalidated || current.clientId !== currentClient.clientId || current.sessionId !== lookup.sessionId) return;
      await tx`UPDATE "oidcRefreshTokens" SET "state" = 'revoked' WHERE "familyId" = ${lookup.familyId}::uuid`;
      const remainingActive = await tx`
        SELECT 1 FROM "oidcRefreshTokens"
        WHERE "sessionId" = ${lookup.sessionId} AND "state" = 'active' AND "invalidated" = false
        LIMIT 1
      ` as { "?column?"?: number }[];
      if (remainingActive.length === 0) {
        await tx`UPDATE "sessions" SET "revoked" = true WHERE "id" = ${lookup.sessionId}`;
      }
    });
  }

  async function revokeSession(sessionId: string) {
    await sql.begin(async tx => {
      await lockSessionGraph(tx, sessionId);
      await tx`UPDATE "sessions" SET "revoked" = true WHERE "id" = ${sessionId}`;
      await tx`UPDATE "oidcRefreshTokens" SET "state" = 'revoked' WHERE "sessionId" = ${sessionId}`;
    });
  }

  async function userInfo(token: string) {
    const claims = await verifyAccessToken(token, "oidcUserinfo", { requireScope: "openid" });
    const scopes = claims.scope.split(" ");
    const user = await userClaims(claims.sub);
    if ((claims.azp === "newApiSiteA" || claims.azp === "newApiSiteB") && (claims.tenant !== "coda" || user.tenant !== "coda")) {
      throw new OidcError("access_denied", "站点 OIDC 登录仅限 Coda Bot 账号", 403, "Bearer");
    }
    return {
      sub: user.id,
      tenant: user.tenant,
      preferred_username: user.username,
      name: user.displayName,
      ...(scopes.includes("email") && user.email ? { email: user.email, email_verified: user.emailVerified } : {}),
    };
  }

  async function verifyIdTokenHint(idTokenHint: string, expectedClientId?: string): Promise<OidcIdTokenClaims | undefined> {
    const keys = await keysForToken(idTokenHint);
    const clientRows = await sql`SELECT "clientId" FROM "oidcClients" WHERE "enabled" = true` as { clientId: string }[];
    const candidates = expectedClientId ? [expectedClientId] : clientRows.map(row => row.clientId);
    for (const aud of candidates) {
      try {
        return verifyEs256Jwt({ token: idTokenHint, keys, issuer, audience: aud, expectedTyp: "JWT", ignoreExpiration: true });
      } catch { /* try next */ }
    }
    return undefined;
  }

  function createLogoutTicket(clientId: string, postLogoutRedirectUri: string, state?: string): string {
    return database.seal(
      { clientId, postLogoutRedirectUri, ...(state ? { state } : {}), expiresAtMs: Date.now() + 5 * 60 * 1000 },
      "oidcLogoutTicket",
    );
  }

  async function verifyLogoutTicket(ticket: string): Promise<string | undefined> {
    try {
      const payload = database.unseal<{
        clientId: string;
        postLogoutRedirectUri: string;
        state?: string;
        expiresAtMs: number;
      }>(ticket, "oidcLogoutTicket");
      if (payload.expiresAtMs <= Date.now()) return undefined;
      const client = await getClient(payload.clientId);
      if (!client || !matchPostLogoutRedirectUri(client, payload.postLogoutRedirectUri)) {
        return undefined;
      }
      const parsed = new URL(payload.postLogoutRedirectUri);
      if (payload.state) parsed.searchParams.set("state", payload.state);
      return parsed.toString();
    } catch {
      return undefined;
    }
  }

  async function cleanup() {
    await sql`
      DELETE FROM "oidcAuthCodes"
      WHERE ("consumed" = false AND "expiresAt" < now() - interval '1 day')
         OR "createdAt" < now() - interval '91 days'
    `;
    await sql`DELETE FROM "oidcRefreshTokens" WHERE "absoluteExpiresAt" < now() - interval '1 day'`;
    await sql`DELETE FROM "loginFlows" WHERE "expiresAt" < now()`;
    await sql`DELETE FROM "emailCodes" WHERE "expiresAt" < now() - interval '1 day'`;
    await sql`
      DELETE FROM "sessions" s
      WHERE s."expiresAt" < now() - interval '1 day'
        AND NOT EXISTS (
          SELECT 1 FROM "oidcRefreshTokens" rt
          WHERE rt."sessionId" = s."id"
            AND rt."state" = 'active'
            AND rt."invalidated" = false
            AND rt."idleExpiresAt" > now()
            AND rt."absoluteExpiresAt" > now()
        )
    `;
  }

  return {
    issuer,
    getClient,
    matchRedirectUri,
    matchPostLogoutRedirectUri,
    authenticateClient,
    validateAuthorizeRequest,
    createReauthTicket,
    hasConsent,
    grantConsent,
    verifySessionFreshness,
    issueAuthorizationCode,
    exchangeAuthorizationCode,
    rotateRefreshToken,
    verifyAccessToken,
    introspect,
    revokeRefreshToken,
    revokeSession,
    userInfo,
    verifyIdTokenHint,
    createLogoutTicket,
    verifyLogoutTicket,
    cleanup,
  };
}

export type SsoOidc = ReturnType<typeof createSsoOidc>;
