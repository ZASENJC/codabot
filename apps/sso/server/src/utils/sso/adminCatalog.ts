import { uncategorizedCategoryName } from "@coda/identity/newApi";
import type { OpenAiWireProtocol, SiteModelCatalog, SiteModelMetadata } from "@coda/identity/types";
import { resolveUpstreamCompatModel } from "@coda/providers/compat";
import type { SsoDatabase } from "@/utils/sso/database";
import { capabilitySpecs, defaultPointsPerUsd, maxSafeIntegerBigInt, modelIdSchema, syncedModelSchema, validateAndNormalizeSpecs } from "@/utils/sso/adminSchemas";

// 模型目录、基础定价换算、渠道目录视图与独立计费分组归属重算。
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
  billingGroupId: string | null;
  billingGroupReason: string | null;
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
  billingGroupId?: string | null;
  billingGroupReason?: string | null;
  groupRatio: number | null;
  modelRatio: number | null;
  completionRatio: number | null;
  modelPrice: number | null;
  inputPer1mText: string | null;
  outputPer1mText: string | null;
  perCallText: string | null;
  billingExpr: string | null;
  supportedProtocols?: OpenAiWireProtocol[];
  syncStatus: "synced" | "stale";
  syncReason: string | null;
  syncedAt: Date | null;
  skipAudit?: boolean;
};

export type ChannelCatalogSyncStatus = "idle" | "synced" | "stale" | "error" | "sourceInvalid" | "disabled";
export type BillingGroupSyncStatus = "idle" | "synced" | "stale" | "error" | "sourceInvalid";

export type ChannelCatalogGroupView = {
  id: string;
  label: string;
  ratio?: number;
  subscriptionOnly: boolean;
  autoRouting?: boolean;
  modelIds: string[];
};

