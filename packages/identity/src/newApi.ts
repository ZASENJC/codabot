import { constants, createCipheriv, createHash, publicEncrypt, randomBytes } from "node:crypto";
import { isIP } from "node:net";
import { z } from "zod";
import { BillingExprUnsupportedError, billingExprUsesFixed, billingExprUsesTaskUsage, buildRatioBillingExpr, resolveFixedPrice, resolveTaskUsagePricing, resolveTokenPricing } from "./billingExpr";
import { deriveSupportedProtocols, parseSupportedEndpoints } from "./endpoints";
import { createPartnerClient, isPartnerSession, partnerApiPrefix, partnerErrorCode, reportPartnerSignatureFailure, type PartnerSigner } from "./partnerSignature";
import type { EndpointType, IdentityCredentials, IdentityLoginResult, IdentityProfile, IdentityPublicCaptcha, RelayToken, RelayTokenInput, SiteCatalogCategoryGroup, SiteEntitlementSource, SiteModelCatalog, SiteModelMetadata, SiteModelPricing, SiteModelProvider } from "./types";

const userSchema = z.object({ id: z.number().int().positive(), username: z.string().min(1).max(256), display_name: z.string().max(256).optional(), status: z.number().int().optional() });
const selfSchema = z.object({ id: z.number().int().positive(), status: z.number().int().optional(), group: z.string().max(256).optional(), quota: z.number().int().optional() });
const userModelsSchema = z.array(z.string().min(1).max(256));
const partnerSessionSchema = z.object({
  session: z.string().regex(/^pts_[A-Za-z0-9_-]{8,508}$/),
  session_expires_at: z.number().int().positive(),
});
// 合作站点协议 `/models/endpoints`：分组 → 模型 → 端点类型（NewAPI EndpointType 原文，由 parseSupportedEndpoints 过滤）。
const groupEndpointsSchema = z.object({
  groups: z.record(z.string().min(1).max(256), z.record(z.string().min(1).max(256), z.array(z.string().max(64)).max(32))),
});
type GroupEndpoints = z.infer<typeof groupEndpointsSchema>["groups"];
const partnerReadPaths: Record<string, string> = {
  "/api/user/self": `${partnerApiPrefix}/models/self`,
  "/api/user/models": `${partnerApiPrefix}/models/user-models`,
  "/api/pricing": `${partnerApiPrefix}/models/pricing`,
  "/api/user/self/groups": `${partnerApiPrefix}/models/groups`,
};
const pricingPluginVariantSchema = z.object({
  plugin_key: z.string().max(256).nullish(),
  plugin_name: z.string().max(256).nullish(),
  billing_mode: z.string().max(64).nullish(),
  billing_expr: z.string().max(16384).nullish(),
  billing_usage_schema: z.record(z.string(), z.unknown()).nullish(),
});
const pricingModelSchema = z.object({
  model_name: z.string().min(1).max(256),
  quota_type: z.number().int().nullish(),
  model_ratio: z.number().nullish(),
  model_price: z.number().nullish(),
  completion_ratio: z.number().nullish(),
  cache_ratio: z.number().nullish(),
  create_cache_ratio: z.number().nullish(),
  image_ratio: z.number().nullish(),
  audio_ratio: z.number().nullish(),
  audio_completion_ratio: z.number().nullish(),
  display_currency: z.string().max(32).nullish(),
  vendor_id: z.number().int().nullish(),
  enable_groups: z.array(z.string().min(1).max(256)).nullish(),
  supported_endpoint_types: z.array(z.string().max(64)).max(32).nullish(),
  billing_mode: z.string().max(64).nullish(),
  billing_expr: z.string().max(16384).nullish(),
  billing_usage_schema: z.record(z.string(), z.unknown()).nullish(),
  billing_plugin_variants: z.array(pricingPluginVariantSchema).nullish(),
});
type PricingItem = z.infer<typeof pricingModelSchema>;

function parseEndpointMetadata(raw: readonly string[] | null | undefined): Pick<SiteModelMetadata, "supportedEndpoints" | "supportedProtocols"> {
  const supportedEndpoints = parseSupportedEndpoints(raw);
  const supportedProtocols = deriveSupportedProtocols(supportedEndpoints);
  return {
    ...(supportedEndpoints ? { supportedEndpoints } : {}),
    ...(supportedProtocols ? { supportedProtocols } : {}),
  };
}

// 没有归属上游分类的分组统一归入这个兜底分类（分类 id 为空串）。
export const uncategorizedCategoryName = "未分类分组";

const isPositive = (value: number | null | undefined): value is number =>
  typeof value === "number" && Number.isFinite(value) && value > 0;

// 基础价格有效：quota_type=0 要求 model_ratio 为正；按次计费（quota_type=1）要求单价为正。
// completion_ratio 只对文本 Token 计费有意义（非文本媒体按次折算不需要），其校验在 SSO 同步的 tokens 分支完成。
function basePriceValid(item: PricingItem): boolean {
  if (item.quota_type === 0) return isPositive(item.model_ratio);
  return item.quota_type === 1 && isPositive(item.model_price);
}

// 价格以上游真实计费为准：tiered_expr 模型取 `billing_expr` 的系数（积分/百万 Token 或固定单价），其余按 model_ratio × 2 折算；
// 只有 tiered_expr 模型的 model_ratio（常为 37.5 兜底占位）才被忽略，无表达式时 37.5 与其他倍率同样是有效价格。
// 任务用量表达式（视频按秒、按次、按分辨率分档的 `u("seconds")`/`u("requests")`/`u("resolution")`）原样保留，由网关按请求求值。
// tiered_expr 模型的表达式无法解析时（`param()`、`header()`、图片或音频分项等）标记不支持，不回退到占位倍率或占位单价。
type ResolvedSitePrice = Pick<SiteModelPricing, "tokenPrices" | "callPrice" | "usagePrices" | "effectiveExpr" | "unsupportedReason">;

function resolveSitePriceFromRatios(item: PricingItem): ResolvedSitePrice {
  if (item.quota_type === 1) {
    return isPositive(item.model_price) ? { callPrice: item.model_price } : { unsupportedReason: "上游未提供按次调用价格" };
  }
  if (item.quota_type !== 0 || !isPositive(item.model_ratio)) return { unsupportedReason: "上游未提供有效的 Token 计费倍率" };
  if (!isPositive(item.completion_ratio)) return { unsupportedReason: "上游输出补全倍率缺失或非正数" };
  const effectiveExpr = buildRatioBillingExpr({
    modelRatio: item.model_ratio,
    completionRatio: item.completion_ratio,
    ...(typeof item.cache_ratio === "number" && Number.isFinite(item.cache_ratio) ? { cacheRatio: item.cache_ratio } : {}),
    ...(typeof item.create_cache_ratio === "number" && Number.isFinite(item.create_cache_ratio) ? { createCacheRatio: item.create_cache_ratio } : {}),
    claudeFamily: /claude/i.test(item.model_name),
  });
  return { tokenPrices: resolveTokenPricing(effectiveExpr).base, effectiveExpr };
}

function resolveSitePrice(item: PricingItem): ResolvedSitePrice {
  const expr = item.billing_mode === "tiered_expr" ? item.billing_expr?.trim() : undefined;
  if (!expr) return resolveSitePriceFromRatios(item);
  try {
    if (billingExprUsesTaskUsage(expr)) return { usagePrices: resolveTaskUsagePricing(expr), effectiveExpr: expr };
    if (item.quota_type === 1 || billingExprUsesFixed(expr)) return { callPrice: resolveFixedPrice(expr), effectiveExpr: expr };
    const { base, longContext, timeBased } = resolveTokenPricing(expr);
    return { tokenPrices: { ...base, ...(longContext ? { longContext } : {}), ...(timeBased ? { timeBased } : {}) }, effectiveExpr: expr };
  } catch (error) {
    if (!(error instanceof BillingExprUnsupportedError)) throw error;
    return { unsupportedReason: error.message };
  }
}

// 上游用量结构里唯一可机读的能力字段：视频分辨率枚举。其他能力（时长、参考素材数量）上游不公开。
export function parseUsageResolutions(schema: Record<string, unknown> | null | undefined): string[] | undefined {
  const resolution = schema?.resolution;
  const values = resolution && typeof resolution === "object" && !Array.isArray(resolution) ? (resolution as { enum?: unknown }).enum : undefined;
  if (!Array.isArray(values)) return undefined;
  const list = [...new Set(values.filter((value): value is string => typeof value === "string").map(value => value.trim()).filter(value => value && value.length <= 32))];
  return list.length && list.length <= 32 ? list : undefined;
}

function toPricing(item: PricingItem, groupRatio?: number): SiteModelPricing {
  const usageResolutions = parseUsageResolutions(item.billing_usage_schema);
  const finite = (value: number | null | undefined): value is number => typeof value === "number" && Number.isFinite(value);
  const resolved = resolveSitePrice(item);
  return {
    ...resolved,
    // 任务用量计价按每个任务结算，与按次同属非 Token 计价。
    quotaType: item.quota_type === 1 || resolved.usagePrices ? 1 : 0,
    rawQuotaType: item.quota_type === 0 || item.quota_type === 1 ? item.quota_type : (item.quota_type ?? null),
    ...(isPositive(item.model_ratio) ? { modelRatio: item.model_ratio } : {}),
    ...(isPositive(item.completion_ratio) ? { completionRatio: item.completion_ratio } : {}),
    ...(finite(item.cache_ratio) ? { cacheRatio: item.cache_ratio } : {}),
    ...(finite(item.create_cache_ratio) ? { createCacheRatio: item.create_cache_ratio } : {}),
    ...(finite(item.image_ratio) ? { imageRatio: item.image_ratio } : {}),
    ...(finite(item.audio_ratio) ? { audioRatio: item.audio_ratio } : {}),
    ...(finite(item.audio_completion_ratio) ? { audioCompletionRatio: item.audio_completion_ratio } : {}),
    ...(isPositive(item.model_price) ? { modelPrice: item.model_price } : {}),
    ...(groupRatio !== undefined ? { groupRatio } : {}),
    // display_currency 只改上游页面的货币符号，不改金额；价格统一以「积分」展示（1 积分 = 1 美元 = 1 人民币 = 500000 quota）。
    currency: "积分",
    ...(item.billing_mode?.trim() ? { billingMode: item.billing_mode.trim() } : {}),
    ...(item.billing_expr?.trim() ? { billingExpr: item.billing_expr.trim() } : {}),
    ...(item.billing_plugin_variants?.length ? { pluginVariantsCount: item.billing_plugin_variants.length } : {}),
    ...(item.billing_usage_schema && Object.keys(item.billing_usage_schema).length > 0 ? { hasUsageSchema: true } : {}),
    ...(usageResolutions ? { usageResolutions } : {}),
  };
}

const pricingCategorySchema = z.object({
  id: z.string().min(1).max(256),
  name: z.string().min(1).max(256),
  order: z.number().nullish(),
});
const pricingEnvelopeSchema = z.object({
  data: z.array(pricingModelSchema).nullish(),
  auto_groups: z.array(z.string().min(1).max(256)).nullish(),
  group_hierarchy: z.object({
    categories: z.array(pricingCategorySchema).nullish(),
    assignments: z.record(z.string(), z.string()).nullish(),
  }).nullish(),
  group_ratio: z.record(z.string(), z.number()).nullish(),
  // usable_group 的值与 user/self/groups 的 desc 是分组介绍而非名称，只用键名收集分组 ID，不读取介绍内容。
  usable_group: z.record(z.string(), z.unknown()).nullish(),
  subscription_groups: z.array(z.string().min(1).max(256)).nullish(),
  coda_usable_groups: z.array(z.string().min(1).max(256)).nullish(),
  vendors: z.array(z.object({ id: z.number().int(), name: z.string().min(1).max(256) })).nullish(),
});

export type PublicSitePricingSnapshot = {
  codaUsableGroups: string[] | null;
  groups: {
    groupId: string;
    ratio: number | null;
    subscriptionOnly: boolean;
    modelIds: string[];
  }[];
  modelEndpoints: Record<string, EndpointType[]>;
  // 模型 → 上游用量结构声明的视频分辨率，供后台比对能力变化。
  modelResolutions: Record<string, string[]>;
};

