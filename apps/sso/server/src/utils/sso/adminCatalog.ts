import { uncategorizedCategoryName } from "@coda/identity/newApi";
import type { SiteCatalogCategoryGroup, SiteModelCatalog, SiteModelMetadata } from "@coda/identity/types";
import { resolveUpstreamCompatModel } from "@coda/providers/compat";
import type { SsoDatabase } from "@/utils/sso/database";
import { capabilitySpecs, defaultPointsPerUsd, maxSafeIntegerBigInt, modelIdSchema, syncedModelSchema, validateAndNormalizeSpecs } from "@/utils/sso/adminSchemas";

// 模型目录与定价换算：渠道目录整理、自动配置建议与定价同步摘要。
export type ExistingModelConfig = {
  label: string;
  mediaType: "text" | "image" | "video" | "audio" | "music";
  billingMode: "tokens" | "perCall" | "perSecond";
  inputPointsPer1m: string;
  outputPointsPer1m: string;
  pointsPerCall: string;
  pointsPerSecond: string;
  defaultMaxTokens: number;
  enabled: boolean;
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
  pricingBillingExpr: string | null;
  pricingManualLocked: boolean;
  pricingSyncStatus: "manual" | "synced" | "stale" | "unsupported" | "missing";
  pricingSyncReason: string | null;
  pricingSyncedAt: Date | null;
};

export type ModelPricingSyncMeta = {
  sourceChannelId: string | null;
  pointsPerUsd: string | null;
  category: string | null;
  group: string | null;
  groupRatio: number | null;
  modelRatio: number | null;
  completionRatio: number | null;
  modelPrice: number | null;
  inputPer1mText: string | null;
  outputPer1mText: string | null;
  perCallText: string | null;
  billingExpr: string | null;
  syncStatus: "synced";

  syncReason: string | null;
  syncedAt: Date | null;
  skipAudit?: boolean;
};

type PowerOf10Rational = { num: bigint; scale: number; den: bigint };

function parsePositiveRational(value: number | undefined): PowerOf10Rational | null {
  if (typeof value !== "number" || !Number.isFinite(value) || value <= 0) return null;
  const raw = String(value).trim().toLowerCase();
  const match = /^([0-9]+)(?:\.([0-9]+))?(?:e([+-]?[0-9]+))?$/.exec(raw);
  if (!match) return null;
  const intPart = match[1]!;
  const fracPart = match[2] ?? "";
  const exp = match[3] ? Number(match[3]) : 0;
  if (!Number.isSafeInteger(exp) || Math.abs(exp) > 100) return null;
  const digits = (intPart + fracPart).replace(/^0+/, "");
  if (!digits) return null;
  let num = BigInt(digits);
  let scale = fracPart.length - exp;
  let den = 1n;
  if (scale > 0) {
    den = 10n ** BigInt(scale);
  } else if (scale < 0) {
    num *= 10n ** BigInt(-scale);
    scale = 0;
  }
  return num > 0n && den > 0n ? { num, scale, den } : null;
}

function formatExactDecimalFromPowerOf10(num: bigint, scale: number): string | null {
  if (num <= 0n || scale < 0 || scale > 48) return null;
  let currentNum = num;
  let currentScale = scale;
  while (currentScale > 0 && currentNum % 10n === 0n) {
    currentNum /= 10n;
    currentScale -= 1;
  }
  const digits = currentNum.toString();
  if (currentScale === 0) return digits;
  if (digits.length <= currentScale) {
    return `0.${"0".repeat(currentScale - digits.length)}${digits}`;
  }
  const splitIdx = digits.length - currentScale;
  return `${digits.slice(0, splitIdx)}.${digits.slice(splitIdx)}`;
}

function ceilDivRationalToPoints(num: bigint, den: bigint): string | null {
  if (num <= 0n || den <= 0n) return null;
  const result = (num + den - 1n) / den;
  if (result <= 0n || result > maxSafeIntegerBigInt) return null;
  return result.toString();
}

function inferMediaType(modelId: string, metadata?: SiteModelMetadata): ExistingModelConfig["mediaType"] {
  const compat = resolveUpstreamCompatModel(modelId, metadata);
  return compat.type === "audio" && compat.protocol === "newApiMusicAsync" ? "music" : compat.type;
}

// 键为分类 id（空串为未分类分组）；键缺失表示使用默认，空数组表示管理员明确不启用该分类。