export type ChannelCatalogView = {
  groups: ChannelCatalogGroupView[];
  modelCount: number;
  groupCount: number;
  syncStatus: ChannelCatalogSyncStatus;
  lastAttemptAt: string | null;
  lastSuccessAt: string | null;
  lastError: string | null;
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

export function inferMediaType(modelId: string, metadata?: SiteModelMetadata): ExistingModelConfig["mediaType"] {
  const compat = resolveUpstreamCompatModel(modelId, metadata);
  return compat.type === "audio" && compat.protocol === "newApiMusicAsync" ? "music" : compat.type;
}

// 从全量目录快照中读取某个上游分组覆盖的模型列表（优先读 groups[].modelIds，兜底合并 modelMetadata[].groups）。
export function getCatalogGroupModelIds(catalog: SiteModelCatalog | null | undefined, groupId: string): string[] {
  if (!catalog || !groupId) return [];
  const trimmedGroup = groupId.trim();
  if (!trimmedGroup) return [];
  const availableSet = Array.isArray(catalog.availableModelIds) && catalog.availableModelIds.length
    ? new Set(catalog.availableModelIds)
    : null;
  const groupEntry = Array.isArray(catalog.groups)
    ? catalog.groups.find(g => g.id === trimmedGroup) as (SiteModelCatalog["groups"][number] & { modelIds?: unknown }) | undefined
    : undefined;
  const fromGroupEntry = Array.isArray(groupEntry?.modelIds)
    ? groupEntry.modelIds.filter((id): id is string => typeof id === "string" && id.trim().length > 0 && (!availableSet || availableSet.has(id)))
    : [];
  const fromMetadata: string[] = [];
  const metadataMap = catalog.modelMetadata ?? {};
  const candidateModels = Array.isArray(catalog.availableModelIds) && catalog.availableModelIds.length
    ? catalog.availableModelIds
    : Object.keys(metadataMap);
  for (const modelId of candidateModels) {
    const meta = metadataMap[modelId];
    if (!meta) continue;
    if ((Array.isArray(meta.groups) && meta.groups.includes(trimmedGroup)) || meta.group === trimmedGroup) {
      fromMetadata.push(modelId);
    }
  }
  return Array.from(new Set([...fromGroupEntry, ...fromMetadata]));
}

export function normalizeFullCatalog(catalog: SiteModelCatalog): SiteModelCatalog {
  const availableModelIds = Array.from(
    new Set(
      (Array.isArray(catalog.availableModelIds) ? catalog.availableModelIds : [])
        .filter((id): id is string => typeof id === "string" && id.trim().length > 0),
    ),
  );
  const modelIds = Array.from(
    new Set(
      (Array.isArray(catalog.modelIds) && catalog.modelIds.length ? catalog.modelIds : availableModelIds)
        .filter((id): id is string => typeof id === "string" && id.trim().length > 0),
    ),
  );
  const rawGroups = Array.isArray(catalog.groups) ? catalog.groups : [];
  const normalizedBase: SiteModelCatalog = {
    ...catalog,
    availableModelIds,
    modelIds,
    modelMetadata: catalog.modelMetadata ?? {},
    groups: rawGroups,
    categories: Array.isArray(catalog.categories) ? catalog.categories : [],
    categoryGroups: Array.isArray(catalog.categoryGroups) ? catalog.categoryGroups : [],
    unresolvedModels: Array.isArray(catalog.unresolvedModels) ? catalog.unresolvedModels : [],
  };
  const groups = rawGroups.map(group => ({
    ...group,
    modelIds: getCatalogGroupModelIds(normalizedBase, group.id),
  }));
  return {
    ...normalizedBase,
    groups,
  };
}

export function formatChannelCatalogView(row: {
  enabled: boolean;
  models: unknown;
  catalog: SiteModelCatalog | null;
  syncStatus: string | null;
  lastAttemptAt: Date | null;
  lastSuccessAt: Date | null;
  lastError: string | null;
}): ChannelCatalogView {
  const normalized = row.catalog ? normalizeFullCatalog(row.catalog) : null;
  const groups: ChannelCatalogGroupView[] = normalized
    ? normalized.groups.map(group => {
        const modelIds = getCatalogGroupModelIds(normalized, group.id);
        return {
          id: group.id,
          label: group.label,
          ...(typeof group.ratio === "number" && Number.isFinite(group.ratio) ? { ratio: group.ratio } : {}),
          subscriptionOnly: Boolean(group.subscriptionOnly),
          ...(group.autoRouting ? { autoRouting: true } : {}),
          modelIds,
        };
      })
    : [];
  const fallbackModels = Array.isArray(row.models) ? row.models : [];
  const rawStatus = row.syncStatus;
  const syncStatus: ChannelCatalogSyncStatus =
    rawStatus === "synced" || rawStatus === "stale" || rawStatus === "error" || rawStatus === "sourceInvalid" || rawStatus === "disabled" || rawStatus === "idle"
      ? rawStatus
      : (row.enabled ? "idle" : "disabled");
  return {
    groups,
    modelCount: normalized ? normalized.availableModelIds.length : fallbackModels.length,
    groupCount: groups.length,
    syncStatus,
    lastAttemptAt: row.lastAttemptAt ? row.lastAttemptAt.toISOString() : null,
    lastSuccessAt: row.lastSuccessAt ? row.lastSuccessAt.toISOString() : null,
    lastError: row.lastError ?? null,
  };
}

// 基础价格换算：不再乘上游 groupRatio，基础 pricingGroup 固定为 "base"、pricingGroupRatio 恒为 1；
// 分组倍率改由本地 billingGroups.ratio 在请求预扣时单独乘一次。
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
    group: "base",
    groupRatio: 1,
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
  if (!metadata || !pricing) {
    return { ...base, input: null, reason: "上游未提供该模型的价格倍率" };
  }
  if (pricing.unsupportedReason) {
    return { ...base, input: null, reason: pricing.unsupportedReason };
  }
  if (pricing.rawQuotaType !== undefined && pricing.rawQuotaType !== 0 && pricing.rawQuotaType !== 1) {
    return { ...base, input: null, reason: "上游计费单位（quota_type）无法确定" };
  }
  const inferredMediaType = inferMediaType(modelId, metadata);
  const mediaType = existing?.mediaType && (existing.mediaType !== "text" || inferredMediaType === "text")
    ? existing.mediaType
    : inferredMediaType;
  // 任务用量表达式按请求的时长、次数、分辨率求值，不存固定单价，也不折算占位倍率。
  const taskUsageExpr = pricing.usagePrices?.length ? pricing.effectiveExpr : undefined;
  if (taskUsageExpr && mediaType === "text") {
    return { ...base, input: null, reason: "按时长或分辨率计价的任务表达式仅适用于媒体模型" };
  }
  const ratioPerCall = !taskUsageExpr && mediaType !== "text" && pricing.callPrice === undefined && typeof pricing.modelRatio === "number" && pricing.modelRatio > 0
    ? pricing.modelRatio / 500
    : undefined;
  const callUsd = pricing.callPrice ?? ratioPerCall;
  const billingMode = taskUsageExpr || callUsd !== undefined ? "perCall" : "tokens";
  if (billingMode === "tokens" && (mediaType !== "text" || !pricing.tokenPrices)) {
    return { ...base, input: null, reason: "非文本媒体模型缺少有效的按次价格或倍率" };
  }
  let basis = base.basis;
  let inputPointsPer1m = "0";
  let outputPointsPer1m = "0";
  let pointsPerCall = "0";
  let inputPer1mText: string | null = null;
  let outputPer1mText: string | null = null;
  let perCallText: string | null;
  // 美元基础价 × 积分换算 = 基础积分（精确十进制）；整数列存 quota = 基础积分 × 500000，向上取整。
  const toBasePoints = (usdPrice: number) => {
    const rational = parsePositiveRational(usdPrice);
    if (!rational) return null;
    const text = formatExactDecimalFromPowerOf10(
      rational.num * pointsPerUsdBigInt,
      rational.scale,
    );
    const quota = ceilDivRationalToPoints(
      rational.num * pointsPerUsdBigInt * 500000n,
      rational.den,
    );
    return text && quota ? { text, quota } : null;
  };
  if (billingMode === "tokens") {
    perCallText = null;
    const { input: inputUsd, output: outputUsd } = pricing.tokenPrices!;
    if (!(inputUsd > 0) || !(outputUsd > 0)) {
      return { ...base, input: null, reason: "上游输入或输出单价为 0 或非正数，不支持免费或零价自动同步" };
    }
    const input = toBasePoints(inputUsd);
    const output = toBasePoints(outputUsd);
    if (!input || !output) return { ...base, input: null, reason: "Token 单价无法精确表示为有效定点费率" };
    inputPer1mText = input.text;
    outputPer1mText = output.text;
    inputPointsPer1m = input.quota;
    outputPointsPer1m = output.quota;
    const tiered = Boolean(pricing.billingExpr) && pricing.effectiveExpr === pricing.billingExpr;
    basis = {
      modelRatio: tiered ? null : pricing.modelRatio ?? null,
      completionRatio: tiered ? null : pricing.completionRatio ?? null,
      modelPrice: null,
    };
  } else if (taskUsageExpr) {
    perCallText = null;
  } else {
    if (!(callUsd! > 0)) return { ...base, input: null, reason: "上游按次调用价格为 0 或非正数，不支持免费或零价自动同步" };
    const call = toBasePoints(callUsd!);
    if (!call) return { ...base, input: null, reason: "按次价格无法精确表示为有效定点费率" };
    perCallText = call.text;
    pointsPerCall = call.quota;
    basis = ratioPerCall !== undefined
      ? { modelRatio: pricing.modelRatio ?? null, completionRatio: null, modelPrice: null }
      : { modelRatio: null, completionRatio: null, modelPrice: callUsd! };
  }
  const compatLabel = resolveUpstreamCompatModel(modelId, metadata).label;
  const candidateLabel = (existing?.label ?? (compatLabel || modelId)).trim().slice(0, 128) || modelId;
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
      billingExpr: billingMode === "tokens" ? (pricing.effectiveExpr ?? null) : (taskUsageExpr ?? null),
    },
    input: rawCandidateInput,
    reason: null,
  };
}

