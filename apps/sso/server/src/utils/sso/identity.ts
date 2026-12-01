import { createIdentityService, identityTokenHash } from "@coda/identity/service";
import type {
  FederatedLoginCallback,
  FederatedLoginRequest,
  IdentityCredentials,
  IdentityLoginInput,
  IdentityProfile,
  IdentityRegistrationInput,
  IdentitySession,
  SiteId,
  TenantId,
} from "@coda/identity/types";
import { createSessionAccess } from "@coda/sso-data/identity";
import type { SsoDatabase } from "@/utils/sso/database";
import type { SsoSites } from "@coda/sso-data/sites";
import type { CodaIdentityProvider } from "@/utils/sso/codaProvider";

// 会话核验与权益来自 @coda/sso-data（网关进程共用）；注册、登录、两步验证与退出只在 SSO 进程。
export function createSsoIdentity({
  database,
  sites,
  codaProvider,
  musicDirectSourceEnabled = false,
}: {
  database: SsoDatabase;
  sites: SsoSites;
  codaProvider: CodaIdentityProvider;
  musicDirectSourceEnabled?: boolean;
}) {
  const access = createSessionAccess({ database, sites, codaIssuer: codaProvider.issuer, musicDirectSourceEnabled });
  const { store, resolveTenantByIssuer } = access;
  const codaService = createIdentityService({ provider: codaProvider, store, sessionTtlSeconds: 7 * 24 * 3600 });

  function resolveProvider(tenant: TenantId) {
    if (tenant === "coda") return { issuer: codaProvider.issuer, provider: codaProvider, service: codaService };
    const found = sites.sites.find(site => site.id === tenant);
    if (!found) throw Object.assign(new Error("站点不存在"), { status: 400 });
    return { issuer: found.origin, provider: found.identityProvider, service: access.siteServiceByIssuer(found.origin) };
  }

  async function authenticateStoredSession(id: string): Promise<IdentitySession & { tenant: TenantId }> {
    const session = await store.getSession(id);
    if (!session) {
      throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
    }
    const tenant = resolveTenantByIssuer(session.profile.issuer);
    if (tenant === "coda") {
      const profile = await codaProvider.profile(session.credentials);
      if (profile.issuer !== session.profile.issuer || profile.subject !== session.profile.subject) {
        throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
      }
      return { ...session, profile, tenant: "coda" };
    }
    return access.authenticateSiteSession(id, session.profile.issuer);
  }

  function authenticate(token: string) {
    return authenticateStoredSession(identityTokenHash(token));
  }

  async function logout(token: string) {
    const id = identityTokenHash(token);
    const session = await store.getSession(id);
    await store.deleteSession(id);
    if (!session) return { upstreamSignedOut: true };
    const tenant = resolveTenantByIssuer(session.profile.issuer);
    if (tenant === "coda") return { upstreamSignedOut: true };
    const site = sites.sites.find(item => item.id === tenant);
    if (!site) return { upstreamSignedOut: false };
    try {
      await site.identityProvider.logout(session.credentials);
      return { upstreamSignedOut: true };
    } catch {
      return { upstreamSignedOut: false };
    }
  }

  async function sessionUser(token: string): Promise<string | undefined> {
    const session = await store.getSession(identityTokenHash(token));
    return session?.userId;
  }

  async function storedSession(token: string) {
    return store.getSession(identityTokenHash(token));
  }

  function options(tenant: TenantId) {
    return resolveProvider(tenant).service.options();
  }

  function register(tenant: TenantId, input: IdentityRegistrationInput) {
    return resolveProvider(tenant).service.register(input);
  }

  function sendRegistrationCode(tenant: TenantId, input: { email: string; turnstileToken?: string }) {
    return resolveProvider(tenant).service.sendRegistrationCode(input);
  }

  async function login(tenant: TenantId, input: IdentityLoginInput) {
    const result = await resolveProvider(tenant).service.login(input);
    return { ...result, tenant };
  }

  function federatedAuthorizationUrl(tenant: TenantId, input: FederatedLoginRequest) {
    const { provider } = resolveProvider(tenant);
    if (!provider.federatedAuthorizationUrl) throw Object.assign(new Error("此账号类型不支持跳转登录"), { status: 400 });
    return provider.federatedAuthorizationUrl(input);
  }

  async function federatedLogin(tenant: TenantId, input: FederatedLoginCallback) {
    const result = await resolveProvider(tenant).service.federatedLogin(input);
    return { ...result, tenant };
  }

  async function verify(tenant: TenantId, token: string, input: { method: string; code: string }) {
    const result = await resolveProvider(tenant).service.verify(token, input);
    return { ...result, tenant };
  }

  return {
    store,
    options,
    register,
    sendRegistrationCode,
    login,
    federatedAuthorizationUrl,
    federatedLogin,
    verify,
    authenticate,
    authenticateStoredSession,
    authenticateAccessSession: access.authenticateAccessSession,
    logout,
    sessionUser,
    storedSession,
    entitlement: access.entitlement,
    authorizeSiteAccess: access.authorizeSiteAccess,
    resolveSiteApiKey: access.resolveSiteApiKey,
    resolveTenantByIssuer,
  };
}

export type SsoIdentity = ReturnType<typeof createSsoIdentity>;
export type SsoAuthenticatedSession = IdentitySession & { tenant: TenantId };
export type { IdentityCredentials, IdentityProfile, SiteId, TenantId };