// 解析站点公开 `/api/pricing` 的分组倍率、coda_usable_groups 与模型级端点声明，供 SSO 后台展示与策略预览（不作为授权依据）。
export function parsePublicSitePricing(raw: unknown): PublicSitePricingSnapshot | null {
  const parsed = pricingEnvelopeSchema.safeParse(raw);
  const data = parsed.success ? parsed.data.data : null;
  if (!parsed.success || !data) return null;
  const envelope = parsed.data;
  const autoGroups = new Set(["auto", ...(envelope.auto_groups ?? []).map(item => item.trim()).filter(Boolean)]);
  const subscriptionSet = new Set((envelope.subscription_groups ?? []).map(item => item.trim()).filter(Boolean));
  const groupRatio = envelope.group_ratio ?? {};
  const knownGroups = new Set<string>();
  for (const rawGroup of [
    ...Object.keys(groupRatio),
    ...Object.keys(envelope.usable_group ?? {}),
    ...(envelope.subscription_groups ?? []),
    ...(envelope.coda_usable_groups ?? []),
  ]) {
    const group = rawGroup.trim();
    if (group && group !== "all" && !autoGroups.has(group)) knownGroups.add(group);
  }
  for (const item of data) {
    for (const rawGroup of item.enable_groups ?? []) {
      const group = rawGroup.trim();
      if (group && group !== "all" && !autoGroups.has(group)) knownGroups.add(group);
    }
  }
  const allNonAuto = [...knownGroups];
  const groupModelMap = new Map<string, Set<string>>();
  for (const group of allNonAuto) groupModelMap.set(group, new Set());
  const modelEndpoints: Record<string, EndpointType[]> = {};
  const modelResolutions: Record<string, string[]> = {};
  for (const item of data) {
    const modelId = item.model_name.trim();
    if (!modelId) continue;
    const endpoints = parseSupportedEndpoints(item.supported_endpoint_types);
    if (endpoints?.length) modelEndpoints[modelId] = endpoints;
    const resolutions = parseUsageResolutions(item.billing_usage_schema);
    if (resolutions) modelResolutions[modelId] = resolutions;
    const rawEnable = (item.enable_groups ?? []).map(group => group.trim()).filter(Boolean);
    const expanded = rawEnable.includes("all")
      ? [...new Set([...rawEnable.filter(group => group !== "all"), ...allNonAuto])]
      : rawEnable;
    for (const group of expanded) {
      if (autoGroups.has(group)) continue;
      if (!groupModelMap.has(group)) groupModelMap.set(group, new Set());
      groupModelMap.get(group)!.add(modelId);
    }
  }
  const codaUsableGroups = envelope.coda_usable_groups != null
    ? [...new Set(envelope.coda_usable_groups.map(group => group.trim()).filter(Boolean))]
    : null;
  const groups = [...groupModelMap.entries()]
    .map(([groupId, models]) => {
      const subscriptionOnly = subscriptionSet.has(groupId);
      const rawRatio = groupRatio[groupId];
      const ratio = !subscriptionOnly && typeof rawRatio === "number" && Number.isFinite(rawRatio) ? rawRatio : null;
      return {
        groupId,
        ratio,
        subscriptionOnly,
        modelIds: [...models].sort((a, b) => a.localeCompare(b)),
      };
    })
    .sort((a, b) => a.groupId.localeCompare(b.groupId));
  return { codaUsableGroups, groups, modelEndpoints, modelResolutions };
}
const userGroupEntrySchema = z.object({
  ratio: z.union([z.number(), z.string()]).nullish(),
  subscription_only: z.boolean().nullish(),
  is_checkin_currency: z.boolean().nullish(),
});
type UserGroupEntry = z.infer<typeof userGroupEntrySchema>;
const userGroupsSchema = z.record(z.string(), userGroupEntrySchema);
const userGroupsEnvelopeSchema = z.object({
  coda_usable_groups: z.array(z.string().min(1).max(256)).nullish(),
  hierarchy: z.object({
    categories: z.array(pricingCategorySchema).nullish(),
    assignments: z.record(z.string(), z.string()).nullish(),
  }).nullish(),
});

function parseUserGroupsMap(raw: unknown): Record<string, UserGroupEntry> {
  const direct = userGroupsSchema.safeParse(raw);
  if (direct.success) return direct.data;
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
  const out: Record<string, UserGroupEntry> = {};
  for (const [key, value] of Object.entries(raw as Record<string, unknown>)) {
    const parsed = userGroupEntrySchema.safeParse(value);
    if (parsed.success) out[key] = parsed.data;
  }
  return out;
}

function readNumericRatio(value: number | string | null | undefined): number | undefined {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}
const relayTokenSchema = z.object({
  id: z.number().int().positive(), name: z.string().min(1).max(50), key: z.string().max(256), status: z.number().int(),
  expired_time: z.number().int(), remain_quota: z.number().int(), unlimited_quota: z.boolean(),
  model_limits_enabled: z.boolean(), model_limits: z.string().max(4096), cross_group_retry: z.boolean(),
  group: z.string().max(256).optional(),
  allow_user_quota_query: z.boolean().optional(),
});
type RelayTokenRecord = z.infer<typeof relayTokenSchema>;
const relayTokenPageSchema = z.object({ total: z.number().int().nonnegative(), items: z.array(relayTokenSchema) });
const relayTokenKeySchema = z.object({ key: z.string().regex(/^[A-Za-z0-9]{48}$/) });
const siteTokenItemSchema = z.object({
  id: z.number().int().positive(),
  name: z.string().max(256).nullish(),
  key: z.string().max(256).nullish(),
  status: z.number().int(),
  expired_time: z.number().int(),
  remain_quota: z.number().int().nullish(),
  unlimited_quota: z.boolean().nullish(),
  model_limits_enabled: z.boolean().nullish(),
  model_limits: z.string().max(16384).nullish(),
  allow_ips: z.string().max(16384).nullish(),
  cross_group_retry: z.boolean().nullish(),
  group: z.string().max(256).nullish(),
  groups: z.array(z.string().max(256)).nullish(),
});
type SiteTokenItem = z.infer<typeof siteTokenItemSchema>;
const siteTokenListSchema = z.union([
  z.object({ items: z.array(siteTokenItemSchema), total: z.number().int().nonnegative().nullish() }),
  z.object({ data: z.array(siteTokenItemSchema), total: z.number().int().nonnegative().nullish() }).transform(({ data, total }) => ({ items: data, total })),
  z.array(siteTokenItemSchema).transform(items => ({ items, total: undefined })),
]);
const siteTokenKeySchema = z.union([
  z.object({ key: z.string().regex(/^(?:sk-)?[A-Za-z0-9_-]{16,256}$/) }),
  z.string().regex(/^(?:sk-)?[A-Za-z0-9_-]{16,256}$/).transform(key => ({ key })),
]);
// 任务名必须可精确搜索：NewAPI 的 search 是 LIKE 匹配，禁用通配符与空白。
const relayTokenNamePattern = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,49}$/;

// 内部短期凭据最长 60 分钟；NewAPI 的 `expired_time = -1` 表示永久，绝不使用。
export const relayTokenMaxTtlMs = 60 * 60 * 1000;

export type NewApiVerifyPath = "/api/user/login/2fa" | "/api/user/login/verify";

export const newApiVerifyPaths = ["/api/user/login/2fa", "/api/user/login/verify"] as const satisfies readonly NewApiVerifyPath[];

// 站点级双重验证路径只有这一份白名单：默认官方 `/2fa`，`/verify` 只能显式配置，不自动回退。
export function resolveNewApiVerifyPath(value: string | undefined): NewApiVerifyPath {
  const path = value?.trim() || "/api/user/login/2fa";
  if (!(newApiVerifyPaths as readonly string[]).includes(path)) throw new Error("站点双重验证路径必须是 /api/user/login/2fa 或 /api/user/login/verify");
  return path as NewApiVerifyPath;
}
const bundleSchema = z.object({
  access_token: z.string().min(1).max(16384), access_expires_at: z.number().int().positive(),
  session: z.object({ sid: z.string().min(1).max(256), expires_at: z.number().int().positive() }),
  user: userSchema,
});
const challengeSchema = z.object({
  require_verification: z.literal(true), flow_token: z.string().min(1).max(16384), expires_at: z.number().int().positive(),
  methods: z.array(z.object({ method: z.string().min(1).max(64), available: z.boolean(), label: z.string().max(256).optional() })).max(20),
});

const upstreamCapSiteKeySchema = z.string().trim().regex(/^[A-Za-z0-9_-]{4,128}$/);
const upstreamTurnstileSiteKeySchema = z.string().trim().regex(/^[A-Za-z0-9._-]{1,255}$/);
const upstreamCaptchaSchema = z.discriminatedUnion("provider", [
  z.object({
    provider: z.literal("turnstile"),
    site_key: upstreamTurnstileSiteKeySchema,
  }),
  z.object({
    provider: z.literal("cap"),
    origin: z.string().trim().min(1).max(255),
    site_keys: z.object({
      login: upstreamCapSiteKeySchema,
      register: upstreamCapSiteKeySchema,
      reset_password: upstreamCapSiteKeySchema,
    }),
  }),
]);
const cspUnsafeOriginPattern = /[;'"*\s\\<>]/;
const safeHttpsOriginPattern = /^https:\/\/[a-z0-9.-]+(?::[1-9][0-9]{0,4})?$/;
const validDnsLabelPattern = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/;

function isReservedOrPrivateIpv4(host: string): boolean {
  const octets = host.split(".").map(part => Number(part));
  if (octets.length !== 4 || octets.some(n => !Number.isInteger(n) || n < 0 || n > 255)) return true;
  const [a, b, c] = octets as [number, number, number, number];
  if (a === 0 || a === 10 || a === 127 || a >= 224) return true;
  if (a === 100 && b >= 64 && b <= 127) return true;
  if (a === 169 && b === 254) return true;
  if (a === 172 && b >= 16 && b <= 31) return true;
  if (a === 192 && b === 0 && (c === 0 || c === 2)) return true;
  if (a === 192 && b === 168) return true;
  if (a === 198 && (b === 18 || b === 19 || (b === 51 && c === 100))) return true;
  if (a === 203 && b === 0 && c === 113) return true;
  return false;
}

function normalizeUpstreamCapOrigin(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed || cspUnsafeOriginPattern.test(trimmed)) {
    throw Object.assign(new Error("账号服务响应无效"), { status: 502 });
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw Object.assign(new Error("账号服务响应无效"), { status: 502 });
  }
  if (
    parsed.protocol !== "https:" ||
    parsed.origin !== trimmed ||
    parsed.username ||
    parsed.password ||
    parsed.search ||
    parsed.hash ||
    parsed.pathname !== "/" ||
    !safeHttpsOriginPattern.test(parsed.origin) ||
    cspUnsafeOriginPattern.test(parsed.origin)
  ) {
    throw Object.assign(new Error("账号服务响应无效"), { status: 502 });
  }
  const ipKind = isIP(parsed.hostname);
  if (ipKind === 0) {
    const labels = parsed.hostname.split(".");
    const tld = labels[labels.length - 1] ?? "";
    if (labels.length < 2 || labels.some(label => !validDnsLabelPattern.test(label)) || /^\d+$/.test(tld)) {
      throw Object.assign(new Error("账号服务响应无效"), { status: 502 });
    }
  } else if (ipKind !== 4 || isReservedOrPrivateIpv4(parsed.hostname)) {
    throw Object.assign(new Error("账号服务响应无效"), { status: 502 });
  }
  return parsed.origin;
}

function resolveUpstreamCaptchaOptions(settings: Record<string, unknown>): {
  turnstileSiteKey?: string;
  captcha?: IdentityPublicCaptcha;
} {
  if (settings.captcha !== undefined && settings.captcha !== null) {
    const parsed = upstreamCaptchaSchema.safeParse(settings.captcha);
    if (!parsed.success) {
      throw Object.assign(new Error("账号服务响应无效"), { status: 502 });
    }
    if (parsed.data.provider === "cap") {
      const origin = normalizeUpstreamCapOrigin(parsed.data.origin);
      const { login, register, reset_password: resetPassword } = parsed.data.site_keys;
      if (new Set([login, register, resetPassword]).size !== 3) {
        throw Object.assign(new Error("账号服务响应无效"), { status: 502 });
      }
      return {
        captcha: {
          provider: "cap",
          origin,
          siteKeys: { login, register, resetPassword },
        },
      };
    }
    return {
      turnstileSiteKey: parsed.data.site_key,
      captcha: {
        provider: "turnstile",
        siteKey: parsed.data.site_key,
      },
    };
  }
  if (settings.turnstile_check === true) {
    const legacySiteKey = typeof settings.turnstile_site_key === "string" ? settings.turnstile_site_key.trim() : "";
    if (!legacySiteKey) {
      throw Object.assign(new Error("账号服务暂时不可用"), { status: 503 });
    }
    const validKey = upstreamTurnstileSiteKeySchema.safeParse(legacySiteKey);
    if (!validKey.success) {
      throw Object.assign(new Error("账号服务响应无效"), { status: 502 });
    }
    return { turnstileSiteKey: validKey.data };
  }
  return {};
}

