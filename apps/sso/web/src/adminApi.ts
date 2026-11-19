import type { EndpointPolicyMode, ModelFilterMode } from "@coda/identity/endpoints";
import type {
  EndpointType,
  PreferredEndpoint,
  RouteEntryMediaType,
  SiteGroupHeaderName,
  SiteId,
} from "@coda/identity/types";

export const ssoAdminApiSections = [
  "users",
  "points",
  "packages",
  "models",
  "siteModels",
  "channels",
  "groups",
  "groupPolicies",
  "siteSettings",
  "siteGroups",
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
  // 只在前端作为聚合页面存在：upstreams 为「上游与分组」页，telemetry 经独立接口 /admin/telemetry 读取。
  "upstreams",
  "siteAGroups",
  "telemetry",
] as const;

export type SsoAdminApiSection = (typeof ssoAdminApiSections)[number];
export type SsoAdminSection = (typeof ssoAdminSections)[number];

export type SsoAdminTenantId = "coda" | "siteA" | "siteB";
export type SsoAdminSiteTenantId = SiteId;
export type SsoAdminSiteLoginMode = "password" | "partner";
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

// 任务用量单价档：resolution 缺省为不区分分辨率或兜底档，tier 为上游档位名。
export type SsoAdminUsageRate = { tier: string; resolution?: string; base?: number; perSecond?: number; perRequest?: number };

// 定价同步已收录、但能力声明还不是显式登记的模型（全部类型）。videoAdapter、musicCapability 必须登记；
// genericSpecs 使用通用声明，需核对。callable 表示已启用且有可用分组，现在就能按当前声明调用。
export type SsoAdminModelRegistrationGap = "videoAdapter" | "musicCapability" | "genericSpecs";

export type SsoAdminPendingModel = {
  // 确认记录的键：Coda 渠道为模型 ID，站点为 `<租户>:<模型 ID>`。
  key: string;
  tenant: SsoAdminTenantId;
  modelId: string;
  label: string;
  mediaType: "text" | "image" | "video" | "audio" | "music";
  gap: SsoAdminModelRegistrationGap;
  note: string;
  enabled: boolean;
  callable: boolean;
  usageRates: SsoAdminUsageRate[] | null;
  perCallText: string | null;
  inputPer1mText: string | null;
  outputPer1mText: string | null;
};

// 上游能力变化（目前只有视频分辨率）：直接同步写入后台声明，手动同步交给 Agent 改代码登记。
export type SsoAdminCapabilityDrift = {
  key: string;
  tenant: SsoAdminTenantId;
  modelId: string;
  label: string;
  field: "resolution";
  current: string[];
  upstream: string[];
  added: string[];
  removed: string[];
  declarationSource: "backend" | "code";
  canSync: boolean;
  syncBlockedReason: string | null;
};

export type SsoAdminLocalGroupOption = {
  id: string;
  label: string;
  ratio: number | null;
};

export type SsoAdminEndpointDeclarationSource = "channel" | "pricing" | "observed" | "model";

export type SsoAdminGroupPolicyView = {
  hidden: boolean;
  endpointMode: EndpointPolicyMode;
  endpoints: EndpointType[];
  preferredEndpoint: PreferredEndpoint | null;
  modelFilterMode: ModelFilterMode;
  modelFilter: string[];
  note: string | null;
  revision: string;
  updatedAt: string | null;
  isDefault: boolean;
};

export type SsoAdminGroupModelPolicyView = {
  modelId: string;
  hidden: boolean;
  endpointMode: EndpointPolicyMode;
  endpoints: EndpointType[];
  preferredEndpoint: PreferredEndpoint | null;
  revision: string;
  updatedAt: string | null;
  isDefault: boolean;
};

export type SsoAdminGroupModelItem = {
  entryId: string;
  modelId: string;
  label: string;
  mediaType: RouteEntryMediaType;
  isPrimary: boolean;
  declaredEndpoints: EndpointType[];
  declarationSource: SsoAdminEndpointDeclarationSource | "none";
  modelPreferredEndpoint: PreferredEndpoint | null;
  observedLastSeenAt?: string | null;
  modelPolicy: SsoAdminGroupModelPolicyView;
};