export function normalizeCategoryGroups(value: unknown): Record<string, string[]> {
  if (!value || typeof value !== "object" || Array.isArray(value)) return {};
  const out: Record<string, string[]> = {};
  for (const [key, raw] of Object.entries(value)) {
    // 兼容旧版单分组字符串；旧版空字符串视为未选择，即键缺失。
    const list = typeof raw === "string" ? (raw.trim() ? [raw] : null) : Array.isArray(raw) ? raw : null;
    if (list) out[key] = [...new Set(list.filter((group): group is string => typeof group === "string").map(group => group.trim()).filter(Boolean))];
  }
  return out;
}

// 旧版单选报告没有 selectedGroups，直接丢弃，等下次同步重建。

function normalizeCategoryReports(value: unknown): SiteCatalogCategoryGroup[] {
  if (!Array.isArray(value)) return [];
  return value.filter((item): item is SiteCatalogCategoryGroup =>
    Array.isArray(item?.selectedGroups) && Array.isArray(item?.options));
}

export function enrichCatalogGroups(groups: SiteModelCatalog["groups"]) {
  return groups.map(group => {
    if (group.subscriptionOnly) {
      return {
        ...group,
        status: "unsupported" as const,
        reason: "订阅专属分组，无按量计费倍率",
      };
    }
    if (group.autoRouting) {
      return {
        ...group,
        status: "unsupported" as const,
        reason: "动态自动路由分组（自动倍率），不作为静态计费分组",
      };
    }
    if (typeof group.ratio !== "number" || !Number.isFinite(group.ratio) || group.ratio <= 0) {
      return {
        ...group,
        status: "unsupported" as const,
        reason: "上游未提供有效正数分组倍率",
      };
    }
    return {
      ...group,
      status: "synced" as const,
      reason: null,
    };
  });
}

