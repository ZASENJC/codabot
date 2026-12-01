import type { SQL } from "bun";
import type { OidcAccessTokenClaims, OidcTokenAudience } from "@coda/identity/oidc";
import type { PartnerSigner } from "@coda/identity/partnerSignature";
import type { IdentitySession, SiteEntitlement, SiteGroupHeaderName, SiteId, TenantId } from "@coda/identity/types";
import type { ModelPriceRecord, PriceSnapshot, PublicUsageView, RequestedMedia, SettleRequestInput, UsageRecord, UsageTelemetry } from "@coda/billing";

// 网关只通过这份接口使用 SSO 的数据库、身份、令牌与积分账本；网关进程启动时用 @coda/sso-data 按结构组装，类型检查保证两边一致。

export type GatewaySession = IdentitySession & { tenant: TenantId };

export interface GatewayDatabase {
  sql: SQL;
  seal(value: unknown, aad: string): string;
  unseal<T>(payload: string, aad: string): T;
}

export interface GatewaySites {
  // partnerSigner：站点伙伴客户端，网关用它签名派发 `pts_` 会话的请求（见 siteAuth）。
  sites: readonly { id: SiteId; origin: string; partnerSigner?: PartnerSigner }[];
}

export interface GatewayIdentity {
  authenticateAccessSession(claims: OidcAccessTokenClaims): Promise<GatewaySession>;
  authorizeSiteAccess(claims: OidcAccessTokenClaims): Promise<{
    session: GatewaySession;
    entitlement: SiteEntitlement;
    policyRevisions?: Map<string, string>;
    groupHeaders?: readonly SiteGroupHeaderName[];
  }>;
  entitlement(session: IdentitySession & { tenant?: TenantId }): Promise<SiteEntitlement>;
  resolveSiteApiKey?(session: IdentitySession & { tenant?: TenantId }, input: { modelId: string; group?: string }): Promise<string>;
}

export interface GatewayOidc {
  verifyAccessToken(token: string, audience: OidcTokenAudience, options?: { requireScope?: string; liveCheck?: boolean }): Promise<OidcAccessTokenClaims>;
}

export type HoldRequestInput = {
  userId: string;
  tenant: TenantId;
  requestId: string;
  requestHash: string;
  modelId: string;
  mediaType: "text" | "image" | "video" | "audio" | "music";
  allowedBillingModes?: ("tokens" | "perCall" | "perSecond")[];
  estimatedInputTokens?: number;
  maxTokens?: number;
  durationSeconds?: number;
  count?: number;
  specification?: { size?: string; quality?: string; resolution?: string };
  requested?: RequestedMedia;
  telemetry?: UsageTelemetry;
};

export type HoldRequestResult =
  | { duplicate: true; usage: UsageRecord }
  | { duplicate: false; usageId: string; heldPoints: bigint; effectiveMaxTokens: number; priceSnapshot: PriceSnapshot | null };

export interface GatewayBilling {
  getModelPrice(modelId: string): Promise<ModelPriceRecord | undefined>;
  getUsageByRequest(userId: string, requestId: string): Promise<UsageRecord | undefined>;
  getUsageById(userId: string, usageId: string): Promise<UsageRecord | undefined>;
  viewUsage(usage: UsageRecord): PublicUsageView;
  holdForRequest(input: HoldRequestInput): Promise<HoldRequestResult>;
  rejectUnstartedRequest(input: Pick<HoldRequestInput, "userId" | "tenant" | "requestId" | "requestHash" | "modelId" | "mediaType">): Promise<{ duplicate: boolean; usage: UsageRecord }>;
  settleRequest(input: SettleRequestInput): Promise<UsageRecord | undefined>;
  prepareDispatch(input: {
    userId: string;
    usageId: string;
    channelId: string | null;
    sealedTask: string;
    nextCheckAt: Date;
    channelSnapshot?: {
      modelId: string;
      baseUrl: string;
      billingGroupId: string;
      sourceChannelId?: string;
      upstreamGroupId: string;
      credentialRevision: string;
      bindingRevision: string;
      policyRevision?: string;
      sealedApiKey: string;
    };
  }): Promise<void>;
  bindTaskUpstream(input: {
    userId: string;
    usageId: string;
    channelId: string | null;
    sealedTask: string;
    nextCheckAt?: Date | null;
    reconcileReason?: string | null;
    telemetry?: UsageTelemetry;
  }): Promise<boolean>;
  setReconciliation(input: { userId: string; usageId: string; reason: string | null; nextCheckAt: Date | null; reconcileVersion?: string }): Promise<void>;
  renewTaskCredential(input: {
    userId: string;
    usageId: string;
    tenant: TenantId;
    sealedTask: string;
    previousSealedTask: string;
    reconcileVersion: string;
  }): Promise<string | undefined>;
  dueForReconciliation(limit?: number): Promise<UsageRecord[]>;
}

// 鉴权前后的限流回调：限流器与配额由宿主持有。
export interface GatewayRateLimit {
  beforeAuth(ip: string): void;
  authFailed(ip: string): void;
  authenticated(sub: string): void;
}

import type { MusicSourceStorage } from "./musicSourceStorage";

export interface GatewayHost {
  database: GatewayDatabase;
  sites: GatewaySites;
  identity: GatewayIdentity;
  oidc: GatewayOidc;
  billing: GatewayBilling;
  rateLimit: GatewayRateLimit;
  env?: NodeJS.ProcessEnv;
  musicSourceStorage?: MusicSourceStorage | null;
}
