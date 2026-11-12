// 全局基础模型定价同步（不按分组过滤，保留全部模型与 unsupported 诊断）与定价来源编排。
// 组合三个聚焦模块：渠道目录（adminCatalogSync）、基础价格（本文件）、分组密钥（adminGroupKeys），共享锁与节奏见 adminSyncShared。
// 死锁约束：所有写事务统一按 users -> sessions -> pricingSyncState -> channels -> channelCatalogs -> billingGroups -> modelPrices 顺序加锁。
import { uncategorizedCategoryName } from "@coda/identity/newApi";
import type { SiteModelCatalog } from "@coda/identity/types";
import { resolveUpstreamCompatModel } from "@coda/providers/compat";
import type { SsoDatabase } from "@/utils/sso/database";
import type { SsoAuthenticatedSession } from "@/utils/sso/identity";
import {
  capabilitySpecs,
  modelIdSchema,
  modelSaveSchema,
  storedPreferredProtocol,
  syncedModelSchema,
  validateAndNormalizeSpecs,
} from "@/utils/sso/adminSchemas";
import type { AdminContext } from "@/utils/sso/adminContext";
import {
  buildAutoModelSuggestion,
  inferMediaType,
  normalizeFullCatalog,
  readPricingSyncSummary,
  recomputeModelBillingGroupsInTx,
  type ChannelCatalogSyncStatus,
  type ExistingModelConfig,
  type ModelPricingSyncMeta,
} from "@/utils/sso/adminCatalog";
import { verifyAdminActor, writeAudit } from "@/utils/sso/adminActor";
import { createAdminCatalogSync } from "@/utils/sso/adminCatalogSync";
import { createAdminGroupKeys } from "@/utils/sso/adminGroupKeys";
import { lockAdminWrite, logSyncFailure } from "@/utils/sso/adminSyncShared";

