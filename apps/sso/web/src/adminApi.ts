export const ssoAdminApiSections = [
  "users",
  "points",
  "packages",
  "models",
  "channels",
  "groups",
  "siteGroups",
  "deepseekPromo",
  "mail",
  "turnstile",
  "registration",
  "relay",
  "payment",
  "rechargeOptions",
  "payAlipay",
  "payWechat",
  "payStripe",
  "clients",
  "orders",
  "usage",
  "ledger",
  "audit",
  "payNotifications",
] as const;

export const ssoAdminSections = [
  ...ssoAdminApiSections,
  // 只在前端作为独立页面存在：siteAGroups 复用 section="siteGroups" 并按 tenant="siteA" 读写，telemetry 经独立接口 /admin/telemetry 读取。
  "siteAGroups",
  "telemetry",
] as const;

export type SsoAdminApiSection = (typeof ssoAdminApiSections)[number];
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
  twoFactor?: { totp: boolean; passkey: boolean };
  role: "user" | "admin" | "root";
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

export type SsoAdminLocalGroupOption = {
  id: string;
  label: string;
  ratio: number | null;
};

export type SsoAdminWireProtocol = "openai-completions" | "openai-responses";
export type SsoAdminPreferredProtocol = "auto" | SsoAdminWireProtocol;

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
  canRoute?: boolean;
  hasEnabledChannel?: boolean;
  specs: Record<string, unknown>;
  preferredProtocol: SsoAdminPreferredProtocol;
  supportedProtocols: SsoAdminWireProtocol[];
  pricingSourceChannelId: string | null;
  pricingPointsPerUsd: string | null;
  pricingCategory: string | null;
  pricingGroup: string | null;
  billingGroupId: string | null;
  billingGroupLabel: string | null;
  billingGroupRatio: number | null;
  billingGroupReason: string | null;
  // 模型所属的全部本地分组，首项为主分组（billingGroupId）。
  billingGroups?: { id: string; label: string; ratio: number | null }[];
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

export type SsoAdminCatalogGroup = {
  id: string;
  label: string;
  ratio?: number;
  subscriptionOnly: boolean;
  autoRouting?: boolean;
  modelIds: string[];
};

export type SsoAdminChannelCatalogSyncStatus =
  | "idle"
  | "synced"
  | "stale"
  | "error"
  | "sourceInvalid"
  | "disabled";

export type SsoAdminChannelCatalogSummary = {
  groups: SsoAdminCatalogGroup[];
  modelCount: number;
  groupCount: number;
  syncStatus: SsoAdminChannelCatalogSyncStatus;
  lastAttemptAt: string | null;
  lastSuccessAt: string | null;
  lastError: string | null;
};

export type SsoAdminChannelItem = {
  id: string;
  name: string;
  baseUrl: string;
  accessTokenLast4: string;
  models: string[];
  downloadOrigins: string[];
  enabled: boolean;
  isPricingSource?: boolean;
  catalog: SsoAdminChannelCatalogSummary | null;
  createdAt?: string;
  updatedAt: string;
};

export type SsoAdminPricingSyncSummary = {
  sourceChannelId: string | null;
  sourceChannelName: string | null;
  sourceChannelEnabled: boolean;
  sourceChannelHasToken: boolean;
  pointsPerUsd: string;
  sourceRevision: string;
  syncStatus:
    | "disabled"
    | "idle"
    | "syncing"
    | "succeeded"
    | "partial"
    | "failed"
    | "sourceInvalid"
    | "synced"
    | "stale"
    | "error";
  lastAttemptAt: string | null;
  lastSuccessAt: string | null;
  lastError: string | null;
  counts: {
    listed: number;
    routable: number;
    unrouted: number;
  };
  updatedAt: string;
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
  provider: "turnstile" | "cap";
  siteKey: string;
  secretConfigured: boolean;
  cap: {
    origin: string;
    login: { siteKey: string; secretConfigured: boolean };
    register: { siteKey: string; secretConfigured: boolean };
    resetPassword: { siteKey: string; secretConfigured: boolean };
  };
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
  notifyUrl: string;
};

export type SsoAdminRechargeOptions = {
  customEnabled: boolean;
  customMinYuan: number;
  customMaxYuan: number;
  presetYuan: number[];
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
  provider: string;
  state: string;
  channelTradeNo: string | null;
  gatewayOrigin: string | null;
  pid: string | null;
  expiresAt: string;
  paidAt: string | null;
  createdAt: string;
  updatedAt: string;
};

export type SsoAdminUsagePricingTier = {
  name: string;
  matched: boolean;
  input: number;
  output: number;
  cacheRead?: number;
  cacheWrite?: number;
};

export type SsoAdminUsagePricing = {
  mode: "dynamic" | "tokens" | "perCall" | "perSecond" | "site";
  matchedTier: string | null;
  inputPer1m: number | null;
  outputPer1m: number | null;
  cacheReadPer1m: number | null;
  cacheWritePer1m: number | null;
  callPrice: number | null;
  requestedCount: number | null;
  heldPoints: string | null;
  holdState: "held" | "settled" | "released" | null;
  timeBased: boolean;
  tiers: SsoAdminUsagePricingTier[];
};