// 重算所有计费分组的状态与模型归属。
// 死锁约束：固定按 channels -> channelCatalogs -> billingGroups -> modelPrices -> modelBillingGroups 顺序加锁，与网关 holdForRequest 保持一致；
// 调用方须持有 ssoAdmin:write 独占锁，预扣与派发持共享锁读取 modelBillingGroups，因此归属表不再逐行加锁。
// 多分组归属：模型可同时属于多个本地分组（用户按分组条目选择），全部写入 modelBillingGroups；
// modelPrices.billingGroupId 为主分组（裸模型 ID 所指，首次指定后固定），billingGroupReason 仅在没有任何可用分组时给出原因。
export async function recomputeModelBillingGroupsInTx(tx: SsoDatabase["sql"]) {
  const channelRows = await tx`
    SELECT "id", "name", "enabled", "sealedAccessToken"
    FROM "channels"
    ORDER BY "id" ASC
    FOR SHARE
  ` as {
    id: string;
    name: string;
    enabled: boolean;
    sealedAccessToken: string | null;
  }[];

  const catalogRows = await tx`
    SELECT "channelId", "catalog", "sourceRevision"::text AS "sourceRevision",
           "syncStatus", "lastSuccessAt", "lastError"
    FROM "channelCatalogs"
    ORDER BY "channelId" ASC
    FOR SHARE
  ` as {
    channelId: string;
    catalog: SiteModelCatalog | null;
    sourceRevision: string;
    syncStatus: ChannelCatalogSyncStatus;
    lastSuccessAt: Date | null;
    lastError: string | null;
  }[];

  const groupRows = await tx`
    SELECT "id", "label", "ratio", "sourceChannelId", "upstreamGroupId",
           "sealedApiKey", "credentialRevision"::text AS "credentialRevision",
           "bindingRevision"::text AS "bindingRevision",
           "syncStatus", "syncError", "conflictModelIds", "createdAt"
    FROM "billingGroups"
    ORDER BY "id" ASC
    FOR UPDATE
  ` as {
    id: string;
    label: string;
    ratio: number | null;
    sourceChannelId: string | null;
    upstreamGroupId: string | null;
    sealedApiKey: string | null;
    credentialRevision: string | null;
    bindingRevision: string;
    syncStatus: BillingGroupSyncStatus;
    syncError: string | null;
    conflictModelIds: unknown;
    createdAt: Date;
  }[];

  const modelRows = await tx`
    SELECT "modelId", "billingGroupId", "billingGroupReason", "primaryGroupRetired"
    FROM "modelPrices"
    ORDER BY "modelId" ASC
    FOR UPDATE
  ` as {
    modelId: string;
    billingGroupId: string | null;
    billingGroupReason: string | null;
    primaryGroupRetired: boolean;
  }[];

  const membershipRows = await tx`
    SELECT "modelId", "billingGroupId" FROM "modelBillingGroups"
  ` as { modelId: string; billingGroupId: string }[];

  const channelMap = new Map(channelRows.map(ch => [ch.id.toLowerCase(), ch]));
  const catalogMap = new Map(
    catalogRows.map(cat => [
      cat.channelId.toLowerCase(),
      {
        ...cat,
        normalizedCatalog: cat.catalog ? normalizeFullCatalog(cat.catalog) : null,
      },
    ]),
  );

  type GroupEvaluation = {
    id: string;
    label: string;
    channelEnabled: boolean;
    catalogUsable: boolean;
    keyValid: boolean;
    syncStatus: BillingGroupSyncStatus;
    syncError: string | null;
  };

  // 按创建时间遍历，使每个模型的归属列表首项即主分组。
  const groupsByCreation = [...groupRows].sort((left, right) =>
    left.createdAt.getTime() - right.createdAt.getTime() || left.id.toLowerCase().localeCompare(right.id.toLowerCase()));
  const groupsByModel = new Map<string, { id: string; label: string }[]>();
  for (const bg of groupsByCreation) {
    const groupId = bg.id.toLowerCase();
    const chId = bg.sourceChannelId?.toLowerCase() ?? null;
    const upstreamGroupId = bg.upstreamGroupId?.trim() ?? null;
    if (!chId || !upstreamGroupId) continue;
    const ch = channelMap.get(chId);
    const cat = catalogMap.get(chId);
    if (!ch || !cat?.normalizedCatalog || !cat.lastSuccessAt) continue;
    const upstreamGroup = cat.normalizedCatalog.groups.find(g => g.id === upstreamGroupId);
    if (!upstreamGroup || upstreamGroup.subscriptionOnly || upstreamGroup.autoRouting || upstreamGroupId === "auto") {
      continue;
    }
    const coveredModels = getCatalogGroupModelIds(cat.normalizedCatalog, upstreamGroupId);
    for (const modelId of coveredModels) {
      const list = groupsByModel.get(modelId) ?? [];
      list.push({ id: groupId, label: bg.label });
      groupsByModel.set(modelId, list);
    }
  }

  const groupEvalMap = new Map<string, GroupEvaluation>();
  for (const bg of groupRows) {
    const groupId = bg.id.toLowerCase();
    const chId = bg.sourceChannelId?.toLowerCase() ?? null;
    const upstreamGroupId = bg.upstreamGroupId?.trim() ?? null;
    const ch = chId ? channelMap.get(chId) : undefined;
    const cat = chId ? catalogMap.get(chId) : undefined;
    const upstreamGroup = cat?.normalizedCatalog && upstreamGroupId
      ? cat.normalizedCatalog.groups.find(g => g.id === upstreamGroupId)
      : undefined;

    let nextSyncStatus: BillingGroupSyncStatus = bg.syncStatus;
    let nextSyncError: string | null = bg.syncError;
    let channelEnabled = false;
    let catalogUsable = false;
    let keyValid = false;

    if (!chId || !upstreamGroupId) {
      nextSyncStatus = "idle";
      nextSyncError = bg.syncError ?? "尚未选择上游渠道与分组";
    } else if (!ch) {
      nextSyncStatus = "error";
      nextSyncError = "关联的上游渠道不存在";
    } else {
      channelEnabled = Boolean(ch.enabled);
      // sourceInvalid 必须等待重新认证成功才可恢复，不能因存有历史快照而在重算时回退为 stale/synced。
      const ratio = Number(bg.ratio);
      if (!Number.isFinite(ratio) || ratio <= 0 || ratio > 1000) {
        nextSyncStatus = "error";
        nextSyncError = "请明确填写有效的本地分组倍率";
      } else if (!ch.sealedAccessToken || cat?.syncStatus === "sourceInvalid" || bg.syncStatus === "sourceInvalid") {
        nextSyncStatus = "sourceInvalid";
        nextSyncError = cat?.lastError ?? bg.syncError ?? "上游渠道访问令牌已失效或未配置";
      } else if (!cat || !cat.normalizedCatalog || !cat.lastSuccessAt) {
        nextSyncStatus = cat?.syncStatus === "error" ? "error" : "idle";
        nextSyncError = cat?.lastError ?? "等待上游渠道目录同步";
      } else if (!upstreamGroup) {
        nextSyncStatus = "error";
        nextSyncError = `上游渠道目录中不存在分组 "${upstreamGroupId}"`;
      } else if (upstreamGroup.subscriptionOnly || upstreamGroup.autoRouting || upstreamGroupId === "auto") {
        nextSyncStatus = "error";
        nextSyncError = `上游分组 "${upstreamGroupId}" 为订阅或自动路由分组，不可作为固定计费分组`;
      } else {
        catalogUsable = cat.syncStatus === "synced" || cat.syncStatus === "stale";
        keyValid = Boolean(
          bg.sealedApiKey &&
          bg.credentialRevision !== null &&
          String(bg.credentialRevision) === String(cat.sourceRevision),
        );
        if (keyValid && catalogUsable) {
          nextSyncStatus = cat.syncStatus === "stale" ? "stale" : "synced";
          if (cat.syncStatus === "stale") {
            nextSyncError = cat.lastError ?? "渠道目录最近一次刷新失败，当前沿用上次有效快照";
          } else {
            nextSyncError = null;
          }
        } else if (!catalogUsable) {
          nextSyncStatus = cat.syncStatus === "error" ? "error" : "idle";
          nextSyncError = cat.lastError ?? "上游渠道目录当前不可用";
        } else if (bg.syncStatus === "error") {
          nextSyncStatus = "error";
          nextSyncError = bg.syncError ?? "分组访问密钥同步失败";
        } else {
          nextSyncStatus = "idle";
          nextSyncError = bg.syncError ?? "等待签发分组访问密钥";
        }
      }
    }

    const hadConflicts = Array.isArray(bg.conflictModelIds) && bg.conflictModelIds.length > 0;
    if (bg.syncStatus !== nextSyncStatus || (bg.syncError ?? null) !== nextSyncError || hadConflicts) {
      await tx`
        UPDATE "billingGroups"
        SET "syncStatus" = ${nextSyncStatus},
            "syncError" = ${nextSyncError},
            "conflictModelIds" = '[]'::jsonb,
            "updatedAt" = now()
        WHERE "id" = ${groupId}::uuid
      `;
    }

    groupEvalMap.set(groupId, {
      id: groupId,
      label: bg.label,
      channelEnabled,
      catalogUsable,
      keyValid,
      syncStatus: nextSyncStatus,
      syncError: nextSyncError,
    });
  }

  const groupUnavailableReason = (group: { id: string; label: string }): string | null => {
    const evalState = groupEvalMap.get(group.id)!;
    if (!evalState.channelEnabled) return `所属分组「${group.label}」关联的上游渠道已停用`;
    if (!evalState.catalogUsable) return evalState.syncError ?? `所属分组「${group.label}」渠道目录不可用`;
    if (!evalState.keyValid || (evalState.syncStatus !== "synced" && evalState.syncStatus !== "stale")) {
      return evalState.syncError ?? `所属分组「${group.label}」尚未完成访问密钥同步`;
    }
    return null;
  };

  const currentMembership = new Set(membershipRows.map(row => `${row.modelId}\n${row.billingGroupId.toLowerCase()}`));
  const nextMembership = new Set<string>();
  for (const mp of modelRows) {
    const claiming = groupsByModel.get(mp.modelId) ?? [];
    for (const group of claiming) nextMembership.add(`${mp.modelId}\n${group.id}`);
    // 主分组决定裸模型 ID 走哪个分组，一经指定不再改指：原分组不再包含该模型时裸 ID 失效，由用户重新选择分组条目，
    // 不静默换到其他渠道与倍率。只有从未指定过的模型才取最早创建的所属分组；
    // 主分组被删除的模型由删除分组标记 primaryGroupRetired，主分组保持为空，裸 ID 永久失效。
    const prevGroupId = mp.billingGroupId ? mp.billingGroupId.toLowerCase() : null;
    const nextBillingGroupId = prevGroupId ?? (mp.primaryGroupRetired ? null : claiming[0]?.id ?? null);
    // 任一所属分组可用即视为模型可路由；全部不可用时给出主分组（不再所属时取最早的所属分组）的原因。
    const reasonGroup = claiming.find(group => group.id === nextBillingGroupId) ?? claiming[0];
    const nextReason = !reasonGroup
      ? "未归属任何计费分组"
      : claiming.some(group => groupUnavailableReason(group) === null) ? null : groupUnavailableReason(reasonGroup);

    const prevReason = mp.billingGroupReason ?? null;
    if (prevGroupId !== nextBillingGroupId || prevReason !== nextReason) {
      await tx`
        UPDATE "modelPrices"
        SET "billingGroupId" = ${nextBillingGroupId}::uuid,
            "billingGroupReason" = ${nextReason},
            "updatedAt" = now()
        WHERE "modelId" = ${mp.modelId}
      `;
    }
  }

  // 归属表只增删差异行，避免每次重算整表重写。
  for (const key of currentMembership) {
    if (nextMembership.has(key)) continue;
    const [modelId, billingGroupId] = key.split("\n") as [string, string];
    await tx`DELETE FROM "modelBillingGroups" WHERE "modelId" = ${modelId} AND "billingGroupId" = ${billingGroupId}::uuid`;
  }
  for (const key of nextMembership) {
    if (currentMembership.has(key)) continue;
    const [modelId, billingGroupId] = key.split("\n") as [string, string];
    await tx`INSERT INTO "modelBillingGroups" ("modelId", "billingGroupId") VALUES (${modelId}, ${billingGroupId}::uuid)`;
  }
}