export function createAdminPricingSync(ctx: AdminContext) {
  const { sql } = ctx;
  const groupKeys = createAdminGroupKeys(ctx);
  const catalogSync = createAdminCatalogSync(ctx, {
    syncPricesFromChannelCatalogInTx,
    provisionPendingGroupKeysForChannel: groupKeys.provisionPendingGroupKeysForChannel,
  });

  async function saveModelInTx(
    tx: SsoDatabase["sql"],
    rawInput: unknown,
    actorId: string,
    ip: string,
    pricingMeta?: ModelPricingSyncMeta,
  ) {
    const input = modelSaveSchema.parse(pricingMeta ? modelSaveSchema.parse(
      Object.fromEntries(Object.entries(syncedModelSchema.parse(rawInput)).filter(([key]) =>
        !["billingMode", "inputPointsPer1m", "outputPointsPer1m", "pointsPerCall"].includes(key),
      )),
    ) : rawInput);
    const normalizedSpecs = validateAndNormalizeSpecs(input.mediaType, input.modelId, input.specs);
    const existingRows = await tx`
      SELECT "modelId", "label", "mediaType", "defaultMaxTokens", "enabled", "specs",
             "pricingSourceChannelId", "pricingSyncStatus", "pricingSyncedAt", "billingMode", "pricingModelPrice"
      FROM "modelPrices" WHERE "modelId" = ${input.modelId} FOR UPDATE
    ` as (ExistingModelConfig & { modelId: string })[];
    const existing = existingRows[0];
    if (!pricingMeta) {
      if (!existing) {
        throw Object.assign(new Error("仅可管理已同步的现有模型，不支持手动新建模型价格"), { status: 404 });
      }
      if (existing.billingMode === "tokens" && input.mediaType !== "text") {
        throw Object.assign(new Error("按 Token 计费的模型仅支持文本媒体类型，不能修改为其他媒体类型"), { status: 400 });
      }
      if (existing.billingMode === "perCall" && input.mediaType === "text" && existing.pricingModelPrice === null) {
        throw Object.assign(new Error("按倍率折算为按次计费的媒体模型不能直接改为文本类型"), { status: 400 });
      }
      if (input.mediaType !== "text" && input.preferredProtocol && input.preferredProtocol !== "auto") {
        throw Object.assign(new Error("仅文本模型可以设置首选协议"), { status: 400 });
      }
      const previousProtocol = storedPreferredProtocol(existing.specs);
      const preferredProtocol = input.mediaType !== "text"
        ? undefined
        : input.preferredProtocol === undefined
          ? previousProtocol
          : input.preferredProtocol === "auto" ? undefined : input.preferredProtocol;
      await tx`
        UPDATE "modelPrices"
        SET "label" = ${input.label}, "mediaType" = ${input.mediaType},
            "defaultMaxTokens" = ${input.defaultMaxTokens}, "enabled" = ${input.enabled},
            "specs" = ${normalizedSpecs}::jsonb || CASE
              WHEN "specs" ? 'specPricing' THEN jsonb_build_object('specPricing', "specs"->'specPricing')
              ELSE '{}'::jsonb END || CASE
              WHEN ${input.mediaType} = 'text' AND "specs" ? 'supportedProtocols' THEN jsonb_build_object('supportedProtocols', "specs"->'supportedProtocols')
              ELSE '{}'::jsonb END || ${preferredProtocol ? { preferredProtocol } : {}}::jsonb,
            "updatedAt" = now()
        WHERE "modelId" = ${input.modelId}
      `;
      await writeAudit(tx, {
        actorId,
        targetType: "modelPrice",
        targetId: input.modelId,
        beforeSummary: {
          modelId: existing.modelId,
          label: existing.label,
          mediaType: existing.mediaType,
          defaultMaxTokens: existing.defaultMaxTokens,
          enabled: existing.enabled,
          specs: capabilitySpecs(existing.specs),
          preferredProtocol: previousProtocol ?? "auto",
        },
        afterSummary: { ...input, specs: normalizedSpecs, preferredProtocol: preferredProtocol ?? "auto" },
        ip,
      });
      return { ...input, specs: normalizedSpecs, preferredProtocol: preferredProtocol ?? "auto" };
    }

    const synced = syncedModelSchema.parse(rawInput);
    const billingGroupId = pricingMeta.billingGroupId && /^[0-9a-f-]{36}$/i.test(pricingMeta.billingGroupId)
      ? pricingMeta.billingGroupId.toLowerCase()
      : null;
    const storedSpecs = input.mediaType === "text" && pricingMeta.supportedProtocols?.length
      ? { ...normalizedSpecs, supportedProtocols: pricingMeta.supportedProtocols }
      : normalizedSpecs;
    await tx`
      INSERT INTO "modelPrices" (
        "modelId", "label", "mediaType", "billingMode", "inputPointsPer1m", "outputPointsPer1m", "pointsPerCall",
        "defaultMaxTokens", "enabled", "specs", "pricingSourceChannelId", "pricingPointsPerUsd",
        "pricingCategory", "pricingGroup", "billingGroupId", "billingGroupReason", "pricingGroupRatio", "pricingModelRatio", "pricingCompletionRatio",
        "pricingModelPrice", "pricingInputPer1mText", "pricingOutputPer1mText", "pricingPerCallText", "pricingBillingExpr",
        "pricingSyncStatus", "pricingSyncReason", "pricingSyncedAt", "updatedAt"
      ) VALUES (
        ${input.modelId}, ${input.label}, ${input.mediaType}, ${synced.billingMode},
        ${synced.inputPointsPer1m}::bigint, ${synced.outputPointsPer1m}::bigint, ${synced.pointsPerCall}::bigint,
        ${input.defaultMaxTokens}, ${input.enabled}, ${storedSpecs}::jsonb,
        ${pricingMeta.sourceChannelId}::uuid, ${pricingMeta.pointsPerUsd}::bigint,
        ${pricingMeta.category}, ${pricingMeta.group}, ${billingGroupId}::uuid, ${pricingMeta.billingGroupReason ?? null},
        ${pricingMeta.groupRatio}, ${pricingMeta.modelRatio},
        ${pricingMeta.completionRatio}, ${pricingMeta.modelPrice}, ${pricingMeta.inputPer1mText},
        ${pricingMeta.outputPer1mText}, ${pricingMeta.perCallText}, ${pricingMeta.billingExpr}, ${pricingMeta.syncStatus},
        ${pricingMeta.syncReason}, ${pricingMeta.syncedAt}, now()
      ) ON CONFLICT ("modelId") DO UPDATE SET
        "label" = EXCLUDED."label", "mediaType" = EXCLUDED."mediaType", "billingMode" = EXCLUDED."billingMode",
        "inputPointsPer1m" = EXCLUDED."inputPointsPer1m", "outputPointsPer1m" = EXCLUDED."outputPointsPer1m",
        "pointsPerCall" = EXCLUDED."pointsPerCall", "defaultMaxTokens" = EXCLUDED."defaultMaxTokens",
        "enabled" = EXCLUDED."enabled",
        "specs" = EXCLUDED."specs" || CASE WHEN "modelPrices"."specs" ? 'specPricing'
          THEN jsonb_build_object('specPricing', "modelPrices"."specs"->'specPricing') ELSE '{}'::jsonb END
          || CASE WHEN EXCLUDED."mediaType" = 'text' AND "modelPrices"."specs" ? 'preferredProtocol'
          THEN jsonb_build_object('preferredProtocol', "modelPrices"."specs"->'preferredProtocol') ELSE '{}'::jsonb END,
        "pricingSourceChannelId" = EXCLUDED."pricingSourceChannelId",
        "pricingPointsPerUsd" = EXCLUDED."pricingPointsPerUsd", "pricingCategory" = EXCLUDED."pricingCategory",
        "pricingGroup" = EXCLUDED."pricingGroup",
        "pricingGroupRatio" = EXCLUDED."pricingGroupRatio",
        "pricingModelRatio" = EXCLUDED."pricingModelRatio", "pricingCompletionRatio" = EXCLUDED."pricingCompletionRatio",
        "pricingModelPrice" = EXCLUDED."pricingModelPrice", "pricingInputPer1mText" = EXCLUDED."pricingInputPer1mText",
        "pricingOutputPer1mText" = EXCLUDED."pricingOutputPer1mText", "pricingPerCallText" = EXCLUDED."pricingPerCallText",
        "pricingBillingExpr" = EXCLUDED."pricingBillingExpr",
        "pricingSyncStatus" = EXCLUDED."pricingSyncStatus", "pricingSyncReason" = EXCLUDED."pricingSyncReason",
        "pricingSyncedAt" = EXCLUDED."pricingSyncedAt", "updatedAt" = now()
    `;
    return { ...input, specs: normalizedSpecs };
  }

  // 从已持久化的 channelCatalogs 同步全局基础模型定价；pricingSyncState.sourceRevision 仅作全局配置 CAS 计数，
  // 可路由性以 catalogSourceRevision 与价格源目录版本核对为准（见 adminRead / adminCatalog 的 canRoute）。
  // 严格遵循 pricingSyncState -> channels -> channelCatalogs -> billingGroups -> modelPrices 加锁顺序。
  async function syncPricesFromChannelCatalogInTx(
    tx: SsoDatabase["sql"],
    options?: {
      actorId?: string | null;
      ip?: string;
      expectedPricingSourceRevision?: string;
    },
  ) {
    await tx`INSERT INTO "pricingSyncState" ("id") VALUES (1) ON CONFLICT ("id") DO NOTHING`;
    const stateRows = await tx`
      SELECT "sourceChannelId", "pointsPerUsd"::text AS "pointsPerUsd",
             "sourceRevision"::text AS "sourceRevision", "syncStatus"
      FROM "pricingSyncState"
      WHERE "id" = 1
      FOR UPDATE
    ` as {
      sourceChannelId: string | null;
      pointsPerUsd: string;
      sourceRevision: string;
      syncStatus: string;
    }[];
    const state = stateRows[0];
    if (
      options?.expectedPricingSourceRevision !== undefined &&
      (!state || String(state.sourceRevision) !== options.expectedPricingSourceRevision)
    ) {
      return;
    }
    if (!state || !state.sourceChannelId) {
      if (state && state.syncStatus !== "disabled") {
        await tx`
          UPDATE "pricingSyncState"
          SET "syncStatus" = 'disabled',
              "catalogSourceRevision" = NULL,
              "lastError" = NULL,
              "leaseOwner" = NULL,
              "leaseExpiresAt" = NULL,
              "updatedAt" = now()
          WHERE "id" = 1
        `;
      }
      await recomputeModelBillingGroupsInTx(tx);
      return;
    }

    // 预先按固定顺序锁 channels -> channelCatalogs -> billingGroups -> modelPrices，防止后续重算时出现 modelPrices -> billingGroups 逆序锁。
    const sourceChannelId = state.sourceChannelId.toLowerCase();
    await tx`SELECT "id" FROM "channels" ORDER BY "id" ASC FOR SHARE`;
    await tx`SELECT "channelId" FROM "channelCatalogs" ORDER BY "channelId" ASC FOR SHARE`;
    await tx`SELECT "id" FROM "billingGroups" ORDER BY "id" ASC FOR UPDATE`;

    const chRows = await tx`
      SELECT "id", "name", "baseUrl", "sealedAccessToken", "enabled"
      FROM "channels"
      WHERE "id" = ${sourceChannelId}::uuid
    ` as {
      id: string;
      name: string;
      baseUrl: string;
      sealedAccessToken: string | null;
      enabled: boolean;
    }[];
    const catRows = await tx`
      SELECT "channelId", "catalog", "sourceRevision"::text AS "sourceRevision",
             "syncStatus", "lastAttemptAt", "lastSuccessAt", "lastError"
      FROM "channelCatalogs"
      WHERE "channelId" = ${sourceChannelId}::uuid
    ` as {
      channelId: string;
      catalog: SiteModelCatalog | null;
      sourceRevision: string;
      syncStatus: ChannelCatalogSyncStatus;
      lastAttemptAt: Date | null;
      lastSuccessAt: Date | null;
      lastError: string | null;
    }[];
    const ch = chRows[0];
    const cat = catRows[0];

    if (!ch || !ch.enabled || !ch.sealedAccessToken || cat?.syncStatus === "sourceInvalid") {
      const errReason = !ch
        ? "默认定价来源渠道不存在"
        : !ch.enabled
          ? "默认定价来源渠道已停用"
          : !ch.sealedAccessToken
            ? "默认定价来源渠道未配置访问令牌"
            : (cat?.lastError ?? "默认定价来源渠道访问令牌已失效");
      await tx`
        UPDATE "pricingSyncState"
        SET "syncStatus" = 'sourceInvalid',
            "catalogSourceRevision" = NULL,
            "lastAttemptAt" = now(),
            "lastError" = ${errReason},
            "leaseOwner" = NULL,
            "leaseExpiresAt" = NULL,
            "updatedAt" = now()
        WHERE "id" = 1
      `;
      await tx`
        UPDATE "modelPrices"
        SET "pricingSyncStatus" = 'missing',
            "pricingSyncReason" = ${errReason},
            "updatedAt" = now()
        WHERE "pricingSourceChannelId" = ${sourceChannelId}::uuid
          AND "pricingSyncStatus" IN ('synced', 'stale')
      `;
      await recomputeModelBillingGroupsInTx(tx);
      return;
    }

    if (!cat || !cat.catalog || !cat.lastSuccessAt) {
      const errMsg = cat?.lastError ?? "默认定价来源渠道目录尚未完成同步";
      const nextStateStatus = cat?.syncStatus === "error" ? "failed" : "idle";
      await tx`
        UPDATE "pricingSyncState"
        SET "syncStatus" = ${nextStateStatus},
            "catalogSourceRevision" = NULL,
            "lastAttemptAt" = now(),
            "lastError" = ${errMsg},
            "leaseOwner" = NULL,
            "leaseExpiresAt" = NULL,
            "updatedAt" = now()
        WHERE "id" = 1
      `;
      await tx`
        UPDATE "modelPrices"
        SET "pricingSyncStatus" = 'missing',
            "pricingSyncReason" = ${errMsg},
            "updatedAt" = now()
        WHERE "pricingSourceChannelId" = ${sourceChannelId}::uuid
          AND "pricingSyncStatus" IN ('synced', 'stale')
      `;
      await recomputeModelBillingGroupsInTx(tx);
      return;
    }

    const catalog = normalizeFullCatalog(cat.catalog);
    const existingRows = await tx`
      SELECT "modelId", "label", "mediaType", "billingMode",
             "inputPointsPer1m"::text AS "inputPointsPer1m",
             "outputPointsPer1m"::text AS "outputPointsPer1m",
             "pointsPerCall"::text AS "pointsPerCall",
             "pointsPerSecond"::text AS "pointsPerSecond",
             "defaultMaxTokens", "enabled", "specs",
             "pricingSourceChannelId",
             "pricingPointsPerUsd"::text AS "pricingPointsPerUsd",
             "pricingCategory", "pricingGroup", "billingGroupId", "billingGroupReason", "pricingGroupRatio",
             "pricingModelRatio", "pricingCompletionRatio", "pricingModelPrice",
             "pricingInputPer1mText", "pricingOutputPer1mText", "pricingPerCallText", "pricingBillingExpr",
             "pricingManualLocked",
             "pricingSyncStatus", "pricingSyncReason", "pricingSyncedAt"
      FROM "modelPrices"
      ORDER BY "modelId" ASC
      FOR UPDATE
    ` as (ExistingModelConfig & { modelId: string })[];
    const existingById = new Map(existingRows.map(row => [row.modelId, row]));

    const pointsPerUsdBigInt = BigInt(state.pointsPerUsd);
    const syncedAt = cat.lastSuccessAt;
    const isCatalogStale = cat.syncStatus === "stale";
    const modelSyncStatus: "synced" | "stale" = isCatalogStale ? "stale" : "synced";
    const modelSyncReason = isCatalogStale
      ? `最近一次渠道目录刷新失败（${cat.lastError ?? "上游暂时不可用"}），当前保留上次可验证基础价格`
      : null;

    const allCatalogModelIds = Array.from(
      new Set([
        ...catalog.availableModelIds,
        ...catalog.modelIds,
        ...Object.keys(catalog.modelMetadata ?? {}),
      ]),
    );
    const catalogModelSet = new Set(allCatalogModelIds);
    const unresolvedById = new Map(catalog.unresolvedModels.map(item => [item.modelId, item.reason]));

    let syncedCount = 0;
    let unsupportedCount = 0;
    let firstUnsupportedReason: string | null = null;
    let missingCount = 0;
    let changedPriceCount = 0;

    for (const modelId of allCatalogModelIds) {
      const existing = existingById.get(modelId);
      const metadata = catalog.modelMetadata[modelId];
      const suggestion = buildAutoModelSuggestion(
        modelId,
        metadata,
        pointsPerUsdBigInt,
        existing,
      );
      if (suggestion.input) {
        syncedCount += 1;
        const priceChanged =
          !existing ||
          existing.mediaType !== suggestion.input.mediaType ||
          existing.billingMode !== suggestion.input.billingMode ||
          String(existing.inputPointsPer1m) !== suggestion.input.inputPointsPer1m ||
          String(existing.outputPointsPer1m) !== suggestion.input.outputPointsPer1m ||
          String(existing.pointsPerCall) !== suggestion.input.pointsPerCall ||
          existing.pricingInputPer1mText !== (suggestion.exactRates?.inputPer1mText ?? null) ||
          existing.pricingOutputPer1mText !== (suggestion.exactRates?.outputPer1mText ?? null) ||
          existing.pricingPerCallText !== (suggestion.exactRates?.perCallText ?? null) ||
          existing.pricingBillingExpr !== (suggestion.exactRates?.billingExpr ?? null);
        if (priceChanged) changedPriceCount += 1;

        await saveModelInTx(
          tx,
          suggestion.input,
          options?.actorId ?? "00000000-0000-4000-8000-000000000000",
          options?.ip ?? "system",
          {
            sourceChannelId,
            pointsPerUsd: state.pointsPerUsd,
            category: suggestion.category || null,
            group: "base",
            billingGroupId: existing?.billingGroupId ?? null,
            billingGroupReason: existing?.billingGroupReason ?? null,
            groupRatio: 1,
            modelRatio: suggestion.basis.modelRatio,
            completionRatio: suggestion.basis.completionRatio,
            modelPrice: suggestion.basis.modelPrice,
            inputPer1mText: suggestion.exactRates?.inputPer1mText ?? null,
            outputPer1mText: suggestion.exactRates?.outputPer1mText ?? null,
            perCallText: suggestion.exactRates?.perCallText ?? null,
            billingExpr: suggestion.exactRates?.billingExpr ?? null,
            supportedProtocols: metadata?.supportedProtocols,
            syncStatus: modelSyncStatus,
            syncReason: modelSyncReason,
            syncedAt,
            skipAudit: true,
          },
        );
      } else {
        unsupportedCount += 1;
        const reason = unresolvedById.get(modelId) ?? suggestion.reason ?? "上游未提供可同步的基础价格";
        firstUnsupportedReason ??= `${modelId}：${reason}`;
        if (!modelIdSchema.safeParse(modelId).success) continue;
        const inferredMediaType = inferMediaType(modelId, metadata);
        const mediaType = existing?.mediaType ?? inferredMediaType;
        const billingMode = existing?.billingMode === "perCall" || existing?.billingMode === "tokens"
          ? existing.billingMode
          : (mediaType === "text" ? "tokens" : "perCall");
        const compatLabel = resolveUpstreamCompatModel(modelId, metadata).label;
        const label = (existing?.label ?? (compatLabel || modelId)).trim().slice(0, 128) || modelId;
        const category = metadata?.category ?? existing?.pricingCategory ?? uncategorizedCategoryName;
        await tx`
          INSERT INTO "modelPrices" (
            "modelId", "label", "mediaType", "billingMode", "inputPointsPer1m", "outputPointsPer1m", "pointsPerCall",
            "defaultMaxTokens", "enabled", "specs", "pricingSourceChannelId", "pricingPointsPerUsd",
            "pricingCategory", "pricingGroup", "pricingGroupRatio",
            "pricingSyncStatus", "pricingSyncReason", "updatedAt"
          ) VALUES (
            ${modelId}, ${label}, ${mediaType}, ${billingMode}, 0, 0, 0,
            ${existing?.defaultMaxTokens ?? 4096}, ${existing?.enabled ?? true}, ${existing?.specs ?? {}}::jsonb,
            ${sourceChannelId}::uuid, ${state.pointsPerUsd}::bigint,
            ${category}, 'base', 1,
            'unsupported', ${reason}, now()
          ) ON CONFLICT ("modelId") DO UPDATE SET
            "pricingSourceChannelId" = EXCLUDED."pricingSourceChannelId",
            "pricingPointsPerUsd" = EXCLUDED."pricingPointsPerUsd",
            "pricingCategory" = EXCLUDED."pricingCategory",
            "pricingGroup" = 'base',
            "pricingGroupRatio" = 1,
            "pricingSyncStatus" = 'unsupported',
            "pricingSyncReason" = EXCLUDED."pricingSyncReason",
            "updatedAt" = now()
        `;
      }
    }

    for (const existing of existingRows) {
      if (catalogModelSet.has(existing.modelId)) continue;
      missingCount += 1;
      const missingReason = unresolvedById.get(existing.modelId) ?? "默认定价来源当前未供应可用的模型价格，已暂停新请求";
      await tx`
        UPDATE "modelPrices"
        SET "pricingSourceChannelId" = ${sourceChannelId}::uuid,
            "pricingSyncStatus" = 'missing',
            "pricingSyncReason" = ${missingReason},
            "updatedAt" = now()
        WHERE "modelId" = ${existing.modelId}
      `;
    }

    await recomputeModelBillingGroupsInTx(tx);

    const summaryCounts = await tx`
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
        AND mp."pricingSourceChannelId" = ${sourceChannelId}::uuid
        AND mp."pricingSyncedAt" IS NOT NULL
        AND mp."billingMode" IN ('tokens', 'perCall')
    ` as { listed: number; routable: number }[];
    const routableCount = Number(summaryCounts[0]?.routable ?? 0);
    const unroutedCount = Math.max(0, syncedCount - routableCount);

    // 基础价同步状态只描述价格；分组归属和可路由数量由管理读取接口实时返回。
    const nextStatus = isCatalogStale
      ? "failed"
      : (unsupportedCount > 0 || missingCount > 0 ? "partial" : "succeeded");
    const errorParts: string[] = [];
    if (isCatalogStale && cat.lastError) {
      errorParts.push(`最近一次目录刷新失败（${cat.lastError}），当前保留上次可验证价格`);
    }
    if (unsupportedCount > 0) {
      errorParts.push(`${unsupportedCount} 个模型不受支持（首个：${firstUnsupportedReason}）`);
    }
    if (missingCount > 0) {
      errorParts.push(`${missingCount} 个模型已无可用上游价格，已暂停新请求`);
    }
    const lastError = errorParts.length ? errorParts.join("；") : null;

    // 同步落库后将 pricingSyncState.catalogSourceRevision 与价格源 channelCatalogs.sourceRevision 对齐，供网关与计费实时核对；
    // pricingSyncState.sourceRevision 仅保留作为全局配置 CAS 计数，由 setPricingSource 等配置变更递增，严禁回退为目录版本。
    await tx`
      UPDATE "pricingSyncState"
      SET "catalogSourceRevision" = ${cat.sourceRevision}::bigint,
          "syncStatus" = ${nextStatus},
          "lastAttemptAt" = now(),
          "lastSuccessAt" = ${syncedAt},
          "lastError" = ${lastError},
          "upstreamUserGroup" = ${catalog.userGroup ?? "default"},
          "categories" = ${catalog.categories}::jsonb,
          "groups" = ${catalog.groups}::jsonb,
          "categoryGroupReports" = '[]'::jsonb,
          "leaseOwner" = NULL,
          "leaseExpiresAt" = NULL,
          "updatedAt" = now()
      WHERE "id" = 1
    `;

    if (options?.actorId) {
      await writeAudit(tx, {
        actorId: options.actorId,
        targetType: "pricingSync",
        targetId: sourceChannelId,
        beforeSummary: { pointsPerUsd: state.pointsPerUsd },
        afterSummary: {
          syncStatus: nextStatus,
          catalogSourceRevision: String(cat.sourceRevision),
          syncedCount,
          routableCount,
          unroutedCount,
          changedPriceCount,
          unsupportedCount,
          missingCount,
          pointsPerUsd: state.pointsPerUsd,
        },
        ip: options.ip ?? "unknown",
      });
    }
  }

  async function syncDefaultPricingSource(options?: {
    force?: boolean;
    throwOnBusy?: boolean;
    actorId?: string | null;
    session?: SsoAuthenticatedSession;
    ip?: string;
  }) {
    const force = options?.force === true;
    const throwOnBusy = options?.throwOnBusy === true;

    const stateCheck = await sql.begin(async tx => {
      await lockAdminWrite(tx);
      if (options?.session) {
        await verifyAdminActor(tx, options.session, true);
      }
      await tx`INSERT INTO "pricingSyncState" ("id") VALUES (1) ON CONFLICT ("id") DO NOTHING`;
      const psRows = await tx`
        SELECT "sourceChannelId", "syncStatus", "leaseOwner", "leaseExpiresAt"
        FROM "pricingSyncState"
        WHERE "id" = 1
        FOR UPDATE
      ` as {
        sourceChannelId: string | null;
        syncStatus: string;
        leaseOwner: string | null;
        leaseExpiresAt: Date | null;
      }[];
      const state = psRows[0];
      if (!state || !state.sourceChannelId) {
        await syncPricesFromChannelCatalogInTx(tx, {
          actorId: options?.actorId,
          ip: options?.ip,
        });
        return { kind: "disabled" as const };
      }
      const sourceChannelId = state.sourceChannelId.toLowerCase();
      const sourceRows = await tx`
        SELECT "enabled", "sealedAccessToken" FROM "channels" WHERE "id" = ${sourceChannelId}::uuid FOR SHARE
      ` as { enabled: boolean; sealedAccessToken: string | null }[];
      if (!sourceRows[0]?.enabled || !sourceRows[0].sealedAccessToken) {
        await syncPricesFromChannelCatalogInTx(tx, { actorId: options?.actorId, ip: options?.ip });
        return { kind: "unavailable" as const };
      }
      const catRows = await tx`
        SELECT "catalog" IS NOT NULL AS "hasCatalog",
               "syncStatus" AS "catalogSyncStatus",
               "lockToken", "lockUntil"
        FROM "channelCatalogs"
        WHERE "channelId" = ${sourceChannelId}::uuid
        FOR SHARE
      ` as {
        hasCatalog: boolean;
        catalogSyncStatus: string | null;
        lockToken: string | null;
        lockUntil: Date | null;
      }[];
      const cat = catRows[0];
      const nowMs = Date.now();
      const pricingLeaseActive = Boolean(state.leaseOwner && state.leaseExpiresAt && state.leaseExpiresAt.getTime() > nowMs);
      const catalogLeaseActive = Boolean(cat?.lockToken && cat?.lockUntil && cat.lockUntil.getTime() > nowMs);
      if (pricingLeaseActive || catalogLeaseActive) {
        if (throwOnBusy) {
          throw Object.assign(new Error("默认定价来源目录正在同步中，请稍后再试"), { status: 409 });
        }
        return { kind: "busy" as const };
      }
      const needsCatalogFetch = force || !cat?.hasCatalog || cat.catalogSyncStatus === "idle";
      return {
        kind: "ready" as const,
        sourceChannelId,
        needsCatalogFetch,
        needsPriceRecalc: state.syncStatus === "idle" || force,
      };
    });

    if (stateCheck.kind !== "ready") {
      return readPricingSyncSummary(sql);
    }

    if (stateCheck.needsCatalogFetch) {
      await catalogSync.syncChannelCatalog(stateCheck.sourceChannelId, {
        force: true,
        throwOnBusy,
        actorId: options?.actorId,
        session: options?.session,
        ip: options?.ip,
      });
    } else if (stateCheck.needsPriceRecalc) {
      await sql.begin(async tx => {
        await lockAdminWrite(tx);
        let verifiedActorId = options?.actorId ?? null;
        if (options?.session) {
          const verified = await verifyAdminActor(tx, options.session, true);
          verifiedActorId = verified.actorId;
        }
        await syncPricesFromChannelCatalogInTx(tx, {
          actorId: verifiedActorId,
          ip: options?.ip,
        });
      });
    }

    return readPricingSyncSummary(sql);
  }

  // 每 60 秒后台 tick：轮询全部有效渠道并在满 30 分钟或首次 idle 时刷新目录（含 sourceInvalid 渠道按节奏重试），错误按渠道隔离记录并继续。
  async function runPricingSyncIfDue() {
    const enabledChannels = await sql`
      SELECT "id"
      FROM "channels"
      WHERE "enabled" = true
      ORDER BY "createdAt" ASC, "id" ASC
    ` as { id: string }[];

    for (const ch of enabledChannels) {
      try {
        await catalogSync.syncChannelCatalog(ch.id, { force: false, throwOnBusy: false });
      } catch (error) {
        logSyncFailure(`后台渠道目录同步失败 channel=${ch.id}`, error);
      }
    }

    const psRows = await sql`
      SELECT "sourceChannelId", "syncStatus" FROM "pricingSyncState" WHERE "id" = 1
    ` as { sourceChannelId: string | null; syncStatus: string }[];
    if (psRows[0]?.sourceChannelId && psRows[0].syncStatus === "idle") {
      try {
        await syncDefaultPricingSource({ force: false, throwOnBusy: false });
      } catch (error) {
        logSyncFailure("后台默认定价来源同步失败", error);
      }
    }

    for (const ch of enabledChannels) {
      try {
        await groupKeys.provisionPendingGroupKeysForChannel(ch.id);
      } catch (error) {
        logSyncFailure(`后台分组密钥同步失败 channel=${ch.id}`, error);
      }
    }

    return readPricingSyncSummary(sql);
  }

  return {
    isGroupKeySyncing: groupKeys.isGroupKeySyncing,
    provisionBillingGroupKey: groupKeys.provisionBillingGroupKey,
    provisionPendingGroupKeysForChannel: groupKeys.provisionPendingGroupKeysForChannel,
    saveModelInTx,
    syncChannelCatalog: catalogSync.syncChannelCatalog,
    syncPricesFromChannelCatalogInTx,
    syncDefaultPricingSource,
    runPricingSyncIfDue,
  };
}

export type AdminPricingSync = ReturnType<typeof createAdminPricingSync>;
