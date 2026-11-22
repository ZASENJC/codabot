import { z } from "zod";
import { oidcAccessTokenClaimsSchema, oidcIdTokenClaimsSchema } from "@coda/identity/oidc";
import type { SiteEntitlement, TenantId } from "@coda/identity/types";

export const clientId = "codaDesktop";
export const pendingTtlMs = 5 * 60 * 1000;
export const jwksTtlMs = 60 * 1000;
export const accessRefreshWindowMs = 30 * 1000;
export const serviceUnavailableMessage = "服务暂时不可用，请稍后再试";

export const tenantSchema = z.enum(["coda", "siteA", "siteB"]);
export const refreshTokenValueSchema = z.string().regex(/^[A-Za-z0-9_-]{43,256}$/);

export const idClaimsSchema = oidcIdTokenClaimsSchema.extend({
  sub: z.uuid(),
  azp: z.literal(clientId),
});

export const gatewayAccessClaimsSchema = oidcAccessTokenClaimsSchema.extend({
  sub: z.uuid(),
  aud: z.literal("codaGateway"),
  azp: z.literal(clientId),
});

export const workbenchAccessClaimsSchema = oidcAccessTokenClaimsSchema.extend({
  sub: z.uuid(),
  aud: z.literal("codaWorkbench"),
  azp: z.literal(clientId),
});

export const gatewayAccessEntrySchema = z.strictObject({
  token: z.string().min(1).max(16384),
  claims: gatewayAccessClaimsSchema,
  expiresAt: z.number().int().positive(),
});

export const workbenchAccessEntrySchema = z.strictObject({
  token: z.string().min(1).max(16384),
  claims: workbenchAccessClaimsSchema,
  expiresAt: z.number().int().positive(),
});

export const storedAccountSchema = z.strictObject({
  issuer: z.string().min(1).max(512),
  clientId: z.literal(clientId),
  userId: z.uuid(),
  tenant: tenantSchema,
  sid: z.string().min(1).max(256),
  idToken: z.string().min(1).max(16384),
  idClaims: idClaimsSchema,
  nonce: z.string().min(1).max(256),
  accessTokens: z.strictObject({
    codaGateway: gatewayAccessEntrySchema.optional(),
    codaWorkbench: workbenchAccessEntrySchema.optional(),
  }),
  refreshToken: refreshTokenValueSchema.optional(),
  revocationToken: refreshTokenValueSchema.optional(),
});

export const pendingRevocationSchema = z.strictObject({
  issuer: z.string().min(1).max(512),
  userId: z.uuid().optional(),
  tenant: tenantSchema.optional(),
  sid: z.string().min(1).max(256).optional(),
  token: refreshTokenValueSchema,
});

// 账号记录的结构版本；改动 storedAccountSchema 等结构时递增，并在 account.ts 的 accountStateSteps 补转换。
export const accountStateVersion = 1;

export const stateSchema = z.strictObject({
  version: z.literal(accountStateVersion).optional(),
  account: storedAccountSchema.optional(),
  pendingRevocations: z.array(pendingRevocationSchema).optional(),
  uncertainExchanges: z.array(z.string().min(1).max(128)).optional(),
});

export const profileSchema = z.strictObject({
  issuer: z.string().min(1).max(2048),
  subject: z.uuid(),
  username: z.string().min(1).max(256),
  displayName: z.string().min(1).max(256),
});

export const credentialsSchema = z.strictObject({
  accessToken: z.string().min(1).max(16384),
  expiresAt: z.number().int().positive(),
  sessionId: z.string().min(1).max(256).optional(),
});

export const sessionSchema = z.strictObject({
  userId: z.uuid(),
  tenant: tenantSchema,
  profile: profileSchema,
  credentials: credentialsSchema,
  expiresAt: z.number().int().positive(),
});

