import { createHash } from "node:crypto";
import { z } from "zod";
import { musicModelCapabilitiesSchema } from "@coda/music";
import { reasoningLevelsSchema } from "@coda/providers/compat";
import { compileBillingExpr, resolveTaskUsagePricing, resolveTokenPricing } from "@coda/identity/billingExpr";
import { endpointTypes, preferredEndpoints, siteGroupHeaderNames } from "@coda/identity/types";
import { parsePointsToQuota, specPricingSchema } from "@coda/billing";
import { assertHttpsOrLoopbackOrigin, isPrivateOrReservedIp } from "@/utils/sso/database";

export const ssoAdminSections = [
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

export type SsoAdminSection = (typeof ssoAdminSections)[number];

export const maxPostgresBigInt = 9223372036854775807n;
export const maxSupportedAmountCents = 99999999999999n;
export const maxSafeIntegerBigInt = BigInt(Number.MAX_SAFE_INTEGER);
export const ezpayConfigAad = "ssoConfig:payEzpay:merchant";
export const mailConfigAad = "ssoConfig:mail:apiKey";
export const turnstileConfigAad = "ssoConfig:turnstile:secret";

export const sectionSchema = z.enum(ssoAdminSections);
export const uuidSchema = z.string().trim().uuid("ID 必须是合法的 UUID").transform(v => v.toLowerCase());
export const nonNegBigIntStrSchema = z
  .string()
  .transform(v => String(v).trim())
  .refine(v => /^[0-9]{1,19}$/.test(v), "必须为非负整数")
  .refine(v => {
    try {
      const n = BigInt(v);
      return n >= 0n && n <= maxPostgresBigInt;
    } catch {
      return false;
    }
  }, "数值超出有效范围");

export const posBigIntStrSchema = nonNegBigIntStrSchema.refine(v => BigInt(v) > 0n, "必须为正整数");

export const signedPointsDeltaSchema = z
  .string()
  .transform(v => String(v).trim())
  .refine(v => /^-?(?:0|[1-9][0-9]{0,12})(?:\.[0-9]{1,6})?$/.test(v), "积分变动值必须为非零整数或最多 6 位小数")
  .refine(v => {
    const quota = parsePointsToQuota(v);
    return quota !== null && quota !== 0n && quota >= -maxPostgresBigInt && quota <= maxPostgresBigInt;
  }, "积分变动值必须非零、精度不超过 1 quota 且在范围内");

export const usageResolveSchema = z.strictObject({
  action: z.literal("resolve"),
  usageId: uuidSchema,
  decision: z.enum(["release", "charge"]),
  note: z.string().trim().min(1).max(200),
});
export const usageStateFilterSchema = z.enum(["running", "succeeded", "failed", "cancelled", "unknown"]).optional();

export const paginationQuerySchema = z.object({
  limit: z
    .union([z.string(), z.number()])
    .optional()
    .transform(v => {
      const n = v === undefined ? 50 : Number(v);
      return Number.isFinite(n) ? Math.min(Math.max(Math.trunc(n), 1), 100) : 50;
    }),
  offset: z
    .union([z.string(), z.number()])
    .optional()
    .transform(v => {
      const n = v === undefined ? 0 : Number(v);
      return Number.isFinite(n) && n >= 0 ? Math.min(Math.trunc(n), 1000000) : 0;
    }),
  userId: z.string().trim().uuid().transform(v => v.toLowerCase()).optional(),
  orderId: z.string().trim().regex(/^[0-9a-f]{32}$/i).transform(v => v.toLowerCase()).optional(),
  state: z.string().trim().min(1).max(32).optional(),
  tenant: z.enum(["coda", "siteA", "siteB"]).optional(),
});

export const userUpdateSchema = z.strictObject({
  userId: uuidSchema,
  status: z.enum(["active", "disabled"]).optional(),
  role: z.enum(["user", "admin"]).optional(),
  displayName: z.string().trim().min(1, "显示名称不能为空").max(64, "显示名称过长").optional(),
  password: z.string().min(8, "密码长度须为 8–128 位").max(128, "密码长度须为 8–128 位").optional(),
  delta: signedPointsDeltaSchema.optional(),
  note: z.string().trim().min(1, "请填写调账原因").max(256, "调账原因过长").optional(),
  requestId: uuidSchema.optional(),
})
  .refine(
    v =>
      (v.delta === undefined && v.note === undefined && v.requestId === undefined) ||
      (v.delta !== undefined && v.note !== undefined && v.requestId !== undefined),
    "积分调账须同时提供变动值、调账备注与幂等请求 ID",
  )
  .refine(
    v =>
      v.status !== undefined ||
      v.role !== undefined ||
      v.displayName !== undefined ||
      v.password !== undefined ||
      v.delta !== undefined,
    "至少需要提供一个待修改字段",
  );

export const pointsSaveSchema = z.discriminatedUnion("action", [
  z.strictObject({
    action: z.literal("config"),
    pointsPerYuan: posBigIntStrSchema,
    registerGift: z
      .string()
      .transform(v => String(v).trim())
      .refine(v => /^[0-9]{1,16}$/.test(v), "注册赠送积分必须为非负整数")
      .refine(v => {
        try {
          const n = BigInt(v);
          return n >= 0n && n <= maxSafeIntegerBigInt;
        } catch {
          return false;
        }
      }, "注册赠送积分超出安全整数范围"),
    expiryDays: z.number().int().positive().max(3650).nullable().optional(),
  }),
  z.strictObject({
    action: z.literal("adjust"),
    userId: uuidSchema,
    delta: signedPointsDeltaSchema,
    requestId: uuidSchema,
    note: z.string().trim().min(1, "请填写调账原因").max(256, "调账原因过长"),
  }),
]);

export const packageSaveSchema = z.strictObject({
  id: uuidSchema.optional(),
  name: z.string().trim().min(1, "套餐名称不能为空").max(64, "套餐名称过长"),
  amountCents: posBigIntStrSchema.refine(v => BigInt(v) <= maxSupportedAmountCents, "套餐金额超出支持范围"),
  points: posBigIntStrSchema,
  bonusPoints: nonNegBigIntStrSchema,
  enabled: z.boolean(),
  sortOrder: z.number().int().min(-100000).max(100000),
}).refine(v => BigInt(v.points) + BigInt(v.bonusPoints) <= maxPostgresBigInt, "总积分超出上限");

export const modelIdSchema = z.string().min(1, "模型 ID 不能为空").max(256, "模型 ID 过长").regex(/^[^,\s]+$/, "模型 ID 不能包含空白或逗号");
export const labelSchema = z.string().trim().min(1, "模型显示名称不能为空").max(128, "模型显示名称过长");
export const vendorSchema = z.enum(["seedance", "hailuo", "suno", "minimaxMusic", "lyria", "seedAudio", "openaiSpeech", "openaiImages"]);
export const endpointStyleSchema = z.enum(["auto", "unified", "official"]);
export const imageModesSchema = z.array(z.enum(["text", "singleImage", "multiReference"])).min(1).max(3);
export const videoModeSchema = z.enum(["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional"]);
export const videoModesSchema = z.array(z.union([
  videoModeSchema,
  z.array(z.string().regex(/^(image|video|audio)Reference:[1-9]\d*$/)).min(1).max(3),
])).min(1).max(6);

export const textSpecsSchema = z.strictObject({
  streaming: z.boolean().optional(),
  toolCalls: z.boolean().optional(),
  contextWindow: z.number().int().positive().max(10000000).optional(),
  // 模型支持的思考强度，例如 ["high","max"]；不填时客户端用通用档位。
  reasoningLevels: reasoningLevelsSchema.optional(),
});

export const imageSpecsSchema = z.strictObject({
  vendor: vendorSchema.optional(),
  endpointStyle: endpointStyleSchema.optional(),
  modes: imageModesSchema.optional(),
  imageSizes: z.array(z.string().trim().min(1).max(64)).min(1).max(64).optional(),
  imageRatios: z.array(z.string().regex(/^[1-9]\d{0,3}:[1-9]\d{0,3}$/)).min(1).max(64).optional(),
  qualities: z.array(z.string().trim().min(1).max(64)).min(1).max(32).optional(),
  outputFormats: z.array(z.string().trim().min(1).max(64)).min(1).max(16).optional(),
  maxReferences: z.number().int().nonnegative().max(64).optional(),
  supportsMask: z.boolean().optional(),
});

export const videoSpecsSchema = z.strictObject({
  vendor: vendorSchema.optional(),
  endpointStyle: endpointStyleSchema.optional(),
  modes: videoModesSchema.optional(),
  durationResolutionMap: z.array(z.strictObject({
    duration: z.array(z.number().int().positive().max(3600)).min(1).max(32),
    resolution: z.array(z.string().trim().min(1).max(32)).max(16),
    modes: z.array(videoModeSchema).min(1).max(5).optional(),
  })).min(1).max(32).optional(),
  audio: z.union([z.boolean(), z.literal("optional")]).optional(),
});

export const audioSpecsSchema = z.strictObject({
  vendor: vendorSchema.optional(),
  endpointStyle: endpointStyleSchema.optional(),
  voices: z.array(z.strictObject({ title: labelSchema, voice: z.string().trim().min(1).max(128) })).min(1).max(128).optional(),
  formats: z.array(z.string().trim().min(1).max(32)).min(1).max(16).optional(),
  sampleRates: z.array(z.number().int().positive()).min(1).max(16).optional(),
  maxReferences: z.number().int().nonnegative().max(16).optional(),
});

export const musicSpecsSchema = z.strictObject({
  vendor: vendorSchema.optional(),
  endpointStyle: endpointStyleSchema.optional(),
  voices: z.array(z.strictObject({ title: labelSchema, voice: z.string().trim().min(1).max(128) })).min(1).max(128).optional(),
  formats: z.array(z.string().trim().min(1).max(32)).min(1).max(16).optional(),
  sampleRates: z.array(z.number().int().positive()).min(1).max(16).optional(),
  maxReferences: z.number().int().nonnegative().max(16).optional(),
  music: musicModelCapabilitiesSchema.optional(),
});

export const preferredProtocolSchema = z.enum(["auto", "openai-responses", "openai-completions"]);

export const modelSaveSchema = z.strictObject({
  modelId: modelIdSchema,
  label: labelSchema,
  mediaType: z.enum(["text", "image", "video", "audio", "music"]),
  defaultMaxTokens: z.number().int().min(1).max(1048576),
  enabled: z.boolean(),
  specs: z.record(z.string(), z.unknown()),
  // 省略时沿用已存值；auto 表示交给客户端按官方目录与探测缓存自适应。
  preferredProtocol: preferredProtocolSchema.optional(),
});

export const syncedModelSchema = modelSaveSchema.extend({
  billingMode: z.enum(["tokens", "perCall"]),
  inputPointsPer1m: nonNegBigIntStrSchema,
  outputPointsPer1m: nonNegBigIntStrSchema,
  pointsPerCall: nonNegBigIntStrSchema,
});

// 把已同步的计费表达式还原为上游展示用的 美元/百万 Token 单价，供管理面板核对；无法解析时为 null。
export function describeBillingExpr(source: string | null) {
  if (!source) return null;
  try {
    return resolveTokenPricing(source);
  } catch {
    return null;
  }
}

// 任务用量表达式还原为各分辨率档的美元单价（每秒、每次、固定费，未乘分组倍率）；不是任务用量表达式时为 null。
export function describeTaskUsageExpr(source: string | null) {
  if (!source) return null;
  try {
    return resolveTaskUsagePricing(source);
  } catch {
    return null;
  }
}

// 1 积分 = 1 美元 = 1 人民币 = 500000 quota（与上游 AITREEZ QuotaPerUnit 一致）；数据库费率列存 quota，对外展示为积分。
export const defaultPointsPerUsd = "1";

export const pointsPerUsdSchema = nonNegBigIntStrSchema.refine(
  value => BigInt(value) >= 1n && BigInt(value) <= 1000000000n,
  "积分换算比例必须在 1 到 1000000000 之间（默认 1，即 1 积分 = 1 美元 = 500000 quota）",
);

export const channelSaveSchema = z.strictObject({
  id: uuidSchema.optional(),
  name: z.string().trim().min(1, "渠道名称不能为空").max(64, "渠道名称过长"),
  baseUrl: z.string().trim().min(1, "上游地址不能为空").max(512),
  accessToken: z.string().max(16384, "访问令牌过长").refine(
    value => value === "" || (value.length >= 16 && value === value.trim() && !/\s/.test(value)),
    "访问令牌至少 16 位且不能包含空白字符",
  ).optional(),
  downloadOrigins: z.array(z.string().trim().min(1).max(256)).max(32),
  enabled: z.boolean(),
});

export const channelSyncSchema = z.strictObject({
  action: z.enum(["syncCatalog", "sync", "preview"]),
  id: uuidSchema,
  modelIds: z.array(modelIdSchema).max(1024).optional(),
});

export const upstreamGroupIdSchema = z.string().trim().min(1, "上游分组 ID 不能为空").max(128, "上游分组 ID 过长");

export const billingGroupRatioSchema = z
  .union([z.number(), z.string().trim().min(1, "分组倍率不能为空")])
  .transform(v => Number(v))
  .refine(v => Number.isFinite(v) && v > 0 && v <= 1000, "分组倍率必须为大于 0 且不超过 1000 的有效数字");

// 分组倍率折扣基点：10000 = 原价，8000 = 八折。
export const billingGroupDiscountBpsSchema = z
  .union([z.number(), z.string().trim().min(1, "折扣基点不能为空")])
  .transform(v => Number(v))
  .refine(v => Number.isInteger(v) && v >= 1 && v <= 10000, "折扣基点须为 1–10000 的整数（10000 为原价）");

export const billingGroupSaveSchema = z.strictObject({
  id: uuidSchema.optional(),
  label: z.string().trim().min(1, "分组名称不能为空").max(64, "分组名称过长"),
  ratio: billingGroupRatioSchema,
  // 省略时保留原折扣（新建分组为原价），避免旧页面保存时把折扣重置。
  discountBps: billingGroupDiscountBpsSchema.optional(),
  sourceChannelId: uuidSchema,
  upstreamGroupId: upstreamGroupIdSchema,
});

export const billingGroupDeleteSchema = z.strictObject({
  action: z.literal("delete"),
  id: uuidSchema,
});

export const groupModelOverrideInputSchema = z.strictObject({
  modelId: modelIdSchema,
  hidden: z.boolean(),
  // 端点只按分组配置；单模型只允许继承，字段保留以兼容现有请求结构。
  endpointMode: z.literal("inherit"),
  endpoints: z.array(z.enum(endpointTypes)).max(0, "端点只能按分组配置"),
  preferredEndpoint: z.null().optional(),
});

export const groupPolicySaveSchema = z.discriminatedUnion("action", [
  z.strictObject({
    action: z.literal("save"),
    tenant: z.enum(["coda", "siteA", "siteB"]),
    groupKey: z.string().trim().min(1, "分组标识不能为空").max(256, "分组标识过长"),
    hidden: z.boolean(),
    // 后台只提供「继承 / 自定义（override）」；restrict 仅为库内旧策略保留，不再接受写入。
    endpointMode: z.enum(["inherit", "override"]),
    endpoints: z.array(z.enum(endpointTypes)).max(32),
    preferredEndpoint: z.enum(preferredEndpoints).nullable().optional(),
    modelFilterMode: z.enum(["all", "allow", "deny"]),
    modelFilter: z.array(modelIdSchema).max(2048),
    modelOverrides: z.array(groupModelOverrideInputSchema).max(2048).optional(),
    note: z.string().trim().max(512, "备注长度不能超过 512 字符").nullable().optional(),
    expectedRevision: nonNegBigIntStrSchema.optional(),
  }),
  z.strictObject({
    action: z.literal("reset"),
    tenant: z.enum(["coda", "siteA", "siteB"]),
    groupKey: z.string().trim().min(1, "分组标识不能为空").max(256, "分组标识过长"),
    expectedRevision: nonNegBigIntStrSchema.optional(),
  }),
  z.strictObject({
    action: z.literal("saveModel"),
    tenant: z.enum(["coda", "siteA", "siteB"]),
    groupKey: z.string().trim().min(1, "分组标识不能为空").max(256, "分组标识过长"),
    modelId: modelIdSchema,
    hidden: z.boolean(),
    endpointMode: z.literal("inherit"),
    endpoints: z.array(z.enum(endpointTypes)).max(0, "端点只能按分组配置"),
    preferredEndpoint: z.null().optional(),
    expectedRevision: nonNegBigIntStrSchema.optional(),
  }),
  z.strictObject({
    action: z.literal("resetModel"),
    tenant: z.enum(["coda", "siteA", "siteB"]),
    groupKey: z.string().trim().min(1, "分组标识不能为空").max(256, "分组标识过长"),
    modelId: modelIdSchema,
    expectedRevision: nonNegBigIntStrSchema.optional(),
  }),
]);

export const siteTenantSchema = z.enum(["siteA", "siteB"]);

export const siteModelSaveSchema = z.discriminatedUnion("action", [
  z.strictObject({
    action: z.literal("save"),
    tenant: siteTenantSchema,
    modelId: modelIdSchema,
    label: labelSchema,
    mediaType: z.enum(["text", "image", "video", "audio", "music"]),
    defaultMaxTokens: z.number().int().min(1).max(1048576).nullable().optional(),
    enabled: z.boolean(),
    specs: z.record(z.string(), z.unknown()),
    expectedUpdatedAt: z.iso.datetime().nullable(),
  }),
  z.strictObject({
    action: z.literal("delete"),
    tenant: siteTenantSchema,
    modelId: modelIdSchema,
    expectedUpdatedAt: z.iso.datetime(),
  }),
]);

export const siteSettingsSaveSchema = z.strictObject({
  tenant: siteTenantSchema,
  groupHeaders: z
    .array(z.enum(siteGroupHeaderNames))
    .min(1, "至少需要保留一个分组请求头")
    .max(siteGroupHeaderNames.length)
    .refine(items => new Set(items).size === items.length, "分组请求头不能重复"),
  declaredModelsOnly: z.boolean(),
  expectedRevision: nonNegBigIntStrSchema.optional(),
});

export function billingGroupKeyAad(groupId: string, sourceChannelId: string, upstreamGroupId: string): string {
  return `billingGroup:${groupId.toLowerCase()}:${sourceChannelId.toLowerCase()}:${upstreamGroupId.trim()}`;
}

export function buildBillingGroupPersistentName(input: {
  ssoOrigin: string;
  groupId: string;
  bindingRevision: string | bigint | number;
  sourceChannelId: string;
  sourceRevision: string | bigint | number;
  upstreamGroupId: string;
}): string {
  const digest = sha256Hex(
    JSON.stringify([
      input.ssoOrigin,
      input.groupId.toLowerCase(),
      String(input.bindingRevision),
      input.sourceChannelId.toLowerCase(),
      String(input.sourceRevision),
      input.upstreamGroupId.trim(),
    ]),
  ).slice(0, 32);
  return `ssoGroup:${digest}`;
}

export const pricingSourceActionSchema = z.discriminatedUnion("action", [
  z.strictObject({
    action: z.literal("setPricingSource"),
    sourceChannelId: uuidSchema.nullable(),
    pointsPerUsd: pointsPerUsdSchema,
    categoryGroups: z.record(z.string().max(256), z.array(z.string().trim().min(1).max(128)).max(64))
      .refine(v => Object.keys(v).length <= 64, "分类数量过多").optional(),
    categoryGroupIds: z.record(z.string().max(256), z.array(uuidSchema).max(64))
      .refine(v => Object.keys(v).length <= 64, "分类数量过多").optional(),
  }),
  z.strictObject({
    action: z.literal("syncPricingNow"),
  }),
]);

export const mailSaveSchema = z.strictObject({
  apiBaseUrl: z.string().trim().min(1, "邮件服务地址不能为空").max(256),
  from: z.string().trim().min(3, "发件人地址无效").max(256, "发件人地址过长").refine(v => !/[\r\n]/.test(v) && v.includes("@"), "发件人地址必须包含合法邮箱"),
  apiKey: z.string().min(8, "邮件 API Key 长度不能少于 8 位").max(512, "邮件 API Key 过长").refine(v => v === v.trim(), "邮件 API Key 首尾不能包含空白字符").optional(),
});

const capPurposeSaveSchema = z.strictObject({
  siteKey: z.string().trim().max(128, "Cap Site Key 过长"),
  secretKey: z.string().min(8, "Cap Secret Key 长度不能少于 8 位").max(512, "Cap Secret Key 过长").refine(v => v === v.trim(), "Secret Key 首尾不能包含空白字符").optional(),
});

export const turnstileSaveSchema = z.strictObject({
  enabled: z.boolean(),
  provider: z.enum(["turnstile", "cap"]).optional(),
  siteKey: z.string().trim().max(256),
  secretKey: z.string().min(8, "Turnstile Secret Key 长度不能少于 8 位").max(512, "Turnstile Secret Key 过长").refine(v => v === v.trim(), "Secret Key 首尾不能包含空白字符").optional(),
  cap: z.strictObject({
    origin: z.string().trim().max(256, "Cap 服务地址过长"),
    login: capPurposeSaveSchema,
    register: capPurposeSaveSchema,
    resetPassword: capPurposeSaveSchema,
  }).optional(),
});

export const registrationSaveSchema = z.strictObject({
  enabled: z.boolean(),
});

export const relaySaveSchema = z.strictObject({
  mode: z.enum(["server", "worker"]),
  workerOrigin: z.string().trim().max(256),
});

export const paymentSaveSchema = z.strictObject({
  enabled: z.boolean(),
  gatewayOrigin: z.string().trim().min(1, "网关地址不能为空").max(256),
  pid: z.string().trim().regex(/^[0-9]{1,32}$/, "商户号 pid 格式无效"),
  merchantKey: z.string().min(8, "商户密钥长度不能少于 8 位").max(256, "商户密钥长度过长").refine(v => v === v.trim(), "商户密钥首尾不能包含空白字符").optional(),
});

export const allowedClientIds = ["codaWorkbench", "codaDesktop", "newApiSiteA", "newApiSiteB"] as const;
export const clientSaveSchema = z.strictObject({
  clientId: z.enum(allowedClientIds),
  name: z.string().trim().min(1, "客户端名称不能为空").max(64, "客户端名称过长"),
  redirectUris: z.array(z.string().trim().min(1).max(512)).min(1, "至少需要配置一个回调地址").max(16),
  postLogoutRedirectUris: z.array(z.string().trim().min(1).max(512)).max(16),
  allowedTenants: z.array(z.enum(["coda", "siteA", "siteB"])).min(1).max(3).optional(),
  allowedScopes: z.array(z.enum(["openid", "profile", "email", "offline_access", "coda.gateway", "coda.workbench"])).min(1).max(8).optional(),
  enabled: z.boolean(),
  rotateSecret: z.boolean().default(false),
});

export function sameOrderedStrings(left: readonly string[], right: readonly string[]): boolean {
  return left.length === right.length && left.every((item, idx) => item === right[idx]);
}

export function sameStringSet(left: readonly string[], right: readonly string[]): boolean {
  const a = Array.from(new Set(left)).sort();
  const b = Array.from(new Set(right)).sort();
  return sameOrderedStrings(a, b);
}

export function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

// specs 中由价格同步（specPricing、supportedProtocols）或独立字段（preferredProtocol）维护的保留键，不进入能力规格编辑。
const reservedSpecKeys = new Set(["specPricing", "supportedProtocols", "supportedEndpoints", "preferredProtocol", "preferredEndpoint"]);

export function capabilitySpecs(specs: Record<string, unknown> | null | undefined): Record<string, unknown> {
  return Object.fromEntries(Object.entries(specs ?? {}).filter(([key]) => !reservedSpecKeys.has(key)));
}

// 文本模型的首选协议存于 specs 保留键 preferredProtocol，缺省即自动。
export function storedPreferredProtocol(specs: Record<string, unknown> | null | undefined): "openai-responses" | "openai-completions" | undefined {
  const value = specs?.preferredProtocol;
  return value === "openai-responses" || value === "openai-completions" ? value : undefined;
}

export function validateAndNormalizeSpecs(
  mediaType: "text" | "image" | "video" | "audio" | "music",
  modelId: string,
  specs: Record<string, unknown>,
): Record<string, unknown> {
  for (const forbidden of ["id", "modelId", "label", "type", "protocol", "maxOutputTokens", ...reservedSpecKeys]) {
    if (forbidden in specs) {
      throw Object.assign(new Error(`模型规格 specs 不允许包含保留字段 ${forbidden}`), { status: 400 });
    }
  }
  if (mediaType === "text") {
    const parsed = textSpecsSchema.safeParse(specs);
    if (!parsed.success) throw Object.assign(new Error("文本模型 specs 结构无效"), { status: 400 });
    return parsed.data;
  }
  if (mediaType === "image") {
    const parsed = imageSpecsSchema.safeParse(specs);
    if (!parsed.success) throw Object.assign(new Error("图像模型 specs 结构无效"), { status: 400 });
    return parsed.data;
  }
  if (mediaType === "video") {
    const parsed = videoSpecsSchema.safeParse(specs);
    if (!parsed.success) throw Object.assign(new Error("视频模型 specs 结构无效"), { status: 400 });
    return parsed.data;
  }
  if (mediaType === "audio") {
    const parsed = audioSpecsSchema.safeParse(specs);
    if (!parsed.success) throw Object.assign(new Error("语音模型 specs 结构无效"), { status: 400 });
    return parsed.data;
  }
  const parsed = musicSpecsSchema.safeParse(specs);
  if (!parsed.success || (parsed.data.music && parsed.data.music.modelId !== modelId)) {
    throw Object.assign(new Error("音乐模型 specs 结构无效或 music.modelId 与模型 ID 不一致"), { status: 400 });
  }
  return parsed.data;
}

export function validateHttpsRedirectUri(raw: string, label: string): string {
  let parsed: URL;
  try {
    parsed = new URL(raw);
  } catch {
    throw Object.assign(new Error(`${label} 必须是合法的 URL`), { status: 400 });
  }
  if (parsed.username || parsed.password || parsed.hash || raw.includes("*")) {
    throw Object.assign(new Error(`${label} 不得包含凭据、fragment 或通配符`), { status: 400 });
  }
  if (parsed.protocol !== "https:") {
    throw Object.assign(new Error(`${label} 必须使用 https 协议（仅公开原生客户端授权回调允许 http://127.0.0.1:{端口}/oidc/callback）`), { status: 400 });
  }
  if (parsed.hostname === "localhost" || isPrivateOrReservedIp(parsed.hostname)) {
    throw Object.assign(new Error(`${label} 禁止使用本地回环、私网或保留 IP 地址`), { status: 400 });
  }
  return parsed.toString();
}

