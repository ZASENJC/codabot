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
}

export interface IdentityChallenge {
  token: string;
  expiresAt: number;
  methods: { id: string; label: string }[];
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

// 在线目录下发的展示单价（货币/百万 Token），未乘分组倍率。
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

// 任务用量单价（视频等异步任务，货币，未乘分组倍率）：按分辨率分档，每档为 固定费 + 每秒 + 每次 的线性组合；
// resolution 缺省表示不区分分辨率或兜底档，tier 为上游档位名。
export type SiteUsagePrice = { tier: string; resolution?: string; base?: number; perSecond?: number; perRequest?: number };

export type SiteModelPricing = {
  tokenPrices?: SiteTokenPrices;
  // 按次价格（货币/次），未乘分组倍率。
  callPrice?: number;
  // 按任务用量计价（u("seconds")/u("requests")/u("resolution") 表达式），存在时不带 callPrice，实际扣费按请求的时长与分辨率求值。
  usagePrices?: SiteUsagePrice[];
  // 在线目录无法给出有效价格时的说明。
  unsupportedReason?: string;
  quotaType: 0 | 1;
  groupRatio?: number;
  // 打折前的分组倍率；存在时 groupRatio 为折后实付倍率，价格已按折后倍率计算。
  originalGroupRatio?: number;
  currency?: string;
};

export type OpenAiWireProtocol = "openai-completions" | "openai-responses";

export type TextWireProtocol = OpenAiWireProtocol | "anthropic-messages" | "google-generative-ai";

export type SiteModelMetadata = {
  category?: string;
  categoryOrder?: number;
  group?: string;
  groups?: string[];
  vendor?: string;
  pricing?: SiteModelPricing;
  modelSpec?: unknown;
  supportedProtocols?: TextWireProtocol[];
  // 在线目录声明的文本首选协议；缺省时客户端按官方目录自适应，回退不超出 supportedProtocols。
  preferredProtocol?: TextWireProtocol;
  endpointConstrained?: boolean;
  isPrimary?: boolean;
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
}