export const siteOptionsSchema = z.object({
  passwordLogin: z.boolean().optional(),
  registration: z.boolean().optional(),
  emailVerification: z.boolean().optional(),
  turnstileSiteKey: z.string().min(1).max(256).optional(),
  federatedLogin: z.boolean().optional(),
}).nullable().optional();

export const siteEntrySchema = z.object({
  id: tenantSchema,
  label: z.string().min(1).max(128),
  available: z.boolean(),
  options: siteOptionsSchema,
});

export const priceRatesSchema = z.object({
  input: z.number(),
  output: z.number(),
  cacheRead: z.number().optional(),
  cacheWrite: z.number().optional(),
  cacheWrite1h: z.number().optional(),
});

// 单价为 货币/百万 Token（或 货币/次），未乘分组倍率；上游原始倍率不是价格，不进入桌面端。未知字段按 zod 默认丢弃。
export const sitePricingSchema = z.object({
  quotaType: z.union([z.literal(0), z.literal(1)]),
  tokenPrices: priceRatesSchema.extend({ longContext: priceRatesSchema.optional(), timeBased: z.boolean().optional() }).optional(),
  callPrice: z.number().optional(),
  // 视频任务按时长、次数、分辨率计价的单价档（货币，未乘分组倍率）。
  usagePrices: z.array(z.object({
    tier: z.string().max(64),
    resolution: z.string().max(32).optional(),
    base: z.number().optional(),
    perSecond: z.number().optional(),
    perRequest: z.number().optional(),
  })).max(64).optional(),
  groupRatio: z.number().optional(),
  // 分组打折时 SSO 带上折扣前倍率，模型列表行内划线显示。
  originalGroupRatio: z.number().optional(),
  currency: z.string().max(32).optional(),
});

// SSO 会为站点模型追加桌面端不使用的字段（如 groupRatios），按 zod 默认丢弃，避免整份模型列表被判为无效。
export const siteModelMetadataSchema = z.object({
  category: z.string().max(128).optional(),
  categoryOrder: z.number().optional(),
  group: z.string().max(128).optional(),
  groups: z.array(z.string().max(128)).max(64).optional(),
  vendor: z.string().max(128).optional(),
  pricing: sitePricingSchema.optional(),
  modelSpec: z.unknown().optional(),
  supportedProtocols: z.array(z.enum(["openai-completions", "openai-responses"])).max(4).optional(),
  preferredProtocol: z.enum(["openai-completions", "openai-responses"]).optional(),
  // 站点分组条目对应的真实模型 ID，只用于按官方目录补档位与上下文；路由由网关按实时权益决定。
  upstreamModelId: z.string().min(1).max(256).optional(),
});

export const siteEntitlementSchema: z.ZodType<SiteEntitlement> = z.strictObject({
  status: z.enum(["active", "expired", "disabled"]),
  plan: z.strictObject({
    code: z.string().min(1).max(128),
    name: z.string().min(1).max(256),
  }),
  modelIds: z.array(z.string().min(1).max(256)).max(8192),
  modelMetadata: z.record(z.string(), siteModelMetadataSchema).optional(),
  quota: z
    .strictObject({
      unit: z.string().min(1).max(64),
      remaining: z.string().min(1).max(128),
      resetAt: z.number().int().nullable(),
    })
    .nullable(),
  manageUrl: z.string().max(2048),
  rechargeUrl: z.string().max(2048),
});

export type DesktopStoredSession = z.infer<typeof sessionSchema> & {
  viaAccountVaultProxy?: boolean;
  gatewayProxyBaseUrl?: string;
  accountEpoch?: number;
};
export type DesktopAccountUser = {
  id: string;
  username: string;
  displayName: string;
  tenant: TenantId;
  email?: string;
};
export type DesktopSiteEntry = z.infer<typeof siteEntrySchema>;

export type StoredAccount = z.infer<typeof storedAccountSchema>;
export type AccountState = z.infer<typeof stateSchema>;