export function buildAutoModelSuggestion(
  modelId: string,
  metadata: SiteModelMetadata | undefined,
  pointsPerUsdBigInt: bigint,
  existing?: Partial<ExistingModelConfig>,
) {
  const pricing = metadata?.pricing;
  const base = {
    modelId,
    category: metadata?.category ?? uncategorizedCategoryName,
    group: metadata?.group ?? "",
    groupRatio: pricing?.groupRatio ?? null,
    // 落库的上游原始价格：Token 模型取两个倍率，按次模型取单价或按次倍率。
    basis: {
      modelRatio: null as number | null,
      completionRatio: null as number | null,
      modelPrice: null as number | null,
    },
    exactRates: null as {
      inputPer1mText: string | null;
      outputPer1mText: string | null;
      perCallText: string | null;
      billingExpr: string | null;
    } | null,
  };
  const parsedModelId = modelIdSchema.safeParse(modelId);
  if (!parsedModelId.success) {
    return {
      ...base,
      input: null,
      reason: parsedModelId.error.issues[0]?.message || "模型 ID 格式不符合网关规范（不能包含空白或逗号）",
    };
  }
  if (!metadata) return { ...base, input: null, reason: "上游未提供该模型的价格倍率" };
  if (!pricing) return { ...base, input: null, reason: "上游未提供该模型的价格倍率" };
  // 价格以上游真实计费为准（tiered_expr 取 billing_expr 系数，倍率模型折算为等价表达式），单位美元/百万 Token 或美元/次；
  // 未配置的 37.5 兜底倍率、按秒用量等无法对齐的计价方式由上游解析层标记为 unsupportedReason。
  if (pricing.unsupportedReason) return { ...base, input: null, reason: pricing.unsupportedReason };
  if (pricing.rawQuotaType !== undefined && pricing.rawQuotaType !== 0 && pricing.rawQuotaType !== 1) {
    return { ...base, input: null, reason: "上游计费单位（quota_type）无法确定" };
  }
  if (metadata.subscriptionOnly) {
    return { ...base, input: null, reason: "模型仅在订阅专属分组可用，无按量计费倍率" };
  }
  if (!metadata.group || pricing.groupRatio === undefined) {
    return { ...base, input: null, reason: "模型所属分组缺少有效的数值分组倍率" };
  }
  const groupRatioRational = parsePositiveRational(pricing.groupRatio);
  if (!groupRatioRational) {
    return { ...base, input: null, reason: "模型所属分组倍率无效" };
  }
  const inferredMediaType = inferMediaType(modelId, metadata);
  // 已有记录若因旧版自动同步被误判为 text，允许在重新同步时修正为实际媒体类型。
  const mediaType = existing?.mediaType && (existing.mediaType !== "text" || inferredMediaType === "text")
    ? existing.mediaType
    : inferredMediaType;
  // quota_type=0 的非文本媒体模型（如 seedream-v5-pro、music-*-inspire-*）按倍率折算为按次：每次 USD = model_ratio ÷ 500。
  const ratioPerCall = mediaType !== "text" && pricing.callPrice === undefined && typeof pricing.modelRatio === "number" && pricing.modelRatio > 0
    ? pricing.modelRatio / 500
    : undefined;
  const callUsd = pricing.callPrice ?? ratioPerCall;
  const billingMode = callUsd !== undefined ? "perCall" : "tokens";
  if (billingMode === "tokens" && (mediaType !== "text" || !pricing.tokenPrices)) {
    return { ...base, input: null, reason: "非文本媒体模型缺少有效的按次价格或倍率" };
  }
  let basis = base.basis;
  let inputPointsPer1m = "0";
  let outputPointsPer1m = "0";
  let pointsPerCall = "0";
  let inputPer1mText: string | null = null;
  let outputPer1mText: string | null = null;
  let perCallText: string | null = null;
  // 美元价 × 分组倍率 × 积分换算 = 积分（精确十进制）；整数列存 quota = 积分 × 500000，向上取整。
  const toPoints = (usdPrice: number) => {
    const rational = parsePositiveRational(usdPrice);
    if (!rational) return null;
    const text = formatExactDecimalFromPowerOf10(
      rational.num * groupRatioRational.num * pointsPerUsdBigInt,
      rational.scale + groupRatioRational.scale,
    );
    const quota = ceilDivRationalToPoints(
      rational.num * groupRatioRational.num * pointsPerUsdBigInt * 500000n,
      rational.den * groupRatioRational.den,
    );
    return text && quota ? { text, quota } : null;
  };
  if (billingMode === "tokens") {
    const { input: inputUsd, output: outputUsd } = pricing.tokenPrices!;
    if (!(inputUsd > 0) || !(outputUsd > 0)) {
      return { ...base, input: null, reason: "上游输入或输出单价为 0 或非正数，不支持免费或零价自动同步" };
    }
    const input = toPoints(inputUsd);
    const output = toPoints(outputUsd);
    if (!input || !output) return { ...base, input: null, reason: "Token 单价无法精确表示为有效定点费率" };
    inputPer1mText = input.text;
    outputPer1mText = output.text;
    inputPointsPer1m = input.quota;
    outputPointsPer1m = output.quota;
    // tiered_expr 模型的 model_ratio 只是未配置的兜底占位，不记为价格依据。
    const tiered = Boolean(pricing.billingExpr) && pricing.effectiveExpr === pricing.billingExpr;
    basis = {
      modelRatio: tiered ? null : pricing.modelRatio ?? null,
      completionRatio: tiered ? null : pricing.completionRatio ?? null,
      modelPrice: null,
    };
  } else {
    if (!(callUsd! > 0)) return { ...base, input: null, reason: "上游按次调用价格为 0 或非正数，不支持免费或零价自动同步" };
    const call = toPoints(callUsd!);
    if (!call) return { ...base, input: null, reason: "按次价格无法精确表示为有效定点费率" };
    perCallText = call.text;
    pointsPerCall = call.quota;
    // 倍率折算的按次模型只记录 model_ratio（无 model_price），与上游按次单价模型区分。
    basis = ratioPerCall !== undefined
      ? { modelRatio: pricing.modelRatio ?? null, completionRatio: null, modelPrice: null }
      : { modelRatio: null, completionRatio: null, modelPrice: callUsd! };
  }
  const compatLabel = resolveUpstreamCompatModel(modelId, metadata).label;
  const candidateLabel = (existing?.label ?? (compatLabel || modelId)).trim().slice(0, 128) || modelId;
  // 媒体类型被自动修正时，旧类型的能力规格不适用于新类型；数据库中的 specPricing 由 upsert 单独保留。
  const candidateSpecs = existing?.mediaType === mediaType && existing.specs && typeof existing.specs === "object" && !Array.isArray(existing.specs)
    ? capabilitySpecs(existing.specs)
    : {};
  let normalizedSpecs: Record<string, unknown>;
  try {
    normalizedSpecs = validateAndNormalizeSpecs(mediaType, modelId, candidateSpecs);
  } catch (specErr) {
    return {
      ...base,
      input: null,
      reason: specErr instanceof Error ? specErr.message : "现有模型规格 specs 校验未通过，需人工检查后同步",
    };
  }
  const rawCandidateInput = {
    modelId,
    label: candidateLabel,
    mediaType,
    billingMode,
    inputPointsPer1m,
    outputPointsPer1m,
    pointsPerCall,
    defaultMaxTokens: existing?.defaultMaxTokens ?? 4096,
    enabled: existing?.enabled ?? true,
    specs: normalizedSpecs,
  };
  const parsedCandidateInput = syncedModelSchema.safeParse(rawCandidateInput);
  if (!parsedCandidateInput.success) {
    return {
      ...base,
      input: null,
      reason: parsedCandidateInput.error.issues[0]?.message || "模型配置字段超出网关允许范围",
    };
  }
  return {
    ...base,
    basis,
    exactRates: {
      inputPer1mText,
      outputPer1mText,
      perCallText,
      billingExpr: billingMode === "tokens" ? (pricing.effectiveExpr ?? null) : null,
    },
    input: rawCandidateInput,
    reason: null,
  };
}