export async function readPricingSyncSummary(sqlOrTx: SsoDatabase["sql"]) {
  const rows = await sqlOrTx`
      SELECT ps."sourceChannelId",
             c."name" AS "sourceChannelName",
             COALESCE(c."enabled", false) AS "sourceChannelEnabled",
             (c."sealedAccessToken" IS NOT NULL) AS "sourceChannelHasToken",
             ps."pointsPerUsd"::text AS "pointsPerUsd",
             ps."sourceRevision"::text AS "sourceRevision",
             ps."catalogSourceRevision"::text AS "catalogSourceRevision",
             ps."syncStatus",
             ps."lastAttemptAt",
             ps."lastSuccessAt",
             ps."lastError",
             ps."upstreamUserGroup",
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
    sourceRevision: string;
    catalogSourceRevision: string | null;
    syncStatus: "disabled" | "idle" | "syncing" | "succeeded" | "partial" | "failed" | "sourceInvalid";
    lastAttemptAt: Date | null;
    lastSuccessAt: Date | null;
    lastError: string | null;
    upstreamUserGroup: string | null;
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
      sourceRevision: "1",
      catalogSourceRevision: null,
      syncStatus: "disabled" as const,
      lastAttemptAt: null,
      lastSuccessAt: null,
      lastError: null,
      upstreamUserGroup: null,
      counts: { listed: 0, routable: 0, unrouted: 0 },
      updatedAt: new Date(0).toISOString(),
    };
  }
  const countRows = await sqlOrTx`
      SELECT COUNT(*)::int AS "listed",
             COUNT(*) FILTER (
               WHERE mp."enabled" = true
                 AND mp."billingGroupId" IS NOT NULL
                 AND mp."billingGroupReason" IS NULL
                 AND EXISTS (
                   SELECT 1
                   FROM "pricingSyncState" ps
                   JOIN "channels" pc ON pc."id" = ps."sourceChannelId"
                   JOIN "channelCatalogs" pcc ON pcc."channelId" = pc."id"
                   WHERE ps."id" = 1
                     AND mp."pricingSourceChannelId" = ps."sourceChannelId"
                     AND pc."enabled" = true
                     AND pcc."lastSuccessAt" IS NOT NULL
                     AND pcc."syncStatus" IN ('synced', 'stale')
                     AND ps."catalogSourceRevision" IS NOT NULL
                     AND ps."catalogSourceRevision" = pcc."sourceRevision"
                 )
                 AND EXISTS (
                   SELECT 1
                   FROM "modelBillingGroups" mbg
                   JOIN "billingGroups" bg ON bg."id" = mbg."billingGroupId"
                   JOIN "channels" c ON c."id" = bg."sourceChannelId"
                   JOIN "channelCatalogs" cc ON cc."channelId" = c."id"
                   WHERE mbg."modelId" = mp."modelId"
                     AND bg."sourceChannelId" IS NOT NULL
                     AND bg."upstreamGroupId" IS NOT NULL
                     AND bg."ratio" > 0 AND bg."ratio" <= 1000
                   AND bg."sealedApiKey" IS NOT NULL
                     AND bg."syncStatus" IN ('synced', 'stale')
                     AND bg."credentialRevision" IS NOT NULL
                     AND bg."credentialRevision" = cc."sourceRevision"
                     AND c."enabled" = true
                     AND cc."lastSuccessAt" IS NOT NULL
                     AND cc."syncStatus" IN ('synced', 'stale')
                 )
             )::int AS "routable"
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
    sourceRevision: String(row.sourceRevision),
    catalogSourceRevision: row.catalogSourceRevision !== null && row.catalogSourceRevision !== undefined ? String(row.catalogSourceRevision) : null,
    syncStatus: row.syncStatus,
    lastAttemptAt: row.lastAttemptAt ? row.lastAttemptAt.toISOString() : null,
    lastSuccessAt: row.lastSuccessAt ? row.lastSuccessAt.toISOString() : null,
    lastError: row.lastError ?? null,
    upstreamUserGroup: row.upstreamUserGroup ?? null,
    counts: { listed, routable, unrouted: listed - routable },
    updatedAt: row.updatedAt.toISOString(),
  };
}