export type SsoAdminUsageItem = {
  id: string;
  userId: string;
  tenant: SsoAdminTenantId;
  requestId: string;
  modelId: string;
  mediaType: string;
  channelId: string | null;
  channelName: string | null;
  upstreamOrigin: string | null;
  user: {
    username: string | null;
    displayName: string | null;
    email: string | null;
    subject: string | null;
  };
  groupLabel: string | null;
  upstreamGroup: string | null;
  groupRatio: number | null;
  stream: boolean | null;
  requestPath: string;
  reasoningEffort: string | null;
  firstTokenMs: number | null;
  durationMs: number | null;
  inputTokens: number;
  outputTokens: number;
  cachedTokens: number;
  cacheCreationTokens: number;
  pointsCharged: string;
  platformSubsidyPoints: string;
  pricing: SsoAdminUsagePricing;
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

export type SsoAdminDeepseekPromoConfig = {
  enabled: boolean;
  startsAt: string;
  endsAt: string;
  codaEnabled: boolean;
  codaModelIds: string[];
  codaDiscountBps: number;
  siteAEnabled: boolean;
  siteAGroupId: string;
  siteBEnabled: boolean;
  siteBGroupId: string;
  rebateBps: number;
  updatedAt: string;
};

export type SsoAdminDeepseekPromoRebateItem = {
  usageId: string;
  siteTenant: "siteA" | "siteB";
  siteUsername: string;
  codaEmail: string | null;
  codaUsername: string;
  modelId: string;
  groupId: string;
  estimatedSitePoints: string;
  rebatePoints: string;
  status: "credited" | "skipped";
  skipReason: string | null;
  createdAt: string;
};

export type SsoAdminDeepseekPromoResponse = {
  config: SsoAdminDeepseekPromoConfig;
  knownModels: string[];
  knownSiteAGroups: string[];
  knownSiteBGroups: string[];
  stats: {
    linkedSiteACount: number;
    linkedSiteBCount: number;
    creditedCount: number;
    skippedCount: number;
    totalRebatePoints: string;
  };
  recentRebates: SsoAdminDeepseekPromoRebateItem[];
};

export type SsoAdminDeepseekPromoInput = {
  enabled: boolean;
  startsAt: string;
  endsAt: string;
  codaEnabled: boolean;
  codaModelIds: string[];
  codaDiscountBps: number;
  siteAEnabled: boolean;
  siteAGroupId: string;
  siteBEnabled: boolean;
  siteBGroupId: string;
  rebateBps: number;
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

export type SsoAdminTelemetryDays = 7 | 30 | 90;
export type SsoAdminTelemetryAgent = {
  started: number; success: number; failed: number; cancelled: number;
  durationMs: { success: number; failed: number; cancelled: number };
};
export type SsoAdminTelemetryBucket = { key: string; users: number; sessions: number };
export type SsoAdminTelemetryStats = {
  configured: true;
  generatedAt: number;
  timeZone: string;
  days: SsoAdminTelemetryDays;
  today: string;
  live: { users: number; sessions: number; windowSeconds: number };
  series: {
    date: string; users: number; sessions: number; activeSeconds: number; newUsers: number;
    retainedNextDay: number | null;
    agentStarted: { coda: number; work: number };
    agentSuccess: { coda: number; work: number };
  }[];
  retention: { nextDay: { cohort: number; retained: number }; day7: { cohort: number; retained: number } };
  distributions: Record<"client" | "appVersion" | "platform" | "language", SsoAdminTelemetryBucket[]>;
  features: { users: number; codaUsers: number; workUsers: number; events: { key: string; total: number; users: number }[] };
  canvas: { canvases: number; avgNodes: number; avgEdges: number; nodeTypes: { key: string; nodes: number; canvases: number }[] };
  agent: { coda: SsoAdminTelemetryAgent; work: SsoAdminTelemetryAgent };
};

export const ssoAdminApi = {
  telemetry: (days: SsoAdminTelemetryDays, signal?: AbortSignal): Promise<{ configured: false } | SsoAdminTelemetryStats> => {
    return request(`/admin/telemetry?days=${days}`, { signal });
  },
  read: <T = Record<string, unknown>>(section: SsoAdminApiSection, query: SsoAdminReadQuery = {}): Promise<T> => {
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
  save: <T = Record<string, unknown>>(section: SsoAdminApiSection, input: unknown): Promise<T> => {
    return request<T>("/admin/save", {
      method: "POST",
      body: JSON.stringify({ section, input }),
    });
  },
  syncChannelCatalog: (id: string): Promise<Record<string, unknown>> => {
    return request<Record<string, unknown>>("/admin/save", {
      method: "POST",
      body: JSON.stringify({ section: "channels", input: { action: "syncCatalog", id } }),
    });
  },
  setPricingSource: (
    sourceChannelId: string | null,
    pointsPerUsd: string,
  ): Promise<{ pricingSync: SsoAdminPricingSyncSummary }> => {
    return request<{ pricingSync: SsoAdminPricingSyncSummary }>("/admin/save", {
      method: "POST",
      body: JSON.stringify({
        section: "channels",
        input: {
          action: "setPricingSource",
          sourceChannelId,
          pointsPerUsd,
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
