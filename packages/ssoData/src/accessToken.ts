import { readJwtKid, verifyEs256Jwt } from "@coda/identity/oidc";
import type { OidcAccessTokenClaims, OidcPublicJwk, OidcTokenAudience, TenantId } from "@coda/identity/oidc";
import type { SsoDatabase } from "./database";

export type OidcClientRecord = {
  clientId: string;
  name: string;
  clientType: "confidential" | "public";
  secretHash: string | null;
  redirectUris: string[];
  postLogoutRedirectUris: string[];
  allowedTenants: TenantId[];
  allowedScopes: string[];
  defaultAudience: OidcTokenAudience;
  allowedAudiences: OidcTokenAudience[];
  requireConsent: boolean;
  enabled: boolean;
};

export type OidcErrorCode =
  | "invalid_request"
  | "invalid_client"
  | "invalid_grant"
  | "unauthorized_client"
  | "unsupported_grant_type"
  | "unsupported_response_type"
  | "invalid_scope"
  | "access_denied"
  | "login_required"
  | "interaction_required"
  | "consent_required"
  | "invalid_token"
  | "insufficient_scope"
  | "server_error";

export class OidcError extends Error {
  readonly status: number;
  readonly oauthError: OidcErrorCode;
  readonly scheme?: "Bearer" | "Basic";
  constructor(oauthError: OidcErrorCode, description: string, status = 400, scheme?: "Bearer" | "Basic") {
    super(description);
    this.oauthError = oauthError;
    this.status = status;
    this.scheme = scheme;
  }
}

export function enforceClientPolicy(row: OidcClientRecord): OidcClientRecord {
  if (row.clientId === "codaWorkbench") {
    return {
      ...row,
      clientType: "confidential",
      allowedTenants: ["coda", "siteA", "siteB"],
      defaultAudience: "codaWorkbench",
      allowedAudiences: ["codaWorkbench", "codaGateway"],
      allowedScopes: Array.from(new Set([...row.allowedScopes, "openid", "profile", "email", "offline_access", "coda.workbench", "coda.gateway"])),
      requireConsent: false,
    };
  }
  if (row.clientId === "codaDesktop") {
    return {
      ...row,
      clientType: "public",
      secretHash: null,
      allowedTenants: ["coda", "siteA", "siteB"],
      defaultAudience: "codaGateway",
      allowedAudiences: ["codaGateway", "codaWorkbench"],
      allowedScopes: Array.from(new Set([...row.allowedScopes, "openid", "profile", "email", "offline_access", "coda.gateway", "coda.workbench"])),
      requireConsent: false,
    };
  }
  if (row.clientId === "newApiSiteA" || row.clientId === "newApiSiteB") {
    return {
      ...row,
      clientType: "confidential",
      allowedTenants: ["coda"],
      defaultAudience: "oidcUserinfo",
      allowedAudiences: ["oidcUserinfo"],
      allowedScopes: ["openid", "profile", "email"],
      requireConsent: true,
    };
  }
  return row;
}

// 令牌路径加锁顺序：客户端行 FOR SHARE → sessions → 授权码 → 刷新令牌；管理端修改客户端须先取得客户端行 FOR UPDATE（见 admin.ts save）。
// withSecret 为 false 时不读取 secretHash：访问令牌实时核验只需客户端策略，网关数据库角色没有该列的读取权限。
export async function getClientFromSql(sqlOrTx: SsoDatabase["sql"], clientId: string, lock?: "share", withSecret = true): Promise<OidcClientRecord | undefined> {
  if (!/^[A-Za-z0-9_.-]{1,128}$/.test(clientId)) return undefined;
  const rows = await (lock === "share"
    ? sqlOrTx`
        SELECT "clientId", "name", "clientType", "secretHash", "redirectUris", "postLogoutRedirectUris",
               "allowedTenants", "allowedScopes", "defaultAudience", "allowedAudiences", "requireConsent", "enabled"
        FROM "oidcClients"
        WHERE "clientId" = ${clientId}
        FOR SHARE
      `
    : withSecret
      ? sqlOrTx`
          SELECT "clientId", "name", "clientType", "secretHash", "redirectUris", "postLogoutRedirectUris",
                 "allowedTenants", "allowedScopes", "defaultAudience", "allowedAudiences", "requireConsent", "enabled"
          FROM "oidcClients"
          WHERE "clientId" = ${clientId}
        `
      : sqlOrTx`
          SELECT "clientId", "name", "clientType", NULL::text AS "secretHash", "redirectUris", "postLogoutRedirectUris",
                 "allowedTenants", "allowedScopes", "defaultAudience", "allowedAudiences", "requireConsent", "enabled"
          FROM "oidcClients"
          WHERE "clientId" = ${clientId}
        `) as OidcClientRecord[];
  const row = rows[0];
  return row?.enabled ? enforceClientPolicy(row) : undefined;
}

