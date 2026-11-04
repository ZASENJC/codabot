export const ssoAdminSections = [
  "users",
  "points",
  "packages",
  "models",
  "channels",
  "mail",
  "turnstile",
  "registration",
  "relay",
  "payment",
  "clients",
  "orders",
  "usage",
  "ledger",
  "audit",
  "payNotifications",
] as const;

export type SsoAdminSection = (typeof ssoAdminSections)[number];

export type SsoAdminTenantId = "coda" | "siteA" | "siteB";
export type SsoAdminClientId = "codaWorkbench" | "codaDesktop" | "newApiSiteA" | "newApiSiteB";
export type SsoAdminMediaType = "text" | "image" | "video" | "audio" | "music";
export type SsoAdminBillingMode = "tokens" | "perCall";

export type SsoAdminReadQuery = {
  limit?: number;
  offset?: number;
  userId?: string;
  orderId?: string;
  state?: string;
  tenant?: SsoAdminTenantId;
};

export type SsoAdminUserItem = {
  id: string;
  tenant: SsoAdminTenantId;
  subject: string;
  email: string | null;
  emailVerified: boolean;
  username: string;
  displayName: string;
  totpEnabled: boolean;
  role: "user" | "admin";
  status: "active" | "disabled";
  balance: string;
  createdAt: string;
  updatedAt: string;
};

export type SsoAdminPointsConfig = {
  pointsPerYuan: string;
  registerGift: string;
  expiryDays: number | null;
  expirySupported: boolean;
};

export type SsoAdminPackageItem = {
  id: string;
  name: string;
  amountCents: string;
  points: string;
  bonusPoints: string;
  totalPoints: string;
  enabled: boolean;
  sortOrder: number;
  createdAt: string;
  updatedAt: string;
};

export type SsoAdminPricingSyncStatus = "manual" | "synced" | "stale" | "unsupported" | "missing";

export type SsoAdminTokenPriceRates = {
  input: number;
  output: number;
  cacheRead?: number;
  cacheWrite?: number;
  cacheWrite1h?: number;
};

export type SsoAdminTokenRates = {
  base: SsoAdminTokenPriceRates;
  longContext?: SsoAdminTokenPriceRates;
  timeBased: boolean;
};

export type SsoAdminModelItem = {
  modelId: string;
  label: string;
  mediaType: SsoAdminMediaType;
  billingMode: SsoAdminBillingMode;
  inputPointsPer1m: string;
  outputPointsPer1m: string;
  pointsPerCall: string;
  defaultMaxTokens: number;
  enabled: boolean;
  hasEnabledChannel: boolean;
  specs: Record<string, unknown>;
  pricingSourceChannelId: string | null;
  pricingPointsPerUsd: string | null;
  pricingCategory: string | null;
  pricingGroup: string | null;
  pricingGroupRatio: number | null;
  pricingModelRatio: number | null;
  pricingCompletionRatio: number | null;
  pricingModelPrice: number | null;
  pricingInputPer1mText: string | null;
  pricingOutputPer1mText: string | null;
  pricingPerCallText: string | null;
  // 上游计费表达式与其还原的 美元/百万 Token 单价（未乘分组倍率）。
  pricingBillingExpr: string | null;
  pricingTokenRates: SsoAdminTokenRates | null;
  pricingSyncStatus: SsoAdminPricingSyncStatus;
  pricingSyncReason: string | null;
  pricingSyncedAt: string | null;
  updatedAt: string;
};

export type SsoAdminChannelItem = {
  id: string;
  name: string;
  baseUrl: string;
  apiKeyLast4: string;
  accessTokenLast4: string;
  models: string[];
  weight: number;
  priority: number;
  downloadOrigins: string[];
  enabled: boolean;
  createdAt: string;
  updatedAt: string;
};