export type SsoAdminGroupPolicyRow = {
  id: string;
  tenant: SsoAdminTenantId;
  groupKey: string;
  label?: string;
  ratio: number | null;
  discountBps?: number;
  subscriptionOnly?: boolean;
  siteCeiling?: "allowed" | "blocked" | "unrestricted" | "unknown";
  // 非空表示站点公开 /api/pricing 不可用，站点上限取自用户实时权益里站点返回的 coda_usable_groups 及其观察时间（仅展示，不作授权依据）。
  siteCeilingObservedAt?: string | null;
  sourceChannelId?: string | null;
  channelName?: string | null;
  upstreamGroupId?: string | null;
  modelCount: number | null;
  syncStatus?: SsoAdminChannelCatalogSyncStatus;
  syncError?: string | null;
  firstSeenAt?: string | null;
  lastSeenAt?: string | null;
  createdAt?: string;
  updatedAt?: string;
  policy: SsoAdminGroupPolicyView;
  modelPolicies: SsoAdminGroupModelPolicyView[];
  activeModelOverrideCount: number;
  upstreamEndpoints: {
    endpoints: EndpointType[];
    byEndpoint: Record<string, { count: number; source: SsoAdminEndpointDeclarationSource }>;
  };
  models: SsoAdminGroupModelItem[];
};

export type SsoAdminSiteSettingsView = {
  tenant: SsoAdminSiteTenantId;
  groupHeaders: SiteGroupHeaderName[];
  declaredModelsOnly: boolean;
  revision: string;
  updatedAt: string | null;
};

export type SsoAdminGroupPoliciesReadResult =
  | {
      tenant: "coda";
      items: SsoAdminGroupPolicyRow[];
      channels: { id: string; name: string; enabled: boolean }[];
    }
  | {
      tenant: SsoAdminSiteTenantId;
      loginMode: SsoAdminSiteLoginMode;
      pricingAvailable: boolean;
      codaUsableGroups: string[] | null;
      siteSettings: SsoAdminSiteSettingsView;
      items: SsoAdminGroupPolicyRow[];
    };

export type SsoAdminGroupModelOverrideInput = {
  modelId: string;
  hidden: boolean;
  endpointMode: EndpointPolicyMode;
  endpoints: EndpointType[];
  preferredEndpoint?: PreferredEndpoint | null;
};

export type SsoAdminGroupPolicySaveInput =
  | {
      action: "save";
      tenant: SsoAdminTenantId;
      groupKey: string;
      hidden: boolean;
      endpointMode: EndpointPolicyMode;
      endpoints: EndpointType[];
      preferredEndpoint?: PreferredEndpoint | null;
      modelFilterMode: ModelFilterMode;
      modelFilter: string[];
      modelOverrides?: SsoAdminGroupModelOverrideInput[];
      note?: string | null;
      expectedRevision?: string;
    }
  | {
      action: "reset";
      tenant: SsoAdminTenantId;
      groupKey: string;
      expectedRevision?: string;
    }
  | {
      action: "saveModel";
      tenant: SsoAdminTenantId;
      groupKey: string;
      modelId: string;
      hidden: boolean;
      endpointMode: EndpointPolicyMode;
      endpoints: EndpointType[];
      preferredEndpoint?: PreferredEndpoint | null;
      expectedRevision?: string;
    }
  | {
      action: "resetModel";
      tenant: SsoAdminTenantId;
      groupKey: string;
      modelId: string;
      expectedRevision?: string;
    };

export type SsoAdminGroupPolicySaveResult = {
  id: string;
  tenant: SsoAdminTenantId;
  groupKey: string;
  policy: SsoAdminGroupPolicyView;
  modelPolicies: SsoAdminGroupModelPolicyView[];
};

export type SsoAdminSiteModelItem = {
  id: string;
  tenant: SsoAdminSiteTenantId;
  modelId: string;
  label: string;
  mediaType: SsoAdminMediaType;
  defaultMaxTokens: number | null;
  specs: Record<string, unknown>;
  enabled: boolean;
  updatedAt: string;
  observedGroups: string[];
  observedEndpoints: EndpointType[];
  lastSeenAt: string | null;
};