// 访问令牌核验：SSO 与网关进程各自创建，逐次实时核对客户端、会话、用户状态与刷新令牌族。
export function createAccessTokenVerifier({ database, issuer }: { database: SsoDatabase; issuer: string }) {
  const sql = database.sql;

  async function getClient(clientId: string): Promise<OidcClientRecord | undefined> {
    return getClientFromSql(sql, clientId);
  }

  // ACT: 签名材料进程内缓存 30 秒；密钥轮换须先发布新公钥、至少 60 秒后再启用（当前仓库没有调用方）；多实例时改为共享失效通知。
  const jwksCacheTtlMs = 30_000;
  const jwksRefreshCooldownMs = 5_000;
  let jwksCache: { keys: OidcPublicJwk[]; expiresAtMs: number; loadedAtMs: number } | undefined;
  let jwksLoading: Promise<OidcPublicJwk[]> | undefined;

  function loadVerificationKeys(force: boolean): Promise<OidcPublicJwk[]> {
    if (!force && jwksCache && jwksCache.expiresAtMs > Date.now()) return Promise.resolve(jwksCache.keys);
    if (jwksLoading) return jwksLoading;
    const loading = database.publicJwks().then(keys => {
      jwksCache = { keys, expiresAtMs: Date.now() + jwksCacheTtlMs, loadedAtMs: Date.now() };
      return keys;
    }).finally(() => {
      if (jwksLoading === loading) jwksLoading = undefined;
    });
    jwksLoading = loading;
    return loading;
  }

  // 只有令牌 kid 不在缓存中、且距上次加载超过冷却时间时才强制刷新，防止无效令牌放大数据库读取。
  async function keysForToken(token: string): Promise<OidcPublicJwk[]> {
    const keys = await loadVerificationKeys(false);
    const kid = readJwtKid(token);
    if (!kid || keys.some(key => key.kid === kid)) return keys;
    if (jwksCache && Date.now() - jwksCache.loadedAtMs < jwksRefreshCooldownMs) return keys;
    return loadVerificationKeys(true);
  }

  async function verifyAccessToken(token: string, audience: OidcTokenAudience, options: { requireScope?: string; liveCheck?: boolean } = {}) {
    const keys = await keysForToken(token);
    let claims: OidcAccessTokenClaims;
    try {
      claims = verifyEs256Jwt({ token, keys, issuer, audience, expectedTyp: "at+jwt" });
    } catch {
      throw new OidcError("invalid_token", "访问令牌无效或已过期", 401, "Bearer");
    }
    if (options.requireScope && !claims.scope.split(" ").includes(options.requireScope)) {
      throw new OidcError("insufficient_scope", "访问令牌权限不足", 403, "Bearer");
    }
    if (options.liveCheck !== false) {
      const familyId = claims.familyId ?? null;
      const [client, rows] = await Promise.all([
        getClientFromSql(sql, claims.azp, undefined, false),
        sql`
          SELECT s."revoked", s."expiresAt", s."tenant", s."sealed", s."userId",
                 u."status", u."tenant" AS "userTenant", u."authVersion",
                 (${familyId}::uuid IS NULL OR EXISTS (
                   SELECT 1 FROM "oidcRefreshTokens" rt
                   WHERE rt."familyId" = ${familyId}::uuid
                     AND rt."clientId" = ${claims.azp}
                     AND rt."userId" = s."userId"
                     AND rt."sessionId" = s."id"
                     AND rt."tenant" = ${claims.tenant}
                     AND rt."state" = 'active'
                     AND rt."invalidated" = false
                     AND rt."idleExpiresAt" > now()
                     AND rt."absoluteExpiresAt" > now()
                 )) AS "familyActive"
          FROM "sessions" s JOIN "users" u ON u."id" = s."userId"
          WHERE s."id" = ${claims.sid} AND s."userId" = ${claims.sub}::uuid
        ` as Promise<{
          revoked: boolean;
          expiresAt: Date;
          tenant: TenantId;
          sealed: string;
          userId: string;
          status: string;
          userTenant: TenantId;
          authVersion: string;
          familyActive: boolean;
        }[]>,
      ]);
      if (
        !client ||
        !client.allowedTenants.includes(claims.tenant) ||
        !client.allowedAudiences.includes(claims.aud) ||
        claims.scope.split(" ").some(scope => !client.allowedScopes.includes(scope))
      ) {
        throw new OidcError("invalid_token", "签发客户端或权限状态无效", 401, "Bearer");
      }
      const row = rows[0];
      const expiredForTenant = claims.tenant !== "coda" && (row?.expiresAt.getTime() ?? 0) <= Date.now();
      if (!row || row.revoked || row.status !== "active" || expiredForTenant ||
        row.tenant !== claims.tenant || row.userTenant !== claims.tenant) {
        throw new OidcError("invalid_token", "登录会话已失效", 401, "Bearer");
      }
      if (claims.tenant === "coda") {
        let payload: { credentials?: { accessToken?: string } };
        try {
          payload = database.unseal<{ credentials?: { accessToken?: string } }>(
            row.sealed,
            `session:${claims.sid}:${row.userId}:coda`,
          );
        } catch {
          throw new OidcError("invalid_token", "登录会话已失效", 401, "Bearer");
        }
        if (payload.credentials?.accessToken !== `coda:${row.userId}:${row.authVersion}`) {
          throw new OidcError("invalid_token", "登录会话已失效", 401, "Bearer");
        }
      }
      if (claims.scope.split(" ").includes("offline_access") && !claims.familyId) {
        throw new OidcError("invalid_token", "访问令牌缺少刷新会话绑定", 401, "Bearer");
      }
      if (claims.familyId && !row.familyActive) {
        throw new OidcError("invalid_token", "登录会话已失效", 401, "Bearer");
      }
    }
    return claims;
  }

  return { getClient, keysForToken, verifyAccessToken };
}

export type AccessTokenVerifier = ReturnType<typeof createAccessTokenVerifier>;