export type SsoAdminCatalogGroup = {
  id: string;
  label: string;
  ratio?: number;
  categoryId?: string;
  category?: string;
  categoryOrder?: number;
  subscriptionOnly: boolean;
  autoRouting?: boolean;
  status?: "synced" | "unsupported";
  reason?: string | null;
};

export type SsoAdminCategoryGroupOption = {
  id: string;
  label: string;
  ratio: number;
  modelCount: number;
  conflicts: string[];
};

export type SsoAdminCategoryGroup = {
  categoryId: string;
  name: string;
  order?: number;
  selectedGroups: string[];
  invalidGroups: string[];
  conflictGroups: string[];
  modelCount: number;
  options: SsoAdminCategoryGroupOption[];
};

export type SsoAdminChannelCatalogModel = {
  modelId: string;
  label: string;
  mediaType: SsoAdminMediaType;
};

export type SsoAdminChannelCatalog = {
  channelId: string;
  baseUrl: string;
  userGroup: string;
  categories: { id: string; name: string; order?: number }[];
  categoryGroups: SsoAdminCategoryGroup[];
  unresolvedCount: number;
  groups: SsoAdminCatalogGroup[];
  models: SsoAdminChannelCatalogModel[];
};

export type SsoAdminPricingSyncSummary = {
  sourceChannelId: string | null;
  sourceChannelName: string | null;
  sourceChannelEnabled: boolean;
  sourceChannelHasToken: boolean;
  pointsPerUsd: string;
  categoryGroups: Record<string, string[]>;
  categoryGroupReports: SsoAdminCategoryGroup[];
  sourceRevision: string;
  syncStatus: "disabled" | "idle" | "syncing" | "succeeded" | "partial" | "failed" | "sourceInvalid";
  lastAttemptAt: string | null;
  lastSuccessAt: string | null;
  lastError: string | null;
  upstreamUserGroup: string | null;
  categories: { id: string; name: string; order?: number }[];
  groups: SsoAdminCatalogGroup[];
  counts: {
    listed: number;
    routable: number;
    unrouted: number;
  };
  updatedAt: string;
};

export type SsoAdminChannelSyncResult = {
  id: string;
  models: string[];
  boundCount: number;
};

export type SsoAdminMailConfig = {
  configured: boolean;
  provider: "resend";
  apiBaseUrl: string;
  from: string;
  apiKeyLast4: string;
};

export type SsoAdminTurnstileConfig = {
  enabled: boolean;
  siteKey: string;
  secretConfigured: boolean;
};

export type SsoAdminRegistrationConfig = {
  enabled: boolean;
};

export type SsoAdminPaymentConfig = {
  configured: boolean;
  enabled: boolean;
  gatewayOrigin: string;
  pid: string;
  keyLast4: string;
};

export type SsoAdminClientItem = {
  clientId: SsoAdminClientId;
  name: string;
  clientType: "confidential" | "public";
  secretConfigured: boolean;
  redirectUris: string[];
  postLogoutRedirectUris: string[];
  allowedTenants: SsoAdminTenantId[];
  allowedScopes: string[];
  defaultAudience: string;
  allowedAudiences: string[];
  requireConsent: boolean;
  enabled: boolean;
  createdAt: string;
  updatedAt: string;
};

export type SsoAdminOrderItem = {
  id: string;
  userId: string;
  packageId: string | null;
  amountCents: string;
  points: string;
  payType: string;
  state: string;
  channelTradeNo: string | null;
  gatewayOrigin: string | null;
  pid: string | null;
  expiresAt: string;
  paidAt: string | null;
  createdAt: string;
  updatedAt: string;
};

export type SsoAdminUsageItem = {
  id: string;
  userId: string;
  tenant: SsoAdminTenantId;
  requestId: string;
  modelId: string;
  mediaType: string;
  channelId: string | null;
  inputTokens: number;
  outputTokens: number;
  cachedTokens: number;
  cacheCreationTokens: number;
  pointsCharged: string;
  platformSubsidyPoints: string;
  state: string;
  reconcileReason: string | null;
  resolvable: boolean;
  resolveDecisions: ("release" | "charge")[];
  createdAt: string;
  updatedAt: string;
};

