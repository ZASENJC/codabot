import type { createSafeOutboundFetch } from "@coda/identity/oidc";
import type { IdentitySession, SiteEntitlement, TenantId } from "@coda/identity/types";

// 音乐伙伴与音乐运行时需要的身份能力；宿主后端按结构实现。
export interface MusicIdentity {
  ssoOrigin: string;
  fetchRequest: ReturnType<typeof createSafeOutboundFetch>;
  sessionTenant(session: Pick<IdentitySession, "profile">): TenantId;
  authenticateStoredSession(id: string, options?: { requireIntrospect?: boolean }): Promise<IdentitySession>;
  entitlement(session: IdentitySession): Promise<SiteEntitlement>;
}