export function createNewApiIdentityProvider({ baseUrl, verifyPath = "/api/user/login/2fa", fetchRequest = fetch, partnerSigner }: {
  baseUrl: string; verifyPath?: NewApiVerifyPath; fetchRequest?: typeof fetch;
  // 站点实现 Coda 合作站点协议时的伙伴客户端；`pts_` 会话凭据经它签名调用，未配置时这类凭据一律 503。
  partnerSigner?: PartnerSigner;
}): SiteModelProvider {
  if (!(newApiVerifyPaths as readonly string[]).includes(verifyPath)) throw new Error("站点双重验证路径必须是 /api/user/login/2fa 或 /api/user/login/verify");
  const url = new URL(baseUrl);
  if (url.username || url.password || url.search || url.hash || url.pathname !== "/" ||
    (url.protocol !== "https:" && !(url.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname)))) {
    throw new Error("账号站点须为 HTTPS 站点根地址；本机调试可使用 HTTP");
  }
  const issuer = url.origin;
  // 单个 provider 实例内按上游 self.id 串行完整令牌生命周期；键不是 accessToken，也不写入日志。
  // ACT: 只覆盖同一进程内的调用；多进程/多实例部署不共享此锁，需要外部协调。
  const relayQueues = new Map<string, Promise<unknown>>();

  function serialize<T>(key: string, task: () => Promise<T>): Promise<T> {
    const previous = relayQueues.get(key) ?? Promise.resolve();
    // 前一个任务失败不能中断后续排队；这里只等待结算，错误由各自调用方处理。
    const run = previous.then(task, task);
    const settled = run.catch(() => {});
    relayQueues.set(key, settled);
    void settled.then(() => { if (relayQueues.get(key) === settled) relayQueues.delete(key); });
    return run;
  }

  function parse<T>(schema: z.ZodType<T>, value: unknown): T {
    const result = schema.safeParse(value);
    if (!result.success) throw Object.assign(new Error("账号服务响应无效"), { status: 502 });
    return result.data;
  }

  function profile(value: unknown): IdentityProfile {
    const user = parse(userSchema, value);
    if (user.status !== undefined && user.status !== 1) throw Object.assign(new Error("账号已停用"), { status: 401 });
    return { issuer, subject: String(user.id), username: user.username, displayName: user.display_name || user.username };
  }

  // 按唯一任务名精确查找：search 是 LIKE 匹配，结果必须再按全名过滤，且只处理同名记录。
  // 只取一页；若上游 total 大于本页条数，说明还有页外记录，不能把本页当全集。
  async function findRelayTokens(credentials: IdentityCredentials, name: string) {
    const target = new URL("/api/token/search", issuer);
    target.searchParams.set("keyword", name);
    target.searchParams.set("p", "1");
    target.searchParams.set("size", "100");
    const { data } = await request(target.pathname + target.search, { credentials });
    const page = parse(relayTokenPageSchema, data);
    const items = page.items.filter(item => item.name === name).sort((left, right) => right.id - left.id);
    // ACT: 有界单页；同名令牌超过一页（或上游关键字匹配超过一页）时拒绝继续，不无限翻页，
    // 避免拿部分结果当全集去复用或清理。由调用方带 pendingRelayName 如实拒绝。
    if (page.total > page.items.length) {
      throw relayFailure("同名内部令牌超出单页查询范围，需先人工清理", 409, {
        pendingRelayName: name, pendingTotal: page.total, pageItems: page.items.length,
      });
    }
    return items;
  }

  async function readRelayTokenKey(credentials: IdentityCredentials, id: number) {
    const key = parse(relayTokenKeySchema, (await request(`/api/token/${id}/key`, { credentials, method: "POST" })).data);
    return key.key;
  }

  // 新建与复用共用同一判定：启用、未开启额度查询、真实正额度、严格单模型、非无限、非跨组及匹配分组。
  function matchesRelayToken(token: RelayTokenRecord, modelId: string, group = "") {
    return token.status === 1 &&
      token.allow_user_quota_query !== true &&
      token.unlimited_quota === false &&
      token.cross_group_retry === false &&
      token.model_limits_enabled === true &&
      token.model_limits === modelId &&
      (!group || token.group === group) &&
      Number.isSafeInteger(token.remain_quota) && token.remain_quota > 0;
  }

  // 复用还要满足：仍在有效期内、未超过允许上限、且不超过本次请求的有效期。
  function reusableRelayToken(token: RelayTokenRecord, modelId: string, expiresAt: number, now: number, group = "") {
    const tokenExpiresAt = token.expired_time * 1000;
    return matchesRelayToken(token, modelId, group) && tokenExpiresAt > now &&
      tokenExpiresAt <= expiresAt && tokenExpiresAt - now <= relayTokenMaxTtlMs;
  }

  const explicitSessionAuthFailureCodes = new Set([
    "UNAUTHORIZED",
    "UNAUTHENTICATED",
    "INVALID_TOKEN",
    "TOKEN_EXPIRED",
    "REFRESH_TOKEN_EXPIRED",
    "REFRESH_TOKEN_INVALID",
    "SESSION_EXPIRED",
    "SESSION_INVALID",
    "SESSION_REVOKED",
    "USER_DISABLED",
    "USER_BANNED",
    "USER_NOT_FOUND",
  ]);
  const explicitSessionAuthFailureMessagePattern =
    /(?:无权进行此操作|未登录|请先登录|登录已(?:过期|失效)|会话已(?:过期|失效)|会话无效|(?:刷新)?令牌(?:无效|已过期|已失效)|(?:access|refresh)[\s_-]*token\s*(?:无效|已过期|invalid|expired)|token\s*(?:无效|已过期|invalid|expired)|(?:invalid|expired)\s+(?:(?:access|refresh)[\s_-]*)?(?:token|session)|用户已被封禁|账号已(?:停用|封禁|禁用)|用户不存在)/i;

  function isExplicitSessionAuthFailure(code: string, message: string): boolean {
    const normalizedCode = code.trim().toUpperCase();
    if (normalizedCode && explicitSessionAuthFailureCodes.has(normalizedCode)) return true;
    return explicitSessionAuthFailureMessagePattern.test(message.trim());
  }

  async function readOptionalMetadataEndpoint(path: string, credentials: IdentityCredentials, allowMissingForPartner = false) {
    const result = await send(path, { credentials });
    if (result.status === 404 && (!isPartnerSession(credentials.accessToken) || allowMissingForPartner)) return null;
    if (!result.ok) {
      const status = result.status >= 500 ? 503 : result.status === 429 ? 429 : result.status === 401 ? 401 : 502;
      throw Object.assign(
        new Error(status === 429 ? "请求过于频繁，请稍后再试" : status === 401 ? "账号服务拒绝请求，请检查账号及验证信息" : "账号服务暂时不可用"),
        { status, httpStatus: result.status },
      );
    }
    if (!result.parsed || !result.success) {
      if (result.parsed && isExplicitSessionAuthFailure(result.code, result.message)) {
        throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401, httpStatus: result.status });
      }
      throw Object.assign(new Error("账号服务响应无效"), { status: 502, httpStatus: result.status });
    }
    return result;
  }

  // 解析模型在当前站点与当前用户下的有效渠道分组（如 AITREEZ 将 default 排除并按 GPT-Plus / 生图专用等分组路由）。
  async function resolveRelayTokenGroup(credentials: IdentityCredentials, userGroup: string | undefined, modelId: string) {
    const [pricingResult, groupsResult] = await Promise.all([
      readOptionalMetadataEndpoint("/api/pricing", credentials),
      readOptionalMetadataEndpoint("/api/user/self/groups", credentials),
    ]);
    const parsedPricing = pricingResult?.ok && pricingResult.parsed && pricingResult.success
      ? pricingEnvelopeSchema.safeParse(pricingResult.raw) : undefined;
    const pricingList = parsedPricing?.success ? parsedPricing.data.data : undefined;
    if (!pricingList?.length) return "";
    const enableGroups = pricingList.find(item => item.model_name === modelId)?.enable_groups?.map(group => group.trim()).filter(Boolean) ?? [];
    if (!enableGroups.length) return "";
    const usableMap = groupsResult?.ok && groupsResult.parsed && groupsResult.success
      ? parseUserGroupsMap(groupsResult.data) : {};
    const hasUsableMap = Object.keys(usableMap).length > 0;
    const parsedGroupsEnvelope = groupsResult?.ok && groupsResult.parsed && groupsResult.success
      ? userGroupsEnvelopeSchema.safeParse(groupsResult.raw) : undefined;
    const rawCodaGroups = (parsedPricing?.success ? parsedPricing.data.coda_usable_groups : undefined)
      ?? (parsedGroupsEnvelope?.success ? parsedGroupsEnvelope.data.coda_usable_groups : undefined);
    const defaultGroup = userGroup || "default";
    const isUsableGroup = (group: string) => group !== "auto" && typeof usableMap[group]?.ratio !== "string";
    const groupRatioOf = (group: string, fallback: number) => readNumericRatio(usableMap[group]?.ratio) ?? fallback;

    if (rawCodaGroups != null) {
      const codaGroups = rawCodaGroups.map(group => group.trim()).filter(Boolean);
      const allowed = codaGroups.filter(group => isUsableGroup(group) && enableGroups.includes(group) && (!hasUsableMap || group in usableMap) && groupRatioOf(group, 0) < 999);
      if (!allowed.length) throw relayFailure("所选模型所属分组未在当前站点对 CODA 开放", 403);
      const nonSubscription = allowed.filter(group => usableMap[group]?.subscription_only !== true);
      return nonSubscription[0] ?? allowed[0]!;
    }

    if (isUsableGroup(defaultGroup) && enableGroups.includes(defaultGroup) && usableMap[defaultGroup]?.subscription_only !== true && groupRatioOf(defaultGroup, 1) < 999) {
      return "";
    }
    const standard = enableGroups.filter(group => isUsableGroup(group) && group in usableMap && usableMap[group]?.subscription_only !== true &&
      groupRatioOf(group, 1) > 0 && groupRatioOf(group, 1) < 999)
      .sort((left, right) => groupRatioOf(left, 999) - groupRatioOf(right, 999));
    if (standard.length) return standard[0]!;
    const fallback = enableGroups.filter(group => isUsableGroup(group) && group in usableMap && groupRatioOf(group, 0) < 999);
    return fallback[0] ?? enableGroups.find(isUsableGroup) ?? "";
  }

  // 并行读取站点 `/api/pricing` 与 `/api/user/self/groups`；两者参与模型过滤，属于授权输入，不缓存。仅上游返回 404（旧站未实现）时为 null。
  // 伙伴会话另读分组级端点声明（只决定用哪个端点调，不是授权输入，可短缓存）。
  async function fetchModelMetadataSources(credentials: IdentityCredentials) {
    const [pricingResult, groupsResult, groupEndpoints] = await Promise.all([
      readOptionalMetadataEndpoint("/api/pricing", credentials),
      readOptionalMetadataEndpoint("/api/user/self/groups", credentials),
      isPartnerSession(credentials.accessToken) ? readGroupEndpoints(credentials) : Promise.resolve(undefined),
    ]);
    return { pricingResult, groupsResult, ...(groupEndpoints ? { groupEndpoints } : {}) };
  }

  // ACT: 按会话值摘要在进程内缓存 60 秒、最多 512 项；会话轮换后自然换键。多进程各自缓存，水平扩展时可改共享缓存。
  // 仅站点明确未实现（404）时回退模型级声明并短缓存；其他错误按协议失败且不写负缓存。
  const groupEndpointsCache = new Map<string, { at: number; value: GroupEndpoints | null }>();
  async function readGroupEndpoints(credentials: IdentityCredentials): Promise<GroupEndpoints | undefined> {
    const key = createHash("sha256").update(credentials.accessToken).digest("hex");
    const cached = groupEndpointsCache.get(key);
    if (cached && Date.now() - cached.at < 60_000) return cached.value ?? undefined;
    const result = await readOptionalMetadataEndpoint(`${partnerApiPrefix}/models/endpoints`, credentials, true);
    let value: GroupEndpoints | null = null;
    if (result !== null) {
      const parsed = groupEndpointsSchema.safeParse(result.data);
      if (!parsed.success) throw Object.assign(new Error("账号服务响应无效"), { status: 502, httpStatus: result.status });
      value = parsed.data.groups;
    }
    if (groupEndpointsCache.size >= 512) groupEndpointsCache.delete(groupEndpointsCache.keys().next().value!);
    groupEndpointsCache.set(key, { at: Date.now(), value });
    return value ?? undefined;
  }

  // 解析站点 `/api/pricing` 与 `/api/user/self/groups` 的分类、分组和价格倍率；上游未实现时静默降级。
  async function resolveModelMetadata(
    sources: Awaited<ReturnType<typeof fetchModelMetadataSources>>,
    userGroup: string | undefined,
    modelIds: readonly string[],
    options?: {
      strictCatalogMode?: boolean;
      fullCatalog?: boolean;
      categoryGroups?: Record<string, string[]>;
    },
  ): Promise<{
    modelIds: string[];
    modelMetadata?: Record<string, SiteModelMetadata>;
    catalog?: Pick<SiteModelCatalog, "groups" | "categories" | "categoryGroups" | "unresolvedModels">;
    // 仅站点租户实时权益路径填写：站点返回的 coda_usable_groups（null 为未配置上限），供后台观察记录。
    codaUsableGroups?: string[] | null;
  }> {
    const strictCatalogMode = options?.strictCatalogMode === true;
    const fullCatalogMode = options?.fullCatalog === true;
    const savedCategoryGroups = options?.categoryGroups ?? {};
    try {
      const { pricingResult, groupsResult } = sources;
      // 分组级声明优先（只含该分组背后渠道的端点），缺失时用 `/api/pricing` 的模型级并集。
      const endpointsFor = (item: PricingItem, group: string | undefined) =>
        parseEndpointMetadata((group ? sources.groupEndpoints?.[group]?.[item.model_name] : undefined) ?? item.supported_endpoint_types);
      const parsedPricing = pricingResult?.ok && pricingResult.parsed && pricingResult.success
        ? pricingEnvelopeSchema.safeParse(pricingResult.raw) : undefined;
      const parsedGroupsEnvelope = groupsResult?.ok && groupsResult.parsed && groupsResult.success
        ? userGroupsEnvelopeSchema.safeParse(groupsResult.raw) : undefined;
      const rawCodaGroups = parsedPricing?.success ? parsedPricing.data.coda_usable_groups : undefined;
      const fallbackCodaGroups = parsedGroupsEnvelope?.success ? parsedGroupsEnvelope.data.coda_usable_groups : undefined;
      const configuredCodaGroups = rawCodaGroups ?? fallbackCodaGroups;
      if (!parsedPricing?.success || parsedPricing.data.data == null || (!strictCatalogMode && !fullCatalogMode && parsedPricing.data.data.length === 0)) {
        if (strictCatalogMode || fullCatalogMode || (configuredCodaGroups != null && configuredCodaGroups.length === 0)) return { modelIds: [] };
        return { modelIds: [...modelIds] };
      }
      const pricingData = parsedPricing.data;
      const byName = new Map(pricingData.data!.map(item => [item.model_name, item]));
      const rawHierarchy = pricingData.group_hierarchy ?? (parsedGroupsEnvelope?.success ? parsedGroupsEnvelope.data.hierarchy : undefined);
      const categoriesById = new Map((rawHierarchy?.categories ?? []).map(item => [
        item.id,
        { name: item.name.trim(), order: typeof item.order === "number" ? item.order : undefined },
      ]));
      const assignments = rawHierarchy?.assignments ?? {};
      const vendorsById = new Map((pricingData.vendors ?? []).map(item => [item.id, item.name.trim()]));
      const vendorOf = (item: PricingItem) =>
        item.vendor_id !== undefined && item.vendor_id !== null ? vendorsById.get(item.vendor_id) : undefined;
      const groupRatioMap = pricingData.group_ratio ?? {};
      const subscriptionSet = new Set(pricingData.subscription_groups ?? []);
      const userGroups = groupsResult?.ok && groupsResult.parsed && groupsResult.success
        ? parseUserGroupsMap(groupsResult.data) : {};
      const hasUserGroups = Object.keys(userGroups).length > 0;
      const defaultGroup = userGroup || "default";
      const isAutoGroup = (group: string) => group === "auto" || typeof userGroups[group]?.ratio === "string";
      const isSubscription = (group: string) => subscriptionSet.has(group) || userGroups[group]?.subscription_only === true;
      const readGroupRatio = (group: string): number | undefined => {
        if (isSubscription(group) || isAutoGroup(group)) return undefined;
        return readNumericRatio(userGroups[group]?.ratio) ?? readNumericRatio(groupRatioMap[group]);
      };
      const knownNonAutoGroups = [...new Set([
        ...Object.keys(userGroups),
        ...Object.keys(pricingData.usable_group ?? {}),
        ...Object.keys(groupRatioMap),
      ])].filter(group => group && !isAutoGroup(group));
      const codaGroups = configuredCodaGroups ? configuredCodaGroups.map(group => group.trim()).filter(Boolean) : undefined;
      const expandEnableGroups = (item: PricingItem) => {
        const raw = (item.enable_groups ?? []).map(group => group.trim()).filter(Boolean);
        return raw.includes("all")
          ? [...new Set([...raw.filter(g => g !== "all"), ...knownNonAutoGroups])].filter(g => !isAutoGroup(g))
          : raw.filter(g => !isAutoGroup(g));
      };
      const resolveGroupCategoryOrder = (group: string | undefined): number | undefined => {
        if (!group) return undefined;
        const categoryId = assignments[group];
        return categoryId ? categoriesById.get(categoryId)?.order : undefined;
      };

      if (fullCatalogMode) {
        const allGroupIds = new Set<string>();
        for (const raw of [
          ...Object.keys(groupRatioMap),
          ...Object.keys(pricingData.usable_group ?? {}),
          ...Object.keys(userGroups),
          ...(pricingData.subscription_groups ?? []),
          ...Object.keys(assignments),
        ]) {
          const group = raw.trim();
          if (group && group !== "all") allGroupIds.add(group);
        }
        for (const item of pricingData.data!) {
          for (const raw of item.enable_groups ?? []) {
            const group = raw.trim();
            if (group && group !== "all") allGroupIds.add(group);
          }
        }
        const nonAutoAllGroups = [...allGroupIds].filter(group => !isAutoGroup(group));
        const expandFullEnableGroups = (item: PricingItem): string[] => {
          const raw = (item.enable_groups ?? []).map(group => group.trim()).filter(Boolean);
          return raw.includes("all")
            ? [...new Set([...raw.filter(g => g !== "all"), ...nonAutoAllGroups])]
            : [...new Set(raw)];
        };
        const groupModels = new Map<string, Set<string>>();
        for (const id of allGroupIds) groupModels.set(id, new Set());

        const fullModelIds: string[] = [];
        const result: Record<string, SiteModelMetadata> = {};
        for (const modelId of modelIds) {
          fullModelIds.push(modelId);
          const item = byName.get(modelId);
          if (!item) {
            result[modelId] = {
              category: uncategorizedCategoryName,
              group: "base",
              groups: [],
              pricing: {
                unsupportedReason: "上游未提供该模型的价格倍率",
                quotaType: 0,
                rawQuotaType: null,
                groupRatio: 1,
                currency: "积分",
              },
            };
            continue;
          }
          const enableGroups = expandFullEnableGroups(item);
          for (const group of enableGroups) {
            if (!groupModels.has(group)) groupModels.set(group, new Set());
            groupModels.get(group)!.add(modelId);
          }
          const groupRatios: Record<string, number> = {};
          for (const group of enableGroups) {
            const ratio = readGroupRatio(group);
            if (typeof ratio === "number" && Number.isFinite(ratio) && ratio > 0) {
              groupRatios[group] = ratio;
            }
          }
          const nonSubNonAuto = enableGroups.filter(group => !isAutoGroup(group) && !isSubscription(group));
          const primaryGroup = nonSubNonAuto[0] ?? enableGroups[0] ?? "base";
          const vendor = vendorOf(item);
          const endpointMetadata = endpointsFor(item, primaryGroup);
          const category = primaryGroup !== "base" ? primaryGroup : uncategorizedCategoryName;
          const categoryOrder = primaryGroup !== "base" ? resolveGroupCategoryOrder(primaryGroup) : undefined;
          result[modelId] = {
            category,
            ...(categoryOrder !== undefined ? { categoryOrder } : {}),
            group: primaryGroup,
            groups: enableGroups,
            ...(Object.keys(groupRatios).length ? { groupRatios } : {}),
            ...(vendor ? { vendor } : {}),
            ...endpointMetadata,
            pricing: toPricing(item, 1),
          };
        }
        const groups = [...allGroupIds].map(id => {
          const categoryId = assignments[id];
          const category = categoryId ? categoriesById.get(categoryId) : undefined;
          const subscriptionOnly = isSubscription(id);
          const autoRouting = isAutoGroup(id);
          const ratio = readGroupRatio(id);
          return {
            id,
            label: id,
            ...(typeof ratio === "number" && Number.isFinite(ratio) ? { ratio } : {}),
            ...(categoryId ? { categoryId } : {}),
            ...(category ? { category: category.name, ...(category.order !== undefined ? { categoryOrder: category.order } : {}) } : {}),
            subscriptionOnly,
            ...(autoRouting ? { autoRouting: true } : {}),
            modelIds: [...(groupModels.get(id) ?? [])],
          };
        }).sort((left, right) => left.id.localeCompare(right.id));
        const categories = [...categoriesById.entries()].map(([id, item]) => ({
          id,
          name: item.name,
          ...(item.order !== undefined ? { order: item.order } : {}),
        })).sort((left, right) => (left.order ?? Infinity) - (right.order ?? Infinity) || left.name.localeCompare(right.name, "zh-CN"));
        return {
          modelIds: fullModelIds,
          modelMetadata: result,
          catalog: { groups, categories, categoryGroups: [], unresolvedModels: [] },
        };
      }

      if (strictCatalogMode) {
        const allGroupIds = new Set<string>([
          ...Object.keys(groupRatioMap),
          ...Object.keys(pricingData.usable_group ?? {}),
          ...Object.keys(userGroups),
        ]);
        for (const item of pricingData.data!) {
          for (const group of item.enable_groups ?? []) {
            if (group !== "all") allGroupIds.add(group);
          }
        }
        const selectableGroups = [...allGroupIds].filter(group => {
          const ratio = readGroupRatio(group);
          return !!group && !isAutoGroup(group) && !isSubscription(group) &&
            (codaGroups === undefined || codaGroups.includes(group)) &&
            (!hasUserGroups || group in userGroups) &&
            typeof ratio === "number" && Number.isFinite(ratio) && ratio > 0 && ratio < 999;
        });
        const selectableSet = new Set(selectableGroups);
        const categoryKey = (group: string) => {
          const categoryId = assignments[group];
          return categoryId && categoriesById.has(categoryId) ? categoryId : "";
        };
        const categoryRank = (key: string) => key ? (categoriesById.get(key)?.order ?? Number.MAX_SAFE_INTEGER - 1) : Number.MAX_SAFE_INTEGER;
        const byCategory = (left: string, right: string) => categoryRank(left) - categoryRank(right) || left.localeCompare(right);

        // 1) 参与目录的模型：在令牌可用模型内、基础价格有效、至少有一个可选分组。
        const usableByModel = new Map<string, string[]>();
        const groupModels = new Map<string, Set<string>>();
        for (const modelId of modelIds) {
          const item = byName.get(modelId);
          if (!item || !basePriceValid(item)) continue;
          const usable = expandEnableGroups(item).filter(group => selectableSet.has(group));
          if (!usable.length) continue;
          usableByModel.set(modelId, usable);
          for (const group of usable) {
            if (!groupModels.has(group)) groupModels.set(group, new Set());
            groupModels.get(group)!.add(modelId);
          }
        }
        // 2) 全局冲突图：两个分组只要共享任一模型就互斥，跨分类同样适用。
        const conflicts = new Map([...groupModels.keys()].map(group => [group, new Set<string>()]));
        for (const usable of usableByModel.values()) {
          for (const left of usable) for (const right of usable) if (left !== right) conflicts.get(left)!.add(right);
        }
        // 3) 按分类整理选项；先到先得地启用：分类顺序 → 组内顺序（已保存按保存顺序，未保存按下方默认顺序）。
        const optionsByCategory = new Map<string, string[]>();
        for (const group of groupModels.keys()) {
          const key = categoryKey(group);
          optionsByCategory.set(key, [...(optionsByCategory.get(key) ?? []), group]);
        }
        const enabled = new Set<string>();
        // 已保存但分类下已无任何可选分组的分类也要出报告，让管理员看到并移除失效的保存值。
        const categoryIds = [...new Set([
          ...optionsByCategory.keys(),
          ...Object.keys(savedCategoryGroups).filter(key => savedCategoryGroups[key]?.length),
        ])].sort(byCategory);
        const categoryGroups: SiteCatalogCategoryGroup[] = categoryIds.map(categoryId => {
          const optionIds = (optionsByCategory.get(categoryId) ?? [])
            .sort((l, r) => readGroupRatio(l)! - readGroupRatio(r)! || l.localeCompare(r));
          const saved = Object.hasOwn(savedCategoryGroups, categoryId) ? [...new Set(savedCategoryGroups[categoryId])] : undefined;
          // 已保存的分类（含空数组）严格按保存值，冲突项记入 conflictGroups；
          // 未保存的分类自动启用：同分类内冲突分组越少越先（专用子分组先于聚合分组），再按倍率、id，
          // 与已启用分组冲突的直接跳过，不算冲突报告。
          const sameCategoryConflicts = (group: string) => [...conflicts.get(group)!].filter(other => optionIds.includes(other)).length;
          const requested = saved ?? [...optionIds].sort((l, r) =>
            sameCategoryConflicts(l) - sameCategoryConflicts(r) || readGroupRatio(l)! - readGroupRatio(r)! || l.localeCompare(r));
          const selectedGroups: string[] = [];
          const conflictGroups: string[] = [];
          for (const group of requested) {
            if (!optionIds.includes(group)) continue;
            if ([...conflicts.get(group)!].some(other => enabled.has(other))) {
              if (saved) conflictGroups.push(group);
              continue;
            }
            enabled.add(group);
            selectedGroups.push(group);
          }
          const category = categoriesById.get(categoryId);
          return {
            categoryId,
            name: category?.name ?? uncategorizedCategoryName,
            ...(category?.order !== undefined ? { order: category.order } : {}),
            selectedGroups,
            invalidGroups: saved?.filter(group => !optionIds.includes(group)) ?? [],
            conflictGroups,
            modelCount: new Set(optionIds.flatMap(group => [...groupModels.get(group)!])).size,
            options: optionIds.map(id => ({
              id,
              label: id,
              ratio: readGroupRatio(id)!,
              modelCount: groupModels.get(id)!.size,
              conflicts: [...conflicts.get(id)!].sort(),
            })),
          };
        });
        // 4) 启用分组两两不重叠，所以每个模型至多命中一个启用分组，它就是该模型的计费分组。
        const filteredModelIds: string[] = [];
        const result: Record<string, SiteModelMetadata> = {};
        const unresolvedModels: SiteModelCatalog["unresolvedModels"] = [];
        for (const [modelId, usable] of usableByModel) {
          const group = usable.find(candidate => enabled.has(candidate));
          if (!group) {
            unresolvedModels.push({
              modelId,
              categoryId: usable.map(categoryKey).sort(byCategory)[0]!,
              reason: `所属计费分组（${usable.join("、")}）均未启用`,
            });
            continue;
          }
          const item = byName.get(modelId)!;
          const ratio = readGroupRatio(group)!;
          const categoryOrder = resolveGroupCategoryOrder(group);
          const vendor = vendorOf(item);
          const endpointMetadata = endpointsFor(item, group);
          filteredModelIds.push(modelId);
          result[modelId] = {
            category: group,
            ...(categoryOrder !== undefined ? { categoryOrder } : {}),
            group,
            groups: [group],
            groupRatios: { [group]: ratio },
            ...(vendor ? { vendor } : {}),
            ...endpointMetadata,
            pricing: toPricing(item, ratio),
          };
        }
        const groups = selectableGroups.map(id => {
          const categoryId = assignments[id];
          const category = categoryId ? categoriesById.get(categoryId) : undefined;
          return {
            id,
            label: id,
            ratio: readGroupRatio(id)!,
            ...(categoryId ? { categoryId } : {}),
            ...(category ? { category: category.name, ...(category.order !== undefined ? { categoryOrder: category.order } : {}) } : {}),
            subscriptionOnly: false,
            modelIds: [...(groupModels.get(id) ?? [])],
          };
        }).sort((left, right) => left.id.localeCompare(right.id));
        const categories = [...categoriesById.entries()].map(([id, item]) => ({
          id,
          name: item.name,
          ...(item.order !== undefined ? { order: item.order } : {}),
        })).sort((left, right) => (left.order ?? Infinity) - (right.order ?? Infinity) || left.name.localeCompare(right.name, "zh-CN"));
        return {
          modelIds: filteredModelIds,
          ...(Object.keys(result).length ? { modelMetadata: result } : {}),
          catalog: { groups, categories, categoryGroups, unresolvedModels },
        };
      }

      // 站点租户（siteA/siteB）实时权益展示：沿用原有站点会话分组选择规则；
      // 模型同时属于多个可计价分组时，主分组沿用原模型 ID，其余分组各列一条 `<模型 ID>@<分组>` 条目，选哪条就走哪个分组。
      const filteredModelIds: string[] = [];
      const result: Record<string, SiteModelMetadata> = {};
      const realModelIds = new Set(modelIds);

      for (const modelId of modelIds) {
        const item = byName.get(modelId);
        if (!item) {
          if (codaGroups === undefined && pricingData.data!.length > 0) filteredModelIds.push(modelId);
          continue;
        }
        const enableGroups = expandEnableGroups(item);
        let candidateGroups: string[] = [];
        let primaryGroup: string | undefined;
        if (codaGroups !== undefined) {
          candidateGroups = codaGroups.filter(group =>
            !isAutoGroup(group) &&
            enableGroups.includes(group) &&
            (!hasUserGroups || group in userGroups) &&
            (readGroupRatio(group) ?? 1) < 999,
          );
          if (!candidateGroups.length) continue;
        } else {
          const availableGroups = hasUserGroups
            ? enableGroups.filter(group => group in userGroups && (readGroupRatio(group) ?? 1) < 999)
            : enableGroups.filter(group => (readGroupRatio(group) ?? 1) < 999);
          candidateGroups = availableGroups.length ? availableGroups : enableGroups;
        }

        const nonSubscriptionCandidates = candidateGroups.filter(group => !isSubscription(group));
        const subscriptionOnly = candidateGroups.length > 0 && nonSubscriptionCandidates.length === 0;
        // 倍率 0 是站点的免费分组，同样要列出「模型@分组」条目；倍率 ≥ 999 仍按原规则不列。
        const groupRatios: Record<string, number> = {};
        for (const group of nonSubscriptionCandidates) {
          const r = readGroupRatio(group);
          if (typeof r === "number" && Number.isFinite(r) && r >= 0 && r < 999) {
            groupRatios[group] = r;
          }
        }

        const nonSubscriptionAll = enableGroups.filter(group => !isSubscription(group));
        const pool = nonSubscriptionCandidates.length
          ? nonSubscriptionCandidates
          : (nonSubscriptionAll.length ? nonSubscriptionAll : candidateGroups);
        if (pool.includes(defaultGroup) && !isSubscription(defaultGroup) && (readGroupRatio(defaultGroup) ?? 999) > 0 && (readGroupRatio(defaultGroup) ?? 999) < 999) {
          primaryGroup = defaultGroup;
        } else {
          const standard = pool
            .filter(group => !isSubscription(group) && (readGroupRatio(group) ?? 0) > 0 && (readGroupRatio(group) ?? 999) < 999)
            .sort((left, right) => (readGroupRatio(left) ?? 999) - (readGroupRatio(right) ?? 999));
          primaryGroup = standard[0] ?? pool[0];
        }

        filteredModelIds.push(modelId);
        const vendor = vendorOf(item);
        const endpointMetadata = endpointsFor(item, primaryGroup);
        // 统一按条目实际所属小分组分类，避免 group_hierarchy 大分组把组内多个小分组混在同一标题下；大分组仅提供排序权重。
        const variantGroups = primaryGroup && !subscriptionOnly ? Object.keys(groupRatios).filter(group => group !== primaryGroup) : [];
        const primaryCategory = primaryGroup?.trim() || undefined;
        const primaryOrder = resolveGroupCategoryOrder(primaryCategory);
        const rawGroupRatio = !subscriptionOnly && primaryGroup
          ? readGroupRatio(primaryGroup)
          : undefined;
        const groupRatio = typeof rawGroupRatio === "number" && Number.isFinite(rawGroupRatio) && rawGroupRatio >= 0 && rawGroupRatio < 999 ? rawGroupRatio : undefined;
        const uniqueGroups = [...new Set(candidateGroups)];
        const groupEndpoints: Record<string, EndpointType[]> = {};
        for (const group of uniqueGroups) {
          groupEndpoints[group] = endpointsFor(item, group).supportedEndpoints ?? [];
        }
        result[modelId] = {
          ...(primaryCategory ? { category: primaryCategory } : {}),
          ...(primaryOrder !== undefined ? { categoryOrder: primaryOrder } : {}),
          ...(primaryGroup ? { group: primaryGroup } : {}),
          ...(uniqueGroups.length ? { groups: uniqueGroups } : {}),
          ...(Object.keys(groupRatios).length ? { groupRatios } : {}),
          ...(Object.keys(groupEndpoints).length ? { groupEndpoints } : {}),
          ...(subscriptionOnly ? { subscriptionOnly: true } : {}),
          ...(vendor ? { vendor } : {}),
          ...endpointMetadata,
          pricing: toPricing(item, groupRatio),
        };
        for (const group of variantGroups) {
          // ACT: 条目 ID 只用于区分与展示，网关按实时权益里的 upstreamModelId 与 group 路由，不解析这个字符串；与真实模型重名或超长时不列。
          const variantId = `${modelId}@${encodeURIComponent(group)}`;
          if (variantId.length > 256 || realModelIds.has(variantId) || result[variantId]) continue;
          const variantOrder = resolveGroupCategoryOrder(group);
          filteredModelIds.push(variantId);
          result[variantId] = {
            category: group,
            ...(variantOrder !== undefined ? { categoryOrder: variantOrder } : {}),
            group,
            groups: [group],
            groupRatios: { [group]: groupRatios[group]! },
            ...(vendor ? { vendor } : {}),
            ...endpointsFor(item, group),
            pricing: toPricing(item, groupRatios[group]),
            upstreamModelId: modelId,
          };
        }
      }
      return {
        modelIds: filteredModelIds,
        ...(Object.keys(result).length ? { modelMetadata: result } : {}),
        codaUsableGroups: codaGroups ? [...new Set(codaGroups)] : null,
      };
    } catch { return { modelIds: strictCatalogMode || fullCatalogMode ? [] : [...modelIds] }; }
  }

  // 站点自定义货币为积分：1 积分 = 1 美元 = 500000 quota，(quota × 2) ÷ 10^6 精确得到最多 6 位小数。
  function formatQuotaFromNewApi(rawQuota: number): string {
    const quota = BigInt(rawQuota);
    const scaled = (quota < 0n ? -quota : quota) * 2n;
    const fraction = (scaled % 1_000_000n).toString().padStart(6, "0").replace(/0+$/, "");
    const text = fraction ? `${scaled / 1_000_000n}.${fraction}` : (scaled / 1_000_000n).toString();
    return quota < 0n ? `-${text}` : text;
  }

  async function buildEntitlement(
    self: z.infer<typeof selfSchema>,
    models: z.infer<typeof userModelsSchema>,
    sources: Awaited<ReturnType<typeof fetchModelMetadataSources>>,
  ): Promise<SiteEntitlementSource> {
    const modelIds = [...new Set(models)];
    const group = self.group || "default";
    const resolved = await resolveModelMetadata(sources, self.group, modelIds);
    return {
      status: self.status === 1 ? "active" : "disabled",
      plan: { code: group, name: group },
      modelIds: resolved.modelIds,
      ...(resolved.modelMetadata ? { modelMetadata: resolved.modelMetadata } : {}),
      ...(resolved.codaUsableGroups !== undefined ? { codaUsableGroups: resolved.codaUsableGroups } : {}),
      quota: self.quota === undefined ? null : { unit: "积分", remaining: formatQuotaFromNewApi(self.quota), resetAt: null },
      manageUrl: `${issuer}/console`,
      rechargeUrl: `${issuer}/console/topup`,
    } satisfies SiteEntitlementSource;
  }

  // 先按 HTTP 状态判定：真实 404 或 2xx 且明确 record not found 才算已撤销；
  // 5xx/429/401/403 与 2xx 的其他业务失败都抛出，不能被消息文本覆盖。
  async function deleteRelayToken(credentials: IdentityCredentials, id: number) {
    if (!Number.isSafeInteger(id) || id <= 0) throw relayFailure("内部令牌标识无效", 400);
    const result = await send(`/api/token/${id}`, { credentials, method: "DELETE" });
    if (result.status === 404) return;
    if (result.ok && (result.success || /^record not found$/i.test(result.message.trim()))) return;
    throw relayFailure(result.status >= 500 ? "账号服务暂时不可用" : "内部令牌撤销失败",
      result.status >= 500 ? 503 : result.status === 429 ? 429 : result.status === 401 ? 401 : result.status === 403 ? 403 : 502);
  }

  // 逐个确认撤销，任一失败即抛出；不做无限重试，调用方保留名称与清理上下文。
  async function revokeAllRelayTokens(credentials: IdentityCredentials, records: readonly RelayTokenRecord[]) {
    for (const token of records) await deleteRelayToken(credentials, token.id);
  }

  function relayFailure(message: string, status: number, extra?: Record<string, unknown>) {
    return Object.assign(new Error(message), { status }, extra);
  }

  function withCleanupFailure(primary: unknown, cleanup: unknown) {
    const status = (primary as { status?: number } | undefined)?.status ?? 502;
    const message = primary instanceof Error ? primary.message : "内部令牌操作失败";
    return Object.assign(new Error(`${message}；同名令牌清理未完成，需按任务名重试清理`), { status, cause: primary, cleanupError: cleanup });
  }

  // 创建边界的统一待核实上下文：只补齐缺失的标记，不覆盖内部已经写入的名称或 ID。
  type RelayPending = { name: string; id?: number; unresolved: boolean };

  function withPendingContext(error: unknown, pending: RelayPending) {
    const target = error instanceof Error ? error : relayFailure("内部令牌操作失败", 502);
    const marked = target as { pendingRelayName?: string; pendingRelayId?: number };
    if (marked.pendingRelayName === undefined) marked.pendingRelayName = pending.name;
    if (pending.id !== undefined && marked.pendingRelayId === undefined) marked.pendingRelayId = pending.id;
    return target;
  }

  async function selfIdentity(credentials: IdentityCredentials) {
    return parse(selfSchema, (await requestWithSessionCredentials("/api/user/self", { credentials })).data);
  }

  async function readRelayKeyOrCleanup(credentials: IdentityCredentials, id: number, pending: RelayPending) {
    pending.unresolved = true;
    try {
      const key = await readRelayTokenKey(credentials, id);
      pending.unresolved = false;
      return key;
    } catch (error) {
      pending.unresolved = true;
      try { await deleteRelayToken(credentials, id); }
      catch (cleanup) { throw withCleanupFailure(error, cleanup); }
      // 撤销确认成功，候选已不存在，后续可按未提交处理。
      pending.unresolved = false;
      throw error;
    }
  }

  async function relayLifecycle(credentials: IdentityCredentials, input: RelayTokenInput, pending: RelayPending): Promise<RelayToken> {
    // 锁内重新读取当前用户：额度与状态以签发时刻为准，不能沿用排队前的快照。
    const self = await selfIdentity(credentials);
    if (self.status !== undefined && self.status !== 1) throw relayFailure("账号已停用", 401);
    const quota = self.quota;
    if (quota === undefined || !Number.isSafeInteger(quota) || quota <= 0) throw relayFailure("站点未返回可用额度，暂不能签发内部令牌", 403);
    const now = Date.now();
    const expiredTime = Math.floor(input.expiresAt / 1000);
    if (Math.floor(now / 1000) >= expiredTime) throw relayFailure("内部令牌有效期过短", 400);
    const tokenGroup = await resolveRelayTokenGroup(credentials, self.group, input.modelId);

    const existing = await findRelayTokens(credentials, input.name);
    const reusable = existing.find(token => reusableRelayToken(token, input.modelId, input.expiresAt, now, tokenGroup));
    if (reusable) {
      // 其他同名记录（含其他有效重复项）先全部撤销，不能只返回其中一条。
      pending.unresolved = true;
      pending.id = reusable.id;
      try { await revokeAllRelayTokens(credentials, existing.filter(token => token.id !== reusable.id)); }
      catch (error) { throw withCleanupFailure(relayFailure("同名内部令牌存在重复记录，未能清理", 502), error); }
      pending.unresolved = false;
      const key = await readRelayKeyOrCleanup(credentials, reusable.id, pending);
      // 返回前用当前时间再次确认，避免在读取 key 期间过期。
      if (reusable.expired_time * 1000 > Date.now()) return { id: reusable.id, key, expiresAt: reusable.expired_time * 1000 };
      pending.unresolved = true;
      await deleteRelayToken(credentials, reusable.id);
      pending.unresolved = false;
    }

    // 只复用确认匹配的记录；其余同名记录必须确认撤销后才能创建。
    pending.id = undefined;
    pending.unresolved = true;
    await revokeAllRelayTokens(credentials, existing);
    // 提交本身可能已到达上游，保持待核实直到拿到明确结果。
    pending.unresolved = true;
    try {
      await request("/api/token/", { credentials, failureStatus: 400, body: {
        name: input.name, expired_time: expiredTime, remain_quota: quota, unlimited_quota: false,
        model_limits_enabled: true, model_limits: input.modelId, cross_group_retry: false, allow_user_quota_query: false,
        ...(tokenGroup ? { group: tokenGroup } : {}),
      } });
    } catch (error) {
      // 只按上游真实 HTTP 4xx（429 除外）认定明确拒绝；HTTP 200 + success:false 的业务失败
      // （映射后的 status 是 400）仍可能已创建或状态未知，必须保持待核实。
      const httpStatus = (error as { httpStatus?: number } | undefined)?.httpStatus;
      if (httpStatus !== undefined && httpStatus >= 400 && httpStatus < 500 && httpStatus !== 429) pending.unresolved = false;
      throw error;
    }

    let createdRecords: RelayTokenRecord[];
    try { createdRecords = await findRelayTokens(credentials, input.name); }
    catch (error) {
      // 无法取得 ID 时保留真实状态与非敏感任务名；下一次同名校验会先处理已有记录，不盲目重发。
      const causeStatus = (error as { status?: number } | undefined)?.status;
      const status = causeStatus !== undefined && causeStatus >= 400 && causeStatus < 600 ? causeStatus : 502;
      throw relayFailure("内部令牌签发后状态未知，需按任务名核实后再试", status, { pendingRelayName: input.name, cause: error });
    }
    const created = createdRecords.find(token =>
      matchesRelayToken(token, input.modelId, tokenGroup) && token.remain_quota === quota &&
      token.expired_time === expiredTime && token.expired_time * 1000 <= input.expiresAt);
    if (!created) {
      if (!createdRecords.length) {
        // 空结果不等于“已确认没有遗留”：提交可能成功但尚未可见，必须标记待核实。
        throw relayFailure("内部令牌签发后未查到记录，需按任务名核实", 502, { pendingRelayName: input.name });
      }
      try { await revokeAllRelayTokens(credentials, createdRecords); }
      catch (error) { throw withCleanupFailure(relayFailure("站点未按内部令牌约束签发", 502), error); }
      pending.unresolved = false;
      throw relayFailure("站点未按内部令牌约束签发", 502);
    }
    pending.id = created.id;
    try { await revokeAllRelayTokens(credentials, createdRecords.filter(token => token.id !== created.id)); }
    catch (error) { throw withCleanupFailure(relayFailure("同名内部令牌存在重复记录，未能清理", 502), error); }

    const key = await readRelayKeyOrCleanup(credentials, created.id, pending);
    // 返回前用当前时间确认有效期，过期即撤销，不交出不可用 key。
    if (created.expired_time * 1000 <= Date.now()) {
      pending.unresolved = true;
      try { await deleteRelayToken(credentials, created.id); }
      catch (cleanup) { throw withCleanupFailure(relayFailure("内部令牌签发后已过期", 502), cleanup); }
      pending.unresolved = false;
      throw relayFailure("内部令牌签发后已过期，请重试", 502);
    }
    pending.unresolved = false;
    return { id: created.id, key, expiresAt: created.expired_time * 1000 };
  }

  async function createRelayToken(credentials: IdentityCredentials, input: RelayTokenInput): Promise<RelayToken> {
    if (!relayTokenNamePattern.test(input.name)) throw relayFailure("内部令牌名称无效", 400);
    // model_limits 是逗号分隔列表，模型 ID 不能含逗号或空白。
    if (!input.modelId || input.modelId.length > 256 || /[,\s]/.test(input.modelId)) throw relayFailure("内部令牌模型无效", 400);
    const now = Date.now();
    if (!Number.isSafeInteger(input.expiresAt) || input.expiresAt <= now || input.expiresAt - now > relayTokenMaxTtlMs) {
      throw relayFailure("内部令牌有效期必须为未来 60 分钟内", 400);
    }
    // 串行键用上游 self.id，只保证同进程内按用户串行；ACT: 不承诺多进程，也不跨站点共享。
    // ACT: 同一用户并发仍可能触及 NewAPI search 限流（默认 10 次/分钟），此时如实抛 429，不自动重试。
    const subject = await selfIdentity(credentials);
    const pending: RelayPending = { name: input.name, unresolved: false };
    try {
      return await serialize(`relay:${subject.id}`, () => relayLifecycle(credentials, input, pending));
    } catch (error) {
      // 统一在创建边界补齐待核实名称/ID；内部已写入的标记不覆盖。
      if (pending.unresolved) throw withPendingContext(error, pending);
      throw error;
    }
  }

  // 撤销同样按用户串行，并幂等：真实 404 或明确的 record not found 视为已撤销。
  async function revokeRelayToken(credentials: IdentityCredentials, id: number): Promise<void> {
    if (!Number.isSafeInteger(id) || id <= 0) throw relayFailure("内部令牌标识无效", 400);
    const subject = await selfIdentity(credentials);
    await serialize(`relay:${subject.id}`, async () => { await deleteRelayToken(credentials, id); });
  }

  // 名称级确认必须精确检索完整候选集合并逐条撤销；单页不完整或任一删除失败都保留未决。
  async function revokeRelayTokensByName(credentials: IdentityCredentials, name: string) {
    if (!relayTokenNamePattern.test(name)) throw relayFailure("内部令牌名称无效", 400);
    const subject = await selfIdentity(credentials);
    await serialize(`relay:${subject.id}`, async () => {
      const records = await findRelayTokens(credentials, name);
      await revokeAllRelayTokens(credentials, records);
    });
  }

  // 缓存在进程内存中：同一站点令牌 ID 的完整 sk- 密钥不会改变，避免重复触发上游 /api/token/:id/key 的严格频控。
  const tokenKeyCache = new Map<string, string>();

  function rememberTokenKey(cacheKey: string, fullKey: string) {
    if (tokenKeyCache.size >= 512 && !tokenKeyCache.has(cacheKey)) {
      const oldest = tokenKeyCache.keys().next().value;
      if (oldest !== undefined) tokenKeyCache.delete(oldest);
    }
    tokenKeyCache.set(cacheKey, fullKey);
  }

  function bridgedKeyMatchesItem(bridgedApiKey: string | undefined, itemKey: string | null | undefined): boolean {
    if (!bridgedApiKey || !itemKey) return false;
    const rawBridged = bridgedApiKey.replace(/^sk-/, "");
    const maskedBridged = rawBridged.length > 8 ? `${rawBridged.slice(0, 4)}**********${rawBridged.slice(-4)}` : "";
    return itemKey === rawBridged || itemKey === bridgedApiKey || (Boolean(maskedBridged) && itemKey === maskedBridged);
  }

  function extractTokenGroups(item: SiteTokenItem): string[] {
    if (Array.isArray(item.groups) && item.groups.length > 0) {
      return item.groups.map(g => g.trim()).filter(Boolean);
    }
    return item.group?.trim() ? [item.group.trim()] : [];
  }

  function matchesSiteGroupToken(item: SiteTokenItem, targetGroup: string, modelId: string): boolean {
    if (item.name?.startsWith("ssoGroup:") || item.status !== 1) return false;
    if (item.expired_time !== -1 && item.expired_time * 1000 <= Date.now() + 60_000) return false;
    if (item.unlimited_quota !== true && (typeof item.remain_quota !== "number" || item.remain_quota <= 0)) return false;
    if (typeof item.allow_ips === "string" && item.allow_ips.trim().length > 0) return false;
    if (item.model_limits_enabled === true) {
      const allowed = (item.model_limits ?? "").split(",").map(s => s.trim()).filter(Boolean);
      if (!allowed.includes(modelId)) return false;
    }
    if (!targetGroup) return true;
    const groups = extractTokenGroups(item);
    return groups.length === 1 && groups[0] === targetGroup;
  }

  // SSO 独立分组固定令牌：要求启用、固定单组、无限额、无过期、无模型限制、无 IP 限制且不跨组重试。
  function matchesPersistentGroupToken(item: SiteTokenItem, targetGroup: string): boolean {
    if (!targetGroup || item.status !== 1) return false;
    if (item.expired_time !== -1) return false;
    if (item.unlimited_quota !== true) return false;
    if (item.model_limits_enabled === true) return false;
    if (typeof item.model_limits === "string" && item.model_limits.trim().length > 0) return false;
    if (item.cross_group_retry === true) return false;
    if (typeof item.allow_ips === "string" && item.allow_ips.trim().length > 0) return false;
    const groups = extractTokenGroups(item);
    if (groups.length !== 1 || groups[0] !== targetGroup) return false;
    if (item.group != null && item.group.trim() !== "" && item.group.trim() !== targetGroup) return false;
    return true;
  }

  async function listSiteTokens(credentials: IdentityCredentials): Promise<SiteTokenItem[]> {
    const pageSize = 100;
    const maxPages = 20;
    const allItems: SiteTokenItem[] = [];
    const seenIds = new Set<number>();
    for (let pageNo = 1; pageNo <= maxPages; pageNo += 1) {
      const { data } = await request(`/api/token/?p=${pageNo}&size=${pageSize}`, { credentials, failureStatus: 502 });
      const page = parse(siteTokenListSchema, data);
      const previousCount = allItems.length;
      for (const item of page.items) {
        if (!seenIds.has(item.id)) {
          seenIds.add(item.id);
          allItems.push(item);
        }
      }
      if (typeof page.total === "number") {
        if (allItems.length >= page.total) return allItems;
      } else if (page.items.length < pageSize) {
        return allItems;
      }
      if (allItems.length === previousCount) throw relayFailure("上游令牌分页不完整，无法核实分组密钥", 502);
    }
    throw relayFailure("上游令牌分页超过 20 页，无法完整核实分组密钥", 502);
  }

  async function readFullSiteTokenKey(credentials: IdentityCredentials, userScope: string, item: SiteTokenItem, refresh = false): Promise<string> {
    const cacheKey = `${userScope}:${item.id}`;
    const cached = tokenKeyCache.get(cacheKey);
    if (!refresh && cached && (!item.key || bridgedKeyMatchesItem(cached, item.key))) return cached;
    tokenKeyCache.delete(cacheKey);
    if (!refresh && credentials.apiKey && bridgedKeyMatchesItem(credentials.apiKey, item.key)) {
      const normalized = credentials.apiKey.startsWith("sk-") ? credentials.apiKey : `sk-${credentials.apiKey}`;
      rememberTokenKey(cacheKey, normalized);
      return normalized;
    }
    const { data } = await request(`/api/token/${item.id}/key`, { credentials, method: "POST", failureStatus: 502 });
    const parsed = parse(siteTokenKeySchema, data);
    const fullKey = parsed.key.startsWith("sk-") ? parsed.key : `sk-${parsed.key}`;
    rememberTokenKey(cacheKey, fullKey);
    return fullKey;
  }

  // 用系统 accessToken 在 /api/token 按分组查找或创建对应 sk- 令牌；persistent=true 时为 SSO 独立分组严格绑定单组无限制令牌。
  async function resolveGroupApiKey(
    credentials: IdentityCredentials,
    input: { group?: string; modelId?: string; persistent?: boolean; persistentName?: string },
  ): Promise<string> {
    const persistent = input.persistent === true;
    const targetGroup = input.group?.trim() ?? "";
    const modelId = input.modelId?.trim() ?? "";
    const persistentName = input.persistentName ?? "";
    if (persistent && (!targetGroup || !/^ssoGroup:[a-f0-9]{32}$/.test(persistentName))) {
      throw relayFailure("独立计费分组必须指定上游分组及有效的专属令牌名称", 400);
    }
    const userScope = String(credentials.siteUserId ?? credentials.accessToken);
    return serialize(`groupKey:${userScope}`, async () => {
      let effectiveCredentials = credentials;
      let items: SiteTokenItem[];
      try {
        items = await listSiteTokens(effectiveCredentials);
      } catch (error) {
        const status = (error as { status?: number } | undefined)?.status;
        if (effectiveCredentials.siteUserId === undefined && (status === 401 || status === 403)) {
          const self = await selfIdentity(effectiveCredentials);
          if (self.status !== undefined && self.status !== 1) throw relayFailure("账号已停用", 401);
          effectiveCredentials = { ...effectiveCredentials, siteUserId: self.id };
          items = await listSiteTokens(effectiveCredentials);
        } else {
          throw error;
        }
      }
      const hasKnownKey = (item: SiteTokenItem) =>
        tokenKeyCache.has(`${userScope}:${item.id}`) || bridgedKeyMatchesItem(effectiveCredentials.apiKey, item.key);
      const tokenName = (targetGroup ? `coda:${targetGroup}` : "coda").slice(0, 50);

      if (persistent) {
        const named = items.filter(item => item.name === persistentName);
        const matching = named.find(item => matchesPersistentGroupToken(item, targetGroup));
        if (matching) return readFullSiteTokenKey(effectiveCredentials, userScope, matching, true);
        if (named.length) throw relayFailure(`专属分组令牌 ${persistentName} 已失效或约束不符，请在上游核对`, 502);
        const tokenBody = {
          name: persistentName, expired_time: -1, remain_quota: 0, unlimited_quota: true,
          model_limits_enabled: false, model_limits: "", allow_ips: "", cross_group_retry: false,
          group: targetGroup, groups: [targetGroup],
        };
        let createError: unknown;
        let createdItem: SiteTokenItem | undefined;
        try {
          const created = await request("/api/token/", { credentials: effectiveCredentials, failureStatus: 400, body: tokenBody });
          const parsed = siteTokenItemSchema.safeParse(created.data);
          if (parsed.success) createdItem = parsed.data;
        } catch (error) {
          const httpStatus = (error as { httpStatus?: number })?.httpStatus;
          if (httpStatus && httpStatus >= 400 && httpStatus < 500 && ![408, 409, 429].includes(httpStatus)) throw error;
          createError = error;
        }
        // 创建结果未知时只读核实精确名称，不重发创建，也不改写其他分组或站点令牌。
        const refreshed = await listSiteTokens(effectiveCredentials).catch(error => {
          if (!createError) throw error;
          throw relayFailure("无法核实专属分组令牌的创建结果", 502, { cause: new AggregateError([createError, error]), pendingRelayName: persistentName });
        });
        const verified = refreshed.find(item => item.name === persistentName && matchesPersistentGroupToken(item, targetGroup));
        if (verified) return readFullSiteTokenKey(effectiveCredentials, userScope, verified, true);
        // ACT: 只清理创建响应明确归属本次的异常 ID；仅在列表中新出现的同名项可能来自并发创建，保留给管理员核对。
        if (createdItem?.name === persistentName && !matchesPersistentGroupToken(createdItem, targetGroup)
          && !items.some(item => item.id === createdItem.id)) {
          await request(`/api/token/${createdItem.id}`, { credentials: effectiveCredentials, method: "DELETE", failureStatus: 502 });
        }
        if (createError) throw createError;
        throw relayFailure("站点未能确认指定名称与固定分组约束的访问密钥", 502);
      }

      const matching = items
        .filter(item => matchesSiteGroupToken(item, targetGroup, modelId))
        .sort((left, right) => {
          const score = (t: SiteTokenItem) =>
            (hasKnownKey(t) ? 8 : 0) +
            ((t.name ?? "").startsWith("coda:") ? 4 : 0) +
            (t.model_limits_enabled !== true ? 2 : 0) +
            (t.unlimited_quota === true && t.expired_time === -1 ? 1 : 0);
          return score(right) - score(left) || right.id - left.id;
        });
      if (matching[0]) {
        return readFullSiteTokenKey(effectiveCredentials, userScope, matching[0]);
      }

      const tokenBody = {
        name: tokenName,
        expired_time: -1,
        remain_quota: 0,
        unlimited_quota: true,
        model_limits_enabled: false,
        model_limits: "",
        cross_group_retry: false,
        ...(targetGroup ? { group: targetGroup, groups: [targetGroup] } : {}),
      };
      let targetToken: SiteTokenItem | undefined;
      try {
        const created = await request("/api/token/", { credentials: effectiveCredentials, failureStatus: 400, body: tokenBody });
        const parsedCreated = siteTokenItemSchema.safeParse(created.data);
        if (parsedCreated.success) targetToken = parsedCreated.data;
      } catch (error) {
        const codaExisting = items.find(item => (item.name ?? "").startsWith("coda"));
        if (!codaExisting) throw error;
        const updated = await request("/api/token/", {
          credentials: effectiveCredentials,
          method: "PUT",
          failureStatus: 400,
          body: { id: codaExisting.id, status: 1, ...tokenBody },
        });
        const parsedUpdated = siteTokenItemSchema.safeParse(updated.data);
        targetToken = parsedUpdated.success ? parsedUpdated.data : { ...codaExisting, status: 1, ...tokenBody };
      }
      if (!targetToken) {
        const refreshed = await listSiteTokens(effectiveCredentials);
        targetToken = refreshed.find(item => matchesSiteGroupToken(item, targetGroup, modelId));
      }
      if (!targetToken) throw relayFailure("站点未能创建对应分组的访问密钥", 502);
      return readFullSiteTokenKey(effectiveCredentials, userScope, targetToken);
    });
  }

  const partnerClient = partnerSigner ? createPartnerClient({ origin: issuer, signer: partnerSigner, fetchRequest }) : undefined;

  // 伙伴会话只能读权益类接口：四个读取路径映射到合作站点协议的 `/models/*`（响应结构与原接口相同），
  // 伙伴前缀下的路径原样使用；令牌管理等其他站点接口一律拒绝。
  function partnerPath(path: string) {
    if (!partnerSigner) throw Object.assign(new Error("站点伙伴客户端尚未配置"), { status: 503 });
    if (path.startsWith(`${partnerApiPrefix}/`)) return path;
    const mapped = partnerReadPaths[path];
    if (!mapped) throw Object.assign(new Error("站点伙伴会话不支持此操作"), { status: 501 });
    return mapped;
  }

  // 上游单次请求：返回原始状态与业务结果，不把业务失败折叠成统一语义；调用方自行决定是否可幂等处理。
  // 只有 2xx 才要求约定 envelope；非 2xx 一律保留真实 HTTP 状态，空 body 或非 JSON 不得覆盖。
  async function send(path: string, { body, credentials, turnstileToken, method }: {
    body?: unknown; credentials?: IdentityCredentials; turnstileToken?: string; method?: "GET" | "POST" | "PUT" | "DELETE";
  } = {}) {
    const httpMethod = method ?? (body === undefined ? "GET" : "POST");
    const partnerSession = credentials && isPartnerSession(credentials.accessToken) ? credentials.accessToken : undefined;
    const target = new URL(partnerSession ? partnerPath(path) : path, issuer);
    if (turnstileToken) target.searchParams.set("turnstile", turnstileToken);
    const bodyBytes = body === undefined ? undefined : new TextEncoder().encode(JSON.stringify(body));
    const headers: Record<string, string> = { Accept: "application/json" };
    if (body !== undefined) headers["Content-Type"] = "application/json";
    if (partnerSession) {
      // 伙伴会话只发签名头与会话，不发 Authorization、Cookie 或 New-Api-User；签名覆盖实际发送的同一份字节。
      Object.assign(headers, partnerSigner!.headers(httpMethod, target.pathname + target.search, bodyBytes), { "X-Partner-Session": partnerSession });
    } else {
      headers.Origin = issuer;
      if (credentials) {
        headers.Authorization = `Bearer ${credentials.accessToken}`;
        if (credentials.sessionId) headers["X-Auth-Session"] = credentials.sessionId;
        if (credentials.siteUserId) headers["New-Api-User"] = String(credentials.siteUserId);
        if (credentials.refreshToken && path.startsWith("/api/user/auth/")) headers.Cookie = `new_api_refresh=${credentials.refreshToken}`;
      }
    }
    let response: Response;
    try {
      response = await fetchRequest(target, { method: httpMethod, headers,
        ...(bodyBytes === undefined ? {} : { body: bodyBytes }), redirect: "error", signal: AbortSignal.timeout(15000) });
    } catch { throw Object.assign(new Error("账号服务暂时不可用"), { status: 503 }); }
    let text = "";
    try { text = await response.text(); }
    catch {
      // 2xx 读不出 body 属协议异常；非 2xx 仍按真实状态返回。
      if (response.ok) throw Object.assign(new Error("账号服务响应无效"), { status: 502, httpStatus: response.status });
    }
    const envelopeSchema = z.object({
      success: z.boolean(),
      code: z.string().max(128).optional(),
      message: z.string().max(1024).optional(),
      data: z.unknown().optional(),
    });
    let envelope: { success: boolean; code?: string; message?: string; data?: unknown } | undefined;
    let rawBody: unknown;
    if (text.trim()) {
      let parsed: unknown;
      try { parsed = JSON.parse(text); } catch { parsed = undefined; }
      if (parsed !== undefined) {
        rawBody = parsed;
        const result = envelopeSchema.safeParse(parsed);
        if (result.success) envelope = result.data;
      }
    }
    if (partnerSession && response.status === 401 && partnerErrorCode(rawBody) === "invalid_signature") {
      // 签名、时间窗或 nonce 不通过是本端配置或时钟问题：按上游异常返回，不当作会话失效。
      reportPartnerSignatureFailure(issuer, partnerSigner!.clientId);
      throw Object.assign(new Error("账号服务暂时不可用"), { status: 502, httpStatus: response.status, code: "partner_invalid_signature" });
    }
    if (response.ok && !envelope) throw Object.assign(new Error("账号服务响应无效"), { status: 502, httpStatus: response.status });
    return {
      ok: response.ok, status: response.status, headers: response.headers, parsed: envelope !== undefined,
      success: envelope?.success === true,
      code: envelope?.code ?? "",
      message: envelope?.message ?? "",
      data: envelope?.data,
      raw: rawBody,
    };
  }

  async function request(path: string, { body, credentials, turnstileToken, failureStatus = 401, method }: {
    body?: unknown; credentials?: IdentityCredentials; turnstileToken?: string; failureStatus?: number; method?: "GET" | "POST" | "PUT" | "DELETE";
  } = {}) {
    const result = await send(path, { body, credentials, turnstileToken, method });
    // 限流等错误上游可能返回空 body，先看 HTTP 状态，避免被误判成响应结构无效。
    if (!result.ok) {
      const status = result.status >= 500 ? 503 : result.status;
      throw Object.assign(new Error(status >= 500 ? "账号服务暂时不可用" : status === 429 ? "请求过于频繁，请稍后再试" : "账号服务拒绝请求，请检查账号及验证信息"), { status, httpStatus: result.status });
    }
    // 有 body 但不是约定结构才算协议异常；业务失败仍按调用方声明的状态返回。
    if (!result.parsed) throw Object.assign(new Error("账号服务响应无效"), { status: 502, httpStatus: result.status });
    if (!result.success) {
      if (result.code === "CAPTCHA_CONFIG_CHANGED" || result.message === "人机验证配置已更新，请刷新页面后重试") {
        throw Object.assign(new Error("人机验证配置已更新，请刷新页面后重试"), {
          status: 409,
          code: "captcha_config_changed",
          httpStatus: result.status,
        });
      }
      // status 是调用方声明的语义，httpStatus 保留上游真实状态：HTTP 200 + success:false 仍是业务失败，
      // 不能当成明确的上游 4xx 拒绝。
      const message = failureStatus >= 500 ? "账号服务暂时不可用"
        : (result.code === "CAPTCHA_REQUIRED" || result.message === "Turnstile token 为空" || result.message === "请先完成人机验证") ? "请先完成人机验证"
        : (result.code === "CAPTCHA_FAILED" || result.message === "Turnstile 校验失败，请刷新重试！" || result.message === "人机验证未通过，请重新验证") ? "人机验证失败，请重新验证后再试"
        : "账号服务拒绝请求，请检查账号及验证信息";
      throw Object.assign(new Error(message), { status: failureStatus, httpStatus: result.status });
    }
    return { data: result.data, headers: result.headers };
  }

  async function requestWithSessionCredentials(
    path: string,
    options: { body?: unknown; credentials: IdentityCredentials; method?: "GET" | "POST" | "PUT" | "DELETE" },
  ) {
    const result = await send(path, options);
    if (!result.ok) {
      const status = result.status >= 500 ? 503 : result.status;
      throw Object.assign(
        new Error(status >= 500 ? "账号服务暂时不可用" : status === 429 ? "请求过于频繁，请稍后再试" : "账号服务拒绝请求，请检查账号及验证信息"),
        { status, httpStatus: result.status },
      );
    }
    if (!result.parsed) throw Object.assign(new Error("账号服务响应无效"), { status: 502, httpStatus: result.status });
    if (!result.success) {
      if (isExplicitSessionAuthFailure(result.code, result.message)) {
        throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401, httpStatus: result.status });
      }
      throw Object.assign(new Error("账号服务暂时不可用"), { status: 502, httpStatus: result.status });
    }
    return { data: result.data, headers: result.headers };
  }

  // 轮换伙伴会话：旧值立即失效。刷新结果未知（网络中断、响应丢失）时由宿主按重新登录处理。
  async function refreshPartnerSession(credentials: IdentityCredentials): Promise<IdentityCredentials> {
    if (!partnerClient) throw Object.assign(new Error("站点伙伴客户端尚未配置"), { status: 503 });
    const reply = await partnerClient.call("POST", `${partnerApiPrefix}/sessions/refresh`, { session: credentials.accessToken });
    if (reply.status === 401) throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
    if (reply.status !== 200) throw Object.assign(new Error("账号服务暂时不可用"), { status: reply.status === 429 ? 429 : 503 });
    const parsed = partnerSessionSchema.safeParse(reply.data);
    if (!parsed.success) throw Object.assign(new Error("账号服务响应无效"), { status: 502 });
    return { ...credentials, accessToken: parsed.data.session, expiresAt: parsed.data.session_expires_at * 1000 };
  }

  // 只退出当前会话；不得调用 `DELETE /sessions`，那会同时踢掉同一客户端的音乐连接。
  async function logoutPartnerSession(credentials: IdentityCredentials) {
    if (!partnerClient) throw Object.assign(new Error("站点伙伴客户端尚未配置"), { status: 503 });
    const reply = await partnerClient.call("DELETE", `${partnerApiPrefix}/sessions/current`, { session: credentials.accessToken });
    if (reply.status === 204 || reply.status === 200 || (reply.status === 401 && partnerErrorCode(reply.data) === "invalid_session")) return;
    throw Object.assign(new Error("账号服务暂时不可用"), { status: 503 });
  }

  function loginResult(result: { data: unknown; headers: Headers }): IdentityLoginResult {
    const challenge = challengeSchema.safeParse(result.data);
    if (challenge.success) {
      const methods = challenge.data.methods.filter(item => item.method === "2fa" && item.available).map(item => ({ id: item.method, label: item.label || "双重验证" }));
      if (!methods.length) throw Object.assign(new Error("此账号需要在账号站点完成其他登录验证"), { status: 501 });
      return { kind: "challenge", challenge: { token: challenge.data.flow_token, expiresAt: challenge.data.expires_at * 1000, methods } };
    }
    const bundle = parse(bundleSchema, result.data);
    const cookie = result.headers.getSetCookie().map(value => /^new_api_refresh=([^;]+)/.exec(value)?.[1]).find(Boolean);
    if (cookie && (!/^[A-Za-z0-9._~-]+$/.test(cookie) || cookie.length > 16384)) throw new Error("账号服务返回的刷新凭据无效");
    return { kind: "authenticated", profile: profile(bundle.user), credentials: {
      accessToken: bundle.access_token, expiresAt: bundle.access_expires_at * 1000, sessionId: bundle.session.sid,
      ...(cookie ? { refreshToken: cookie, refreshExpiresAt: bundle.session.expires_at * 1000 } : {}),
    } };
  }

  // 当站点启用绑定域名的 Turnstile 或用户直接输入站点系统访问令牌时，经 `/api/user/self` 校验身份与用户名匹配。
  async function loginWithAccessToken(username: string, rawToken: string): Promise<IdentityLoginResult | null> {
    const candidate = rawToken.trim();
    if (!candidate || candidate.length < 16 || /\s/.test(candidate)) return null;
    const credentials: IdentityCredentials = { accessToken: candidate, expiresAt: Date.now() + 7 * 24 * 60 * 60 * 1000 };
    const result = await send("/api/user/self", { credentials });
    if (!result.ok || !result.parsed || !result.success) return null;
    const parsed = userSchema.safeParse(result.data);
    if (!parsed.success) return null;
    const expected = username.trim().toLowerCase();
    if (parsed.data.username.toLowerCase() !== expected && String(parsed.data.id) !== expected && parsed.data.display_name?.toLowerCase() !== expected) {
      return null;
    }
    return { kind: "authenticated", profile: profile(parsed.data), credentials };
  }

  return {
    id: "newApi", issuer,
    async options() {
      const { data } = await request("/api/status", { failureStatus: 503 });
      const settings = parse(z.record(z.string(), z.unknown()), data);
      return {
        passwordLogin: settings.password_login_enabled !== false,
        registration: settings.register_enabled === true && settings.password_register_enabled !== false,
        emailVerification: settings.email_verification === true,
        ...resolveUpstreamCaptchaOptions(settings),
      };
    },
    async login(input) {
      const { data } = await request("/api/user/login/encryption-key");
      const key = parse(z.object({ enabled: z.boolean(), kid: z.string().optional(), public_key: z.string().optional() }), data);
      let password: Record<string, string> = { password: input.password };
      if (key.enabled) {
        if (!key.kid || !key.public_key) throw Object.assign(new Error("账号密码加密配置无效"), { status: 502 });
        const secret = randomBytes(32);
        const nonce = randomBytes(12);
        const cipher = createCipheriv("aes-256-gcm", secret, nonce);
        cipher.setAAD(Buffer.from(`password-v2:${key.kid}`));
        const encrypted = Buffer.concat([cipher.update(input.password, "utf8"), cipher.final(), cipher.getAuthTag()]);
        const wrapped = publicEncrypt({ key: key.public_key, padding: constants.RSA_PKCS1_OAEP_PADDING, oaepHash: "sha256", oaepLabel: Buffer.from("password-v2") }, secret);
        password = { password_encrypted: ["v2", wrapped.toString("base64"), nonce.toString("base64"), encrypted.toString("base64")].join("."), encryption_key_id: key.kid };
      }
      try {
        return loginResult(await request("/api/user/login", { body: { username: input.username, ...password }, turnstileToken: input.turnstileToken }));
      } catch (error) {
        if ((error as { status?: number })?.status === 401) {
          const tokenLogin = await loginWithAccessToken(input.username, input.password).catch(() => null);
          if (tokenLogin) return tokenLogin;
        }
        throw error;
      }
    },
    async verify(challenge, input) {
      return loginResult(await request(verifyPath, { body: { flow_token: challenge.token, method: input.method, code: input.code } }));
    },
    async profile(credentials) { return profile((await requestWithSessionCredentials("/api/user/self", { credentials })).data); },
    async refresh(credentials) {
      if (isPartnerSession(credentials.accessToken)) return refreshPartnerSession(credentials);
      if (!credentials.refreshToken) throw Object.assign(new Error("登录已过期，请重新登录"), { status: 401 });
      const result = loginResult(await requestWithSessionCredentials("/api/user/auth/refresh", { body: {}, credentials }));
      if (result.kind !== "authenticated") throw Object.assign(new Error("登录刷新失败，请重新登录"), { status: 401 });
      return result.credentials;
    },
    async logout(credentials) {
      if (isPartnerSession(credentials.accessToken)) return logoutPartnerSession(credentials);
      if (credentials.sessionId) await request("/api/user/auth/logout", { body: {}, credentials });
    },
    async register(input) {
      await request("/api/user/register", { body: { username: input.username, password: input.password, email: input.email, verification_code: input.verificationCode },
        turnstileToken: input.turnstileToken, failureStatus: 400 });
    },
    async sendRegistrationCode(input) {
      const target = new URL("/api/verification", issuer);
      target.searchParams.set("email", input.email);
      await request(target.pathname + target.search, { turnstileToken: input.turnstileToken, failureStatus: 400 });
    },
    async entitlement(credentials) {
      // ACT: `/v1/models` 只接受 sk- 令牌，用户登录 JWT 会被上游拒绝；按用户维度读取的官方接口是 `/api/user/models`。
      const [selfReply, modelsReply, sources] = await Promise.all([
        requestWithSessionCredentials("/api/user/self", { credentials }),
        request("/api/user/models", { credentials, failureStatus: 502 }),
        fetchModelMetadataSources(credentials),
      ]);
      return buildEntitlement(parse(selfSchema, selfReply.data), parse(userModelsSchema, modelsReply.data), sources);
    },
    async entitlementWithProfile(credentials) {
      const [selfReply, modelsReply, sources] = await Promise.all([
        requestWithSessionCredentials("/api/user/self", { credentials }),
        request("/api/user/models", { credentials, failureStatus: 502 }),
        fetchModelMetadataSources(credentials),
      ]);
      return {
        profile: profile(selfReply.data),
        entitlement: await buildEntitlement(parse(selfSchema, selfReply.data), parse(userModelsSchema, modelsReply.data), sources),
      };
    },
    async readCatalog(accessToken, options) {
      if (accessToken.length < 16 || accessToken.length > 16384 || /\s/.test(accessToken)) {
        throw Object.assign(new Error("访问令牌格式无效"), { status: 400 });
      }
      const credentials: IdentityCredentials = { accessToken, expiresAt: Date.now() + 60 * 60 * 1000 };
      const [selfReply, modelsReply, pricingResult, groupsResult] = await Promise.all([
        request("/api/user/self", { credentials, failureStatus: 502 }),
        request("/api/user/models", { credentials, failureStatus: 502 }),
        send("/api/pricing", { credentials }),
        send("/api/user/self/groups", { credentials }),
      ]);
      const self = parse(selfSchema, selfReply.data);
      if (self.status !== undefined && self.status !== 1) {
        throw Object.assign(new Error("上游访问令牌所属账号已停用"), { status: 401 });
      }
      if (!pricingResult.ok) {
        const status = pricingResult.status >= 500 ? 503 : pricingResult.status;
        throw Object.assign(new Error(status >= 500 ? "上游定价服务暂时不可用" : status === 429 ? "上游请求过于频繁，请稍后再试" : "上游拒绝读取定价目录"), { status });
      }
      if (!groupsResult.ok) {
        const status = groupsResult.status >= 500 ? 503 : groupsResult.status;
        throw Object.assign(new Error(status >= 500 ? "上游分组服务暂时不可用" : status === 429 ? "上游请求过于频繁，请稍后再试" : "上游拒绝读取分组倍率"), { status });
      }
      if (!pricingResult.parsed || !pricingResult.success || !groupsResult.parsed || !groupsResult.success) {
        throw Object.assign(new Error("上游定价或分组接口响应无效"), { status: 502 });
      }
      const parsedPricing = pricingEnvelopeSchema.safeParse(pricingResult.raw);
      if (!parsedPricing.success || parsedPricing.data.data == null) {
        throw Object.assign(new Error("上游未提供完整的模型定价与分组数据"), { status: 502 });
      }
      if (!groupsResult.data || typeof groupsResult.data !== "object" || Array.isArray(groupsResult.data)) {
        throw Object.assign(new Error("上游未提供完整的模型定价与分组数据"), { status: 502 });
      }
      const availableModelIds = [...new Set(parse(userModelsSchema, modelsReply.data))];
      const resolved = await resolveModelMetadata(
        { pricingResult, groupsResult },
        undefined,
        availableModelIds,
        {
          strictCatalogMode: options?.fullCatalog !== true,
          fullCatalog: options?.fullCatalog === true,
          categoryGroups: options?.categoryGroups,
        },
      );
      if (!resolved.catalog) {
        throw Object.assign(new Error("上游未提供完整的模型定价与分组数据"), { status: 502 });
      }
      return {
        userGroup: self.group || "default",
        availableModelIds,
        modelIds: resolved.modelIds,
        modelMetadata: resolved.modelMetadata ?? {},
        groups: resolved.catalog.groups,
        categories: resolved.catalog.categories,
        categoryGroups: resolved.catalog.categoryGroups,
        unresolvedModels: resolved.catalog.unresolvedModels,
      } satisfies SiteModelCatalog;
    },
    createRelayToken,
    revokeRelayToken,
    revokeRelayTokensByName,
    resolveGroupApiKey,
  };
}