export async function readPricingSyncSummary(sqlOrTx: SsoDatabase["sql"]) {
  const rows = await sqlOrTx`
      SELECT ps."sourceChannelId",
             c."name" AS "sourceChannelName",
             COALESCE(c."enabled", false) AS "sourceChannelEnabled",
             (c."sealedAccessToken" IS NOT NULL) AS "sourceChannelHasToken",
             ps."pointsPerUsd"::text AS "pointsPerUsd",
             ps."categoryGroups",
             ps."categoryGroupReports",
             ps."sourceRevision"::text AS "sourceRevision",
             ps."syncStatus",
             ps."lastAttemptAt",
             ps."lastSuccessAt",
             ps."lastError",
             ps."upstreamUserGroup",
             ps."categories",
             ps."groups",
             ps."updatedAt"
      FROM "pricingSyncState" ps
      LEFT JOIN "channels" c ON c."id" = ps."sourceChannelId"
      WHERE ps."id" = 1
    ` as {
    sourceChannelId: string | null;
    sourceChannelName: string | null;
    sourceChannelEnabled: boolean;
    sourceChannelHasToken: boolean;
    pointsPerUsd: string;
    categoryGroups: unknown;
    categoryGroupReports: unknown;
    sourceRevision: string;
    syncStatus: "disabled" | "idle" | "syncing" | "succeeded" | "partial" | "failed" | "sourceInvalid";
    lastAttemptAt: Date | null;
    lastSuccessAt: Date | null;
    lastError: string | null;
    upstreamUserGroup: string | null;
    categories: unknown[];
    groups: unknown[];
    updatedAt: Date;
  }[];
  const row = rows[0];
  if (!row) {
    return {
      sourceChannelId: null,
      sourceChannelName: null,
      sourceChannelEnabled: false,
      sourceChannelHasToken: false,
      pointsPerUsd: defaultPointsPerUsd,
      categoryGroups: {},
      categoryGroupReports: [],
      sourceRevision: "1",
      syncStatus: "disabled" as const,
      lastAttemptAt: null,
      lastSuccessAt: null,
      lastError: null,
      upstreamUserGroup: null,
      categories: [],
      groups: [],
      counts: { listed: 0, routable: 0, unrouted: 0 },
      updatedAt: new Date(0).toISOString(),
    };
  }
  const countRows = await sqlOrTx`
      SELECT COUNT(*)::int AS "listed",
             COUNT(*) FILTER (WHERE mp."enabled" AND EXISTS (
               SELECT 1 FROM "channels" c WHERE c."enabled" AND c."models" ? mp."modelId"
             ))::int AS "routable"
      FROM "modelPrices" mp
      WHERE mp."pricingSyncStatus" IN ('synced', 'stale')
        AND mp."pricingSourceChannelId" = ${row.sourceChannelId}::uuid
        AND mp."pricingSyncedAt" IS NOT NULL
        AND mp."billingMode" IN ('tokens', 'perCall')
    ` as { listed: number; routable: number }[];
  const listed = Number(countRows[0]?.listed ?? 0);
  const routable = Number(countRows[0]?.routable ?? 0);
  return {
    sourceChannelId: row.sourceChannelId ? row.sourceChannelId.toLowerCase() : null,
    sourceChannelName: row.sourceChannelName ?? null,
    sourceChannelEnabled: Boolean(row.sourceChannelEnabled),
    sourceChannelHasToken: Boolean(row.sourceChannelHasToken),
    pointsPerUsd: String(row.pointsPerUsd),
    categoryGroups: normalizeCategoryGroups(row.categoryGroups),
    categoryGroupReports: normalizeCategoryReports(row.categoryGroupReports),
    sourceRevision: String(row.sourceRevision),
    syncStatus: row.syncStatus,
    lastAttemptAt: row.lastAttemptAt ? row.lastAttemptAt.toISOString() : null,
    lastSuccessAt: row.lastSuccessAt ? row.lastSuccessAt.toISOString() : null,
    lastError: row.lastError ?? null,
    upstreamUserGroup: row.upstreamUserGroup ?? null,
    categories: Array.isArray(row.categories) ? row.categories : [],
    groups: Array.isArray(row.groups) ? row.groups : [],
    counts: { listed, routable, unrouted: listed - routable },
    updatedAt: row.updatedAt.toISOString(),
  };
}