export type SsoAdminLedgerItem = {
  id: string;
  userId: string;
  type: string;
  delta: string;
  balanceAfter: string;
  referenceType: string;
  referenceId: string;
  note: string;
  createdAt: string;
};

export type SsoAdminAuditItem = {
  id: string;
  actorId: string;
  targetType: string;
  targetId: string;
  beforeSummary: Record<string, unknown> | null;
  afterSummary: Record<string, unknown> | null;
  ip: string;
  createdAt: string;
};

export type SsoAdminPayNotificationItem = {
  id: string;
  orderId: string;
  channelTradeNo: string | null;
  verified: boolean;
  outcome: string;
  summary: Record<string, unknown>;
  ip: string;
  createdAt: string;
};

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(`/api/sso${path}`, {
    ...init,
    credentials: "same-origin",
    headers: {
      Accept: "application/json",
      ...(init?.body ? { "Content-Type": "application/json" } : {}),
      ...(init?.headers ?? {}),
    },
  });
  const body = (await response.json().catch(() => null)) as { code?: number; data?: T; message?: string } | null;
  if (!response.ok || !body || body.code !== 200) {
    throw Object.assign(new Error(body?.message || "请求失败"), { status: response.status });
  }
  return body.data as T;
}

export const ssoAdminApi = {
  read: <T = Record<string, unknown>>(section: SsoAdminSection, query: SsoAdminReadQuery = {}): Promise<T> => {
    const params = new URLSearchParams();
    params.set("section", section);
    if (query.limit !== undefined) params.set("limit", String(query.limit));
    if (query.offset !== undefined) params.set("offset", String(query.offset));
    if (query.userId) params.set("userId", query.userId);
    if (query.orderId) params.set("orderId", query.orderId);
    if (query.state) params.set("state", query.state);
    if (query.tenant) params.set("tenant", query.tenant);
    return request<T>(`/admin/read?${params.toString()}`);
  },
  save: <T = Record<string, unknown>>(section: SsoAdminSection, input: unknown): Promise<T> => {
    return request<T>("/admin/save", {
      method: "POST",
      body: JSON.stringify({ section, input }),
    });
  },
  previewChannel: (id: string): Promise<SsoAdminChannelCatalog> => {
    return request<SsoAdminChannelCatalog>("/admin/save", {
      method: "POST",
      body: JSON.stringify({ section: "channels", input: { action: "preview", id } }),
    });
  },
  syncChannel: (id: string, modelIds: string[]): Promise<SsoAdminChannelSyncResult> => {
    return request<SsoAdminChannelSyncResult>("/admin/save", {
      method: "POST",
      body: JSON.stringify({ section: "channels", input: { action: "sync", id, modelIds } }),
    });
  },
  setPricingSource: (sourceChannelId: string | null, pointsPerUsd: string, categoryGroups?: Record<string, string[]>): Promise<{ pricingSync: SsoAdminPricingSyncSummary }> => {
    return request<{ pricingSync: SsoAdminPricingSyncSummary }>("/admin/save", {
      method: "POST",
      body: JSON.stringify({
        section: "channels",
        input: {
          action: "setPricingSource",
          sourceChannelId,
          pointsPerUsd,
          ...(categoryGroups !== undefined ? { categoryGroups } : {}),
        },
      }),
    });
  },
  syncPricingNow: (): Promise<{ pricingSync: SsoAdminPricingSyncSummary }> => {
    return request<{ pricingSync: SsoAdminPricingSyncSummary }>("/admin/save", {
      method: "POST",
      body: JSON.stringify({
        section: "channels",
        input: { action: "syncPricingNow" },
      }),
    });
  },
};
