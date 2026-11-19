export interface IdentityProfile {
  issuer: string;
  subject: string;
  username: string;
  displayName: string;
  tenant?: TenantId;
}

export interface IdentityCredentials {
  accessToken: string;
  expiresAt: number;
  refreshToken?: string;
  refreshExpiresAt?: number;
  sessionId?: string;
  // 标准 NewAPI 的系统访问令牌必须同时带 `New-Api-User` 头。
  siteUserId?: number;
  // 站点 `sk-` 推理密钥，只供网关转发站点 `/v1`；不得进入页面、响应或日志。
  apiKey?: string;
}

export interface IdentityLoginInput {
  username: string;
  password: string;
  turnstileToken?: string;
}

export interface IdentityRegistrationInput extends IdentityLoginInput {
  email?: string;
  verificationCode?: string;
}

export interface IdentityPasskeyRequestOptions {
  challenge: string;
  rpId: string;
  credentialIds: string[];
  transports?: string[];
  userVerification?: "required" | "preferred" | "discouraged";
}

export interface IdentityChallenge {
  token: string;
  expiresAt: number;
  methods: { id: string; label: string }[];
  passkey?: IdentityPasskeyRequestOptions;
}

export type IdentityLoginResult = { kind: "authenticated"; credentials: IdentityCredentials; profile: IdentityProfile }
  | { kind: "challenge"; challenge: IdentityChallenge };

// 站点适配器只负责外部协议；不能从请求的 userId、角色或 Cookie 自行构造已认证身份。
// 跳转登录：页面不收密码，由宿主跳转到站点所属的 OIDC 身份源，回调后换取站点凭据。
export type FederatedLoginRequest = { state: string; nonce: string; codeChallenge: string; redirectUri: string };
export type FederatedLoginCallback = { code: string; codeVerifier: string; nonce: string; redirectUri: string; iss?: string };

export type IdentityCaptchaAction = "login" | "register" | "resetPassword";

export type IdentityPublicCaptcha =
  | {
      provider: "turnstile";
      siteKey: string;
    }
  | {
      provider: "cap";
      origin: string;
      siteKeys: Record<IdentityCaptchaAction, string>;
    };

export interface IdentityProvider {
  id: string;
  issuer: string;
  options(): Promise<{
    passwordLogin: boolean;
    registration: boolean;
    emailVerification: boolean;
    turnstileSiteKey?: string;
    captcha?: IdentityPublicCaptcha;
    federatedLogin?: boolean;
  }>;
  login(input: IdentityLoginInput): Promise<IdentityLoginResult>;
  verify(challenge: IdentityChallenge, input: { method: string; code: string }): Promise<IdentityLoginResult>;
  profile(credentials: IdentityCredentials): Promise<IdentityProfile>;
  refresh(credentials: IdentityCredentials): Promise<IdentityCredentials>;
  logout(credentials: IdentityCredentials): Promise<void>;
  register?(input: IdentityRegistrationInput): Promise<void>;
  sendRegistrationCode?(input: { email: string; turnstileToken?: string }): Promise<void>;
  federatedAuthorizationUrl?(input: FederatedLoginRequest): Promise<string>;
  completeFederatedLogin?(input: FederatedLoginCallback): Promise<IdentityLoginResult>;
}

export interface IdentitySession {
  id: string;
  userId: string;
  profile: IdentityProfile;
  credentials: IdentityCredentials;
  expiresAt: number;
}

export type SiteId = "siteA" | "siteB";

export type TenantId = "coda" | SiteId;

export const tenantLabels: Record<TenantId, string> = { coda: "Coda Bot 账号", siteA: "AITREEZ", siteB: "🍑Code" };

// 单位均为 美元/百万 Token（与 AITREEZ 展示一致），未乘分组倍率。
export type SiteTokenPriceRates = {
  input: number;
  output: number;
  cacheRead?: number;
  cacheWrite?: number;
  cacheWrite1h?: number;
};

export type SiteTokenPrices = SiteTokenPriceRates & {
  // 表达式含 len 分档时，最大输入长度档的单价。
  longContext?: SiteTokenPriceRates;
  // 表达式含时段条件，基础单价为非高峰时段价。
  timeBased?: boolean;
};

// 任务用量单价（视频等异步任务，美元，未乘分组倍率）：按分辨率分档，每档为 固定费 + 每秒 + 每次 的线性组合；
// resolution 缺省表示不区分分辨率或兜底档，tier 为上游档位名。
export type SiteUsagePrice = { tier: string; resolution?: string; base?: number; perSecond?: number; perRequest?: number };