export type SsoAdminSiteModelCandidate = {
  modelId: string;
  observedGroups: string[];
  observedEndpoints: EndpointType[];
  lastSeenAt: string;
  currentlyListed: boolean;
  registrationGap: SsoAdminModelRegistrationGap;
  suggested: {
    label: string;
    mediaType: SsoAdminMediaType;
    defaultMaxTokens: number | null;
    specs: Record<string, unknown>;
  };
};

export type SsoAdminSiteModelsReadResult = {
  tenant: SsoAdminSiteTenantId;
  siteSettings: SsoAdminSiteSettingsView;
  items: SsoAdminSiteModelItem[];
  candidates: SsoAdminSiteModelCandidate[];
};

export type SsoAdminSiteModelSaveInput =
  | {
      action: "save";
      tenant: SsoAdminSiteTenantId;
      modelId: string;
      label: string;
      mediaType: SsoAdminMediaType;
      defaultMaxTokens?: number | null;
      enabled: boolean;
      specs: Record<string, unknown>;
      expectedUpdatedAt: string | null;
    }
  | {
      action: "delete";
      tenant: SsoAdminSiteTenantId;
      modelId: string;
      expectedUpdatedAt: string;
    };

export type SsoAdminSiteModelSaveResult =
  | {
      id: string;
      tenant: SsoAdminSiteTenantId;
      modelId: string;
      deleted: true;
    }
  | {
      id: string;
      tenant: SsoAdminSiteTenantId;
      modelId: string;
      label: string;
      mediaType: SsoAdminMediaType;
      defaultMaxTokens: number | null;
      specs: Record<string, unknown>;
      enabled: boolean;
      updatedAt: string;
    };

export type SsoAdminSiteSettingsReadResult = {
  tenant: SsoAdminSiteTenantId;
  loginMode: SsoAdminSiteLoginMode;
  siteSettings: SsoAdminSiteSettingsView;
};

export type SsoAdminSiteSettingsSaveInput = {
  tenant: SsoAdminSiteTenantId;
  groupHeaders: SiteGroupHeaderName[];
  declaredModelsOnly: boolean;
  expectedRevision?: string;
};

export type SsoAdminSiteSettingsSaveResult = {
  id: SsoAdminSiteTenantId;
  tenant: SsoAdminSiteTenantId;
  siteSettings: SsoAdminSiteSettingsView;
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
  // 任务用量表达式（视频按秒、按次、按分辨率）还原的各档美元单价，未乘分组倍率与积分换算。
  pricingUsageRates: SsoAdminUsageRate[] | null;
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
  pendingModels: (): Promise<{ items: SsoAdminPendingModel[]; drifts: SsoAdminCapabilityDrift[] }> => {
    return request<{ items: SsoAdminPendingModel[]; drifts: SsoAdminCapabilityDrift[] }>("/admin/pendingModels");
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
  readGroupPolicies: (tenant: SsoAdminTenantId): Promise<SsoAdminGroupPoliciesReadResult> => {
    return ssoAdminApi.read<SsoAdminGroupPoliciesReadResult>("groupPolicies", { tenant });
  },
  saveGroupPolicy: (input: SsoAdminGroupPolicySaveInput): Promise<SsoAdminGroupPolicySaveResult> => {
    return ssoAdminApi.save<SsoAdminGroupPolicySaveResult>("groupPolicies", input);
  },
  readSiteSettings: (tenant: SsoAdminSiteTenantId): Promise<SsoAdminSiteSettingsReadResult> => {
    return ssoAdminApi.read<SsoAdminSiteSettingsReadResult>("siteSettings", { tenant });
  },
  saveSiteSettings: (input: SsoAdminSiteSettingsSaveInput): Promise<SsoAdminSiteSettingsSaveResult> => {
    return ssoAdminApi.save<SsoAdminSiteSettingsSaveResult>("siteSettings", input);
  },
  readSiteModels: (tenant: SsoAdminSiteTenantId): Promise<SsoAdminSiteModelsReadResult> => {
    return ssoAdminApi.read<SsoAdminSiteModelsReadResult>("siteModels", { tenant });
  },
  saveSiteModel: (input: SsoAdminSiteModelSaveInput): Promise<SsoAdminSiteModelSaveResult> => {
    return ssoAdminApi.save<SsoAdminSiteModelSaveResult>("siteModels", input);
  },
};