export type SiteModelPricing = {
  // 真实计费价：tiered_expr 取自 billing_expr，倍率模型由 model_ratio 折算；model_ratio 仅在无表达式时才是价格。
  tokenPrices?: SiteTokenPrices;
  // 按次价格（美元/次），未乘分组倍率。
  callPrice?: number;
  // 按任务用量计价（u("seconds")/u("requests")/u("resolution") 表达式），存在时不带 callPrice，实际扣费按请求的时长与分辨率求值。
  usagePrices?: SiteUsagePrice[];
  // 实际用于结算的表达式（倍率模型为等价折算结果）。
  effectiveExpr?: string;
  // 上游未配置有效价格或计价方式本系统不支持（如未配置的 37.5 兜底倍率、按秒用量）。
  unsupportedReason?: string;
  quotaType: 0 | 1;
  rawQuotaType?: number | null;
  modelRatio?: number;
  completionRatio?: number;
  cacheRatio?: number;
  createCacheRatio?: number;
  imageRatio?: number;
  audioRatio?: number;
  audioCompletionRatio?: number;
  modelPrice?: number;
  groupRatio?: number;
  // 打折前的分组倍率（仅 Coda 分组打折时出现）；此时 groupRatio 为折后实付倍率，价格已按折后倍率计算。
  originalGroupRatio?: number;
  currency?: string;
  billingMode?: string;
  billingExpr?: string;
  pluginVariantsCount?: number;
  hasUsageSchema?: boolean;
  // 上游 `billing_usage_schema.resolution.enum` 声明的可选分辨率（原样保留大小写），只用于后台比对能力变化，不参与授权或计费。
  usageResolutions?: string[];
};

export type OpenAiWireProtocol = "openai-completions" | "openai-responses";

// NewAPI 系站点 `supported_endpoint_types` 的规范化端点词表（与 NewAPI constant.EndpointType 对齐，统一短横线小写）。
// 网关按 `@coda/identity/endpoints` 的族规则校验请求端点（设计文档 §7.5）。
export const endpointTypes = [
  "openai",
  "openai-response",
  "openai-response-compact",
  "openai-completion",
  "anthropic",
  "gemini",
  "embeddings",
  "gemini-embedding",
  "jina-rerank",
  "image-generation",
  "image-edit",
  "audio-speech",
  "audio-transcription",
  "audio-translation",
  "audio-generation",
  "openai-video",
  "video-generation",
  "music",
  "moderation",
] as const;
export type EndpointType = (typeof endpointTypes)[number];

// 文本族可选的首选端点（设计文档 §8.2、§9.1）。
export const preferredEndpoints = [
  "openai",
  "openai-response",
  "openai-completion",
  "anthropic",
  "gemini",
] as const;
export type PreferredEndpoint = (typeof preferredEndpoints)[number];

export type RouteEntryMediaType = "text" | "image" | "video" | "audio" | "music" | "embedding";

export const siteGroupHeaderNames = ["X-Coda-Group"] as const;
export type SiteGroupHeaderName = (typeof siteGroupHeaderNames)[number];

export type SiteModelMetadata = {
  category?: string;
  categoryOrder?: number;
  group?: string;
  groups?: string[];
  groupRatios?: Record<string, number>;
  // 内部观察字段：主条目所属各分组的规范化端点声明，仅供 siteGroupModels 收集后剥离，不对外下发。
  groupEndpoints?: Record<string, EndpointType[]>;
  subscriptionOnly?: boolean;
  vendor?: string;
  pricing?: SiteModelPricing;
  modelSpec?: unknown;
  supportedProtocols?: OpenAiWireProtocol[];
  // 条目生效的端点类型（已规范化、去重、按词表顺序）；supportedProtocols 由其中 openai / openai-response 派生。
  supportedEndpoints?: EndpointType[];
  // 条目生效的文本族首选端点；preferredProtocol 由其中 openai / openai-response 派生。
  preferredEndpoint?: PreferredEndpoint;
  // SSO 管理员或分组策略设置的 OpenAI 文本首选协议；缺省时客户端按官方目录自适应，回退不超出 supportedProtocols。
  preferredProtocol?: OpenAiWireProtocol;
  // 内部路由元数据：分组策略为 restrict / override 时按精确集合校验端点，不再按缺省族放宽。
  endpointConstrained?: boolean;
  entryMediaType?: RouteEntryMediaType;
  // 站点分组条目：同一模型在多个可用分组时，主分组沿用原模型 ID，其余分组各列一条独立 ID，这里记录站点真实模型 ID，`group` 为该条目固定使用的分组。
  upstreamModelId?: string;
};

export type SiteEntitlement = {
  status: "active" | "expired" | "disabled";
  plan: { code: string; name: string };
  modelIds: string[];
  modelMetadata?: Record<string, SiteModelMetadata>;
  quota: null | { unit: string; remaining: string; resetAt: number | null };
  manageUrl: string;
  rechargeUrl: string;
};

export type SiteModelCatalogGroup = {
  id: string;
  label: string;
  ratio?: number;
  categoryId?: string;
  category?: string;
  categoryOrder?: number;
  subscriptionOnly: boolean;
  autoRouting?: boolean;
  modelIds?: string[];
};

export type SiteCatalogGroupOption = {
  id: string;
  label: string;
  ratio: number;
  modelCount: number;
  // 与本分组至少共享一个模型的其他可选分组 id（跨分类），已排序。
  conflicts: string[];
};

export type SiteCatalogCategoryGroup = {
  // 空串表示未分类分组。
  categoryId: string;
  name: string;
  order?: number;
  // 实际生效的分组（默认值或保存值，去掉失效与冲突后）。
  selectedGroups: string[];
  // 已保存但当前不可选的分组。
  invalidGroups: string[];
  // 已保存但与优先级更高的已启用分组共享模型、因此未生效的分组。
  conflictGroups: string[];
  modelCount: number;
  options: SiteCatalogGroupOption[];
};

export type SiteModelCatalog = {
  userGroup?: string;
  availableModelIds: string[];
  modelIds: string[];
  modelMetadata: Record<string, SiteModelMetadata>;
  groups: SiteModelCatalogGroup[];
  categories: { id: string; name: string; order?: number }[];
  categoryGroups: SiteCatalogCategoryGroup[];
  unresolvedModels: { modelId: string; categoryId: string; reason: string }[];
};

export type SiteCatalogReadOptions = {
  categoryGroups?: Record<string, string[]>;
  fullCatalog?: boolean;
};

// 站点提供方读出的原始权益。codaUsableGroups 是登录态下站点返回的站点上限：数组为上限分组，null 为站点未配置上限，
// 缺省为本次未读到。只供 SSO 后台观察记录，由 @coda/sso-data 剥离后再合成对外权益，不作授权或计费输入。
export type SiteEntitlementSource = SiteEntitlement & { codaUsableGroups?: string[] | null };

export type SiteEntitlementProvider = IdentityProvider & {
  entitlement?(credentials: IdentityCredentials): Promise<SiteEntitlementSource>;
  entitlementWithProfile?(credentials: IdentityCredentials): Promise<{ profile: IdentityProfile; entitlement: SiteEntitlementSource }>;
};

// 内部短期凭据只供服务端按任务调用站点模型 API；完整 key 不得进入页面、响应或日志。
export type RelayToken = { id: number; key: string; expiresAt: number };
export type RelayTokenInput = { name: string; modelId: string; expiresAt: number };

export type SiteRelayProvider = IdentityProvider & {
  createRelayToken?(credentials: IdentityCredentials, input: RelayTokenInput): Promise<RelayToken>;
  revokeRelayToken?(credentials: IdentityCredentials, id: number): Promise<void>;
  revokeRelayTokensByName?(credentials: IdentityCredentials, name: string): Promise<void>;
  resolveGroupApiKey?(credentials: IdentityCredentials, input: { group?: string; modelId?: string; persistent?: boolean; persistentName?: string }): Promise<string>;
};

// NewAPI 适配器同时提供权益与内部短期凭据；宿主按会话 issuer 反查后再调用。
export type SiteModelProvider = SiteEntitlementProvider & SiteRelayProvider & {
  readCatalog?(accessToken: string, options?: SiteCatalogReadOptions): Promise<SiteModelCatalog>;
};

export interface StoredIdentityChallenge {
  id: string;
  issuer: string;
  challenge: IdentityChallenge;
  attempts: number;
}

// 保存上游凭据的实现必须加密；本地会话与预登录凭据只保存摘要。
export interface IdentityStore {
  getSession(id: string): Promise<IdentitySession | undefined>;
  saveSession(session: IdentitySession, create?: boolean): Promise<boolean>;
  deleteSession(id: string): Promise<void>;
  getChallenge(id: string): Promise<StoredIdentityChallenge | undefined>;
  saveChallenge(challenge: StoredIdentityChallenge): Promise<void>;
  deleteChallenge(id: string): Promise<void>;
  // 多个进程共用同一存储时实现：加锁读出当前凭据交给 refresh，保存其返回值；refresh 原样返回表示无需刷新。
  // 会话不存在或已失效返回 undefined。未实现时退回 saveSession，只在本进程内去重。
  refreshSession?(id: string, refresh: (credentials: IdentityCredentials) => Promise<IdentityCredentials>): Promise<IdentitySession | undefined>;
}
