import { randomUUID } from "node:crypto";
import { z } from "zod";
import { createNewApiIdentityProvider } from "@coda/identity/newApi";
import type { SiteModelCatalog } from "@coda/identity/types";
import type { SsoDatabase } from "@/utils/sso/database";
import { assertHttpsOrLoopbackOrigin, createSafeOutboundFetch } from "@/utils/sso/database";
import type { SsoAuthenticatedSession } from "@/utils/sso/identity";
import { capabilitySpecs, channelSyncSchema, modelSaveSchema, syncedModelSchema, validateAndNormalizeSpecs } from "@/utils/sso/adminSchemas";
import type { AdminContext } from "@/utils/sso/adminContext";
import { normalizeCategoryGroups, enrichCatalogGroups, buildAutoModelSuggestion, readPricingSyncSummary, type ExistingModelConfig, type ModelPricingSyncMeta } from "@/utils/sso/adminCatalog";
import { verifyAdminActor, writeAudit } from "@/utils/sso/adminActor";

// 定价同步：读取渠道目录、按定价来源同步模型价格与写入模型配置。
export function createAdminPricingSync(ctx: AdminContext) {
  const { database, sql } = ctx;

  const pricingSyncIntervalMs = 15 * 60 * 1000;

  const pricingSyncLeaseMs = 60 * 1000;

  async function readChannelCatalog(session: SsoAuthenticatedSession, input: z.infer<typeof channelSyncSchema>) {
    await verifyAdminActor(sql, session, false);
    const [channelRows, stateRows] = await Promise.all([
      sql`
        SELECT "id", "baseUrl", "sealedApiKey", "sealedAccessToken", "enabled"
        FROM "channels"
        WHERE "id" = ${input.id}::uuid
      ` as Promise<{
        id: string;
        baseUrl: string;
        sealedApiKey: string;
        sealedAccessToken: string | null;
        enabled: boolean;
      }[]>,
      sql`
        SELECT "sourceChannelId", "sourceRevision"::text AS "sourceRevision", "categoryGroups"
        FROM "pricingSyncState"
        WHERE "id" = 1
      ` as Promise<{
        sourceChannelId: string | null;
        sourceRevision: string;
        categoryGroups: unknown;
      }[]>,
    ]);
    const channel = channelRows[0];
    if (!channel) throw Object.assign(new Error("上游渠道不存在"), { status: 404 });
    if (!channel.sealedAccessToken) throw Object.assign(new Error("请先在渠道编辑中保存访问令牌"), { status: 400 });
    const baseOrigin = assertHttpsOrLoopbackOrigin(channel.baseUrl, "渠道上游地址").origin;
    const accessToken = database.unseal<string>(channel.sealedAccessToken, `channelAccess:${channel.id.toLowerCase()}`);
    const provider = createNewApiIdentityProvider({
      baseUrl: baseOrigin,
      fetchRequest: createSafeOutboundFetch([baseOrigin], 2 * 1024 * 1024),
    });
    if (!provider.readCatalog) throw Object.assign(new Error("当前上游不支持访问令牌目录读取"), { status: 502 });
    const isCurrentDefaultSource = Boolean(
      stateRows[0]?.sourceChannelId && stateRows[0].sourceChannelId.toLowerCase() === channel.id.toLowerCase(),
    );
    const categoryGroups = isCurrentDefaultSource ? normalizeCategoryGroups(stateRows[0]?.categoryGroups) : {};
    const catalog: SiteModelCatalog = await provider.readCatalog(accessToken, { categoryGroups });
    const existingRows = await sql`
      SELECT "modelId", "label", "mediaType" FROM "modelPrices"
      WHERE "pricingSyncStatus" IN ('synced', 'stale')
        AND "pricingSourceChannelId" = (SELECT "sourceChannelId" FROM "pricingSyncState" WHERE "id" = 1)
        AND "pricingSyncedAt" IS NOT NULL
        AND "billingMode" IN ('tokens', 'perCall')
    ` as { modelId: string; label: string; mediaType: string }[];
    const available = new Set(catalog.availableModelIds);
    return {
      preview: {
        channelId: channel.id,
        baseUrl: baseOrigin,
        userGroup: catalog.userGroup ?? "default",
        categories: catalog.categories,
        categoryGroups: catalog.categoryGroups,
        unresolvedCount: catalog.unresolvedModels.length,
        groups: enrichCatalogGroups(catalog.groups),
        models: existingRows.filter(row => available.has(row.modelId)),
      },
      rawCatalog: catalog,
      snapshot: {
        baseUrl: baseOrigin,
        sealedApiKey: channel.sealedApiKey,
        sealedAccessToken: channel.sealedAccessToken,
        enabled: channel.enabled,
        sourceRevision: String(stateRows[0]?.sourceRevision ?? "1"),
      },
    };
  }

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
      const stateRows = await tx`
        SELECT "sourceChannelId" FROM "pricingSyncState" WHERE "id" = 1
      ` as { sourceChannelId: string | null }[];
      if (!existing || !["synced", "stale"].includes(existing.pricingSyncStatus) ||
          !existing.pricingSyncedAt || !["tokens", "perCall"].includes(existing.billingMode) ||
          !existing.pricingSourceChannelId ||
          existing.pricingSourceChannelId.toLowerCase() !== stateRows[0]?.sourceChannelId?.toLowerCase()) {
        throw Object.assign(new Error("仅可编辑已同步或同步失败保留价格的现有模型"), { status: 400 });
      }
      if (existing.billingMode === "tokens" && input.mediaType !== "text") {
        throw Object.assign(new Error("按 Token 计费的模型仅支持文本媒体类型，不能修改为其他媒体类型"), { status: 400 });
      }
      // 没有上游按次单价的按次模型是由 model_ratio 折算而来的媒体模型，改成文本会让客户端按文本口径估价。
      if (existing.billingMode === "perCall" && input.mediaType === "text" && existing.pricingModelPrice === null) {
        throw Object.assign(new Error("按倍率折算为按次计费的媒体模型不能直接改为文本类型"), { status: 400 });
      }
      await tx`
        UPDATE "modelPrices"
        SET "label" = ${input.label}, "mediaType" = ${input.mediaType},
            "defaultMaxTokens" = ${input.defaultMaxTokens}, "enabled" = ${input.enabled},
            "specs" = ${normalizedSpecs}::jsonb || CASE
              WHEN "specs" ? 'specPricing' THEN jsonb_build_object('specPricing', "specs"->'specPricing')
              ELSE '{}'::jsonb END,
            "updatedAt" = now()
        WHERE "modelId" = ${input.modelId}
      `;
      await writeAudit(tx, {
        actorId, targetType: "modelPrice", targetId: input.modelId,
        beforeSummary: {
          modelId: existing.modelId, label: existing.label, mediaType: existing.mediaType,
          defaultMaxTokens: existing.defaultMaxTokens, enabled: existing.enabled,
          specs: capabilitySpecs(existing.specs),
        },
        afterSummary: { ...input, specs: normalizedSpecs }, ip,
      });
      return { ...input, specs: normalizedSpecs };
    }
    const synced = syncedModelSchema.parse(rawInput);
    await tx`
      INSERT INTO "modelPrices" (
        "modelId", "label", "mediaType", "billingMode", "inputPointsPer1m", "outputPointsPer1m", "pointsPerCall",
        "defaultMaxTokens", "enabled", "specs", "pricingSourceChannelId", "pricingPointsPerUsd",
        "pricingCategory", "pricingGroup", "pricingGroupRatio", "pricingModelRatio", "pricingCompletionRatio",
        "pricingModelPrice", "pricingInputPer1mText", "pricingOutputPer1mText", "pricingPerCallText", "pricingBillingExpr",
        "pricingSyncStatus", "pricingSyncReason", "pricingSyncedAt", "updatedAt"
      ) VALUES (
        ${input.modelId}, ${input.label}, ${input.mediaType}, ${synced.billingMode},
        ${synced.inputPointsPer1m}::bigint, ${synced.outputPointsPer1m}::bigint, ${synced.pointsPerCall}::bigint,
        ${input.defaultMaxTokens}, ${input.enabled}, ${normalizedSpecs}::jsonb,
        ${pricingMeta.sourceChannelId}::uuid, ${pricingMeta.pointsPerUsd}::bigint,
        ${pricingMeta.category}, ${pricingMeta.group}, ${pricingMeta.groupRatio}, ${pricingMeta.modelRatio},
        ${pricingMeta.completionRatio}, ${pricingMeta.modelPrice}, ${pricingMeta.inputPer1mText},
        ${pricingMeta.outputPer1mText}, ${pricingMeta.perCallText}, ${pricingMeta.billingExpr}, ${pricingMeta.syncStatus},
        ${pricingMeta.syncReason}, ${pricingMeta.syncedAt}, now()
      ) ON CONFLICT ("modelId") DO UPDATE SET
        "label" = EXCLUDED."label", "mediaType" = EXCLUDED."mediaType", "billingMode" = EXCLUDED."billingMode",
        "inputPointsPer1m" = EXCLUDED."inputPointsPer1m", "outputPointsPer1m" = EXCLUDED."outputPointsPer1m",
        "pointsPerCall" = EXCLUDED."pointsPerCall", "defaultMaxTokens" = EXCLUDED."defaultMaxTokens",
        "enabled" = EXCLUDED."enabled",
        "specs" = EXCLUDED."specs" || CASE WHEN "modelPrices"."specs" ? 'specPricing'
          THEN jsonb_build_object('specPricing', "modelPrices"."specs"->'specPricing') ELSE '{}'::jsonb END,
        "pricingSourceChannelId" = EXCLUDED."pricingSourceChannelId",
        "pricingPointsPerUsd" = EXCLUDED."pricingPointsPerUsd", "pricingCategory" = EXCLUDED."pricingCategory",
        "pricingGroup" = EXCLUDED."pricingGroup", "pricingGroupRatio" = EXCLUDED."pricingGroupRatio",
        "pricingModelRatio" = EXCLUDED."pricingModelRatio", "pricingCompletionRatio" = EXCLUDED."pricingCompletionRatio",
        "pricingModelPrice" = EXCLUDED."pricingModelPrice", "pricingInputPer1mText" = EXCLUDED."pricingInputPer1mText",
        "pricingOutputPer1mText" = EXCLUDED."pricingOutputPer1mText", "pricingPerCallText" = EXCLUDED."pricingPerCallText",
        "pricingBillingExpr" = EXCLUDED."pricingBillingExpr",
        "pricingSyncStatus" = EXCLUDED."pricingSyncStatus", "pricingSyncReason" = EXCLUDED."pricingSyncReason",
        "pricingSyncedAt" = EXCLUDED."pricingSyncedAt", "updatedAt" = now()
    `;
    return { ...input, specs: normalizedSpecs };
  }

  async function syncDefaultPricingSource(options?: {
    force?: boolean;
    actorId?: string | null;
    session?: SsoAuthenticatedSession;
    ip?: string;
  }) {
    const force = options?.force === true;
    const claim = await sql.begin(async tx => {
      await tx`INSERT INTO "pricingSyncState" ("id") VALUES (1) ON CONFLICT ("id") DO NOTHING`;
      const stateRows = await tx`
        SELECT "sourceChannelId", "pointsPerUsd"::text AS "pointsPerUsd",
               "categoryGroups",
               "sourceRevision"::text AS "sourceRevision", "syncStatus",
               "lastAttemptAt", "lastSuccessAt", "leaseOwner", "leaseExpiresAt"
        FROM "pricingSyncState"
        WHERE "id" = 1
        FOR UPDATE
      ` as {
        sourceChannelId: string | null;
        pointsPerUsd: string;
        categoryGroups: unknown;
        sourceRevision: string;
        syncStatus: string;
        lastAttemptAt: Date | null;
        lastSuccessAt: Date | null;
        leaseOwner: string | null;
        leaseExpiresAt: Date | null;
      }[];
      const state = stateRows[0];
      if (!state || !state.sourceChannelId) {
        if (state && (state.syncStatus !== "disabled" || state.leaseOwner)) {
          await tx`
            UPDATE "pricingSyncState"
            SET "syncStatus" = 'disabled', "lastError" = NULL, "leaseOwner" = NULL, "leaseExpiresAt" = NULL, "updatedAt" = now()
            WHERE "id" = 1
          `;
        }
        return { kind: "disabled" as const };
      }
      const nowMs = Date.now();
      const leaseActive = Boolean(state.leaseExpiresAt && state.leaseExpiresAt.getTime() > nowMs);
      if (!force) {
        if (leaseActive) return { kind: "busy" as const };
        const lastAttemptMs = state.lastAttemptAt?.getTime() ?? 0;
        const needsImmediate = state.syncStatus === "idle";
        if (!needsImmediate && lastAttemptMs > 0 && nowMs - lastAttemptMs < pricingSyncIntervalMs) {
          return { kind: "notDue" as const };
        }
      }
      const chRows = await tx`
        SELECT "id", "name", "baseUrl", "sealedApiKey", "sealedAccessToken", "enabled"
        FROM "channels"
        WHERE "id" = ${state.sourceChannelId}::uuid
      ` as {
        id: string;
        name: string;
        baseUrl: string;
        sealedApiKey: string;
        sealedAccessToken: string | null;
        enabled: boolean;
      }[];
      const ch = chRows[0];
      if (!ch || !ch.enabled || !ch.sealedAccessToken) {
        const errReason = !ch
          ? "默认定价来源渠道不存在"
          : !ch.enabled
            ? "默认定价来源渠道已停用"
            : "默认定价来源渠道未配置访问令牌";
        await tx`
          UPDATE "pricingSyncState"
          SET "syncStatus" = 'sourceInvalid',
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
          WHERE "pricingSourceChannelId" = ${state.sourceChannelId}::uuid
            AND "pricingSyncStatus" IN ('synced', 'stale')
        `;
        return { kind: "invalid" as const, reason: errReason };
      }
      const leaseToken = randomUUID();
      const leaseExpiresAt = new Date(nowMs + pricingSyncLeaseMs);
      await tx`
        UPDATE "pricingSyncState"
        SET "syncStatus" = 'syncing',
            "lastAttemptAt" = now(),
            "leaseOwner" = ${leaseToken},
            "leaseExpiresAt" = ${leaseExpiresAt},
            "updatedAt" = now()
        WHERE "id" = 1
      `;
      return {
        kind: "claimed" as const,
        snapshot: {
          sourceChannelId: ch.id.toLowerCase(),
          channelName: ch.name,
          baseUrl: ch.baseUrl,
          sealedApiKey: ch.sealedApiKey,
          sealedAccessToken: ch.sealedAccessToken,
          pointsPerUsd: String(state.pointsPerUsd),
          categoryGroups: normalizeCategoryGroups(state.categoryGroups),
          sourceRevision: String(state.sourceRevision),
          leaseToken,
        },
      };
    });

    if (claim.kind !== "claimed") {
      return readPricingSyncSummary(sql);
    }

    let catalog: SiteModelCatalog | null = null;
    let fetchError: string | null = null;
    let fetchErrorStatus: number | null = null;
    try {
      const baseOrigin = assertHttpsOrLoopbackOrigin(claim.snapshot.baseUrl, "默认定价来源渠道地址").origin;
      const accessToken = database.unseal<string>(
        claim.snapshot.sealedAccessToken,
        `channelAccess:${claim.snapshot.sourceChannelId}`,
      );
      const provider = createNewApiIdentityProvider({
        baseUrl: baseOrigin,
        fetchRequest: createSafeOutboundFetch([baseOrigin], 2 * 1024 * 1024),
      });
      if (!provider.readCatalog) {
        throw new Error("当前上游不支持访问令牌目录读取");
      }
      catalog = await provider.readCatalog(accessToken, {
        categoryGroups: claim.snapshot.categoryGroups,
      });
    } catch (error) {
      fetchError = error instanceof Error && error.message ? error.message.slice(0, 256) : "读取上游定价目录失败";
      const status = (error as { status?: unknown } | null | undefined)?.status;
      fetchErrorStatus = typeof status === "number" ? status : null;
    }

    try {
      await sql.begin(async tx => {
        await tx`SELECT pg_advisory_xact_lock(hashtext('ssoAdmin:write'))`;
        // 死锁与权限约束：网关 holdForRequest 的加锁顺序是 users FOR UPDATE → modelPrices FOR SHARE；
        // 当本次同步由管理员触发时，必须在锁任何定价表之前先锁定并完整复核管理员用户行（active + emailVerified + totpEnabled）与会话行，
        // 若在拉取上游目录期间管理员被降权/停用或会话失效，立即抛错中止写入，绝不降级为无审计后台写入。
        let verifiedActorId: string | null = null;
        if (options?.session || options?.actorId) {
          if (options.session) {
            const verified = await verifyAdminActor(tx, options.session, true);
            if (options.actorId && verified.actorId !== options.actorId.toLowerCase()) {
              throw Object.assign(new Error("管理员身份不一致，请重新登录"), { status: 403 });
            }
            verifiedActorId = verified.actorId;
          } else if (options.actorId) {
            const actorRows = await tx`
              SELECT "id", "tenant", "role", "status", "emailVerified", "totpEnabled"
              FROM "users"
              WHERE "id" = ${options.actorId}::uuid
              FOR UPDATE
            ` as {
              id: string;
              tenant: string;
              role: string;
              status: string;
              emailVerified: boolean;
              totpEnabled: boolean;
            }[];
            const actor = actorRows[0];
            if (
              !actor ||
              actor.tenant !== "coda" ||
              actor.role !== "admin" ||
              actor.status !== "active" ||
              !actor.emailVerified ||
              !actor.totpEnabled
            ) {
              throw Object.assign(new Error("需要已启用 TOTP 且验证邮箱的活跃 Coda Bot 管理员权限"), { status: 403 });
            }
            verifiedActorId = actor.id.toLowerCase();
          }
        }
        const stateRows = await tx`
          SELECT "sourceChannelId", "pointsPerUsd"::text AS "pointsPerUsd",
                 "sourceRevision"::text AS "sourceRevision", "leaseOwner"
          FROM "pricingSyncState"
          WHERE "id" = 1
          FOR UPDATE
        ` as {
          sourceChannelId: string | null;
          pointsPerUsd: string;
          sourceRevision: string;
          leaseOwner: string | null;
        }[];
        const currentState = stateRows[0];
        if (!currentState) return;
        const chRows = currentState.sourceChannelId
          ? await tx`
              SELECT "id", "baseUrl", "sealedApiKey", "sealedAccessToken", "enabled"
              FROM "channels"
              WHERE "id" = ${currentState.sourceChannelId}::uuid
              FOR SHARE
            ` as {
              id: string;
              baseUrl: string;
              sealedApiKey: string;
              sealedAccessToken: string | null;
              enabled: boolean;
            }[]
          : [];
        const currentCh = chRows[0];

        const snapshotMatches =
          currentState.sourceChannelId?.toLowerCase() === claim.snapshot.sourceChannelId &&
          String(currentState.sourceRevision) === claim.snapshot.sourceRevision &&
          String(currentState.pointsPerUsd) === claim.snapshot.pointsPerUsd &&
          currentState.leaseOwner === claim.snapshot.leaseToken &&
          Boolean(currentCh?.enabled) &&
          currentCh?.baseUrl === claim.snapshot.baseUrl &&
          currentCh?.sealedApiKey === claim.snapshot.sealedApiKey &&
          currentCh?.sealedAccessToken === claim.snapshot.sealedAccessToken;

        if (!snapshotMatches) {
          if (currentState.leaseOwner === claim.snapshot.leaseToken) {
            await tx`
              UPDATE "pricingSyncState"
              SET "leaseOwner" = NULL, "leaseExpiresAt" = NULL, "updatedAt" = now()
              WHERE "id" = 1
            `;
          }
          return;
        }

        if (fetchError !== null || !catalog) {
          const errMsg = fetchError ?? "上游未返回有效定价目录";
          const sourceInvalid = fetchErrorStatus === 401 || fetchErrorStatus === 403;
          await tx`
            UPDATE "pricingSyncState"
            SET "syncStatus" = ${sourceInvalid ? "sourceInvalid" : "failed"},
                "lastError" = ${errMsg},
                "leaseOwner" = NULL,
                "leaseExpiresAt" = NULL,
                "updatedAt" = now()
            WHERE "id" = 1
          `;
          if (sourceInvalid) {
            await tx`
              UPDATE "modelPrices"
              SET "pricingSyncStatus" = 'missing',
                  "pricingSyncReason" = ${errMsg},
                  "updatedAt" = now()
              WHERE "pricingSourceChannelId" = ${claim.snapshot.sourceChannelId}::uuid
                AND "pricingSyncStatus" IN ('synced', 'stale')
            `;
          } else {
            await tx`
              UPDATE "modelPrices"
              SET "pricingSyncStatus" = 'stale',
                  "pricingSyncReason" = ${`最近一次同步失败（${errMsg}），当前保留最近一次可验证价格`},
                  "updatedAt" = now()
              WHERE "pricingSourceChannelId" = ${claim.snapshot.sourceChannelId}::uuid
                AND "pricingSyncStatus" = 'synced'
            `;
          }
          return;
        }

        const enabledChannels = await tx`
          SELECT "models" FROM "channels" WHERE "enabled" = true
        ` as { models: string[] }[];
        const routableModelSet = new Set<string>();
        for (const ch of enabledChannels) {
          if (Array.isArray(ch.models)) {
            for (const m of ch.models) {
              if (typeof m === "string" && m) routableModelSet.add(m);
            }
          }
        }

        const existingRows = await tx`
          SELECT "modelId", "label", "mediaType", "billingMode",
                 "inputPointsPer1m"::text AS "inputPointsPer1m",
                 "outputPointsPer1m"::text AS "outputPointsPer1m",
                 "pointsPerCall"::text AS "pointsPerCall",
                 "pointsPerSecond"::text AS "pointsPerSecond",
                 "defaultMaxTokens", "enabled", "specs",
                 "pricingSourceChannelId",
                 "pricingPointsPerUsd"::text AS "pricingPointsPerUsd",
                 "pricingCategory", "pricingGroup", "pricingGroupRatio",
                 "pricingModelRatio", "pricingCompletionRatio", "pricingModelPrice",
                 "pricingInputPer1mText", "pricingOutputPer1mText", "pricingPerCallText", "pricingBillingExpr",
                 "pricingManualLocked",
                 "pricingSyncStatus", "pricingSyncReason", "pricingSyncedAt"
          FROM "modelPrices"
          FOR UPDATE
        ` as (ExistingModelConfig & { modelId: string })[];
        const existingById = new Map(existingRows.map(row => [row.modelId, row]));
        const pointsPerUsdBigInt = BigInt(claim.snapshot.pointsPerUsd);
        const syncedNow = new Date();
        const catalogModelSet = new Set(catalog.modelIds);
        const unresolvedById = new Map(catalog.unresolvedModels.map(item => [item.modelId, item.reason]));
        let syncedCount = 0;
        let routableCount = 0;
        let unroutedCount = 0;
        let unsupportedCount = 0;
        let firstUnsupportedReason: string | null = null;
        let missingCount = 0;
        let changedPriceCount = 0;

        for (const modelId of catalog.modelIds) {
          const existing = existingById.get(modelId);
          const suggestion = buildAutoModelSuggestion(
            modelId,
            catalog.modelMetadata[modelId],
            pointsPerUsdBigInt,
            existing,
          );
          if (suggestion.input) {
            syncedCount += 1;
            const isRoutable = Boolean(suggestion.input.enabled && routableModelSet.has(modelId));
            if (isRoutable) routableCount += 1;
            else unroutedCount += 1;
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
              existing.pricingBillingExpr !== (suggestion.exactRates?.billingExpr ?? null) ||
              existing.pricingGroup !== (suggestion.group || null) ||
              Number(existing.pricingGroupRatio ?? 0) !== Number(suggestion.groupRatio ?? 0);
            if (priceChanged) changedPriceCount += 1;

            await saveModelInTx(
              tx,
              suggestion.input,
              options?.actorId ?? "00000000-0000-4000-8000-000000000000",
              options?.ip ?? "system",
              {
                sourceChannelId: claim.snapshot.sourceChannelId,
                pointsPerUsd: claim.snapshot.pointsPerUsd,
                category: suggestion.category || null,
                group: suggestion.group || null,
                groupRatio: suggestion.groupRatio,
                modelRatio: suggestion.basis.modelRatio,
                completionRatio: suggestion.basis.completionRatio,
                modelPrice: suggestion.basis.modelPrice,
                inputPer1mText: suggestion.exactRates?.inputPer1mText ?? null,
                outputPer1mText: suggestion.exactRates?.outputPer1mText ?? null,
                perCallText: suggestion.exactRates?.perCallText ?? null,
                billingExpr: suggestion.exactRates?.billingExpr ?? null,
                syncStatus: "synced",
                syncReason: null,
                syncedAt: syncedNow,
                skipAudit: true,
              },
            );

          } else {
            unsupportedCount += 1;
            const reason = suggestion.reason ?? "上游未提供可同步的定价倍率";
            firstUnsupportedReason ??= `${modelId}：${reason}`;
            if (existing) {
              await tx`
                UPDATE "modelPrices"
                SET "pricingSourceChannelId" = ${claim.snapshot.sourceChannelId}::uuid,
                    "pricingSyncStatus" = 'unsupported',
                    "pricingSyncReason" = ${reason},
                    "updatedAt" = now()
                WHERE "modelId" = ${modelId}
              `;
            }

          }
        }

        for (const existing of existingRows) {
          if (catalogModelSet.has(existing.modelId)) continue;
          const unresolvedReason = unresolvedById.get(existing.modelId);
          if (unresolvedReason) {
            await tx`
              UPDATE "modelPrices"
              SET "pricingSourceChannelId" = COALESCE("pricingSourceChannelId", ${claim.snapshot.sourceChannelId}::uuid),
                  "pricingSyncStatus" = 'missing',
                  "pricingSyncReason" = ${unresolvedReason},
                  "updatedAt" = now()
              WHERE "modelId" = ${existing.modelId}
            `;
            continue;
          }
          missingCount += 1;
          const missingReason = "默认定价来源当前未供应可用的模型价格，已暂停新请求";
          await tx`
            UPDATE "modelPrices"
            SET "pricingSourceChannelId" = COALESCE("pricingSourceChannelId", ${claim.snapshot.sourceChannelId}::uuid),
                "pricingSyncStatus" = 'missing',
                "pricingSyncReason" = ${missingReason},
                "updatedAt" = now()
            WHERE "modelId" = ${existing.modelId}
          `;

        }

        const enrichedGroups = enrichCatalogGroups(catalog.groups);
        const unresolvedCount = catalog.unresolvedModels.length;
        // 分组未启用是管理员的主动选择，本身不算 partial；已保存分组失效或与已启用分组重叠才需要处理。
        const attentionCount = catalog.categoryGroups.filter(item => item.invalidGroups.length || item.conflictGroups.length).length;
        const nextStatus = unsupportedCount > 0 || missingCount > 0 || attentionCount > 0 ? "partial" : "succeeded";
        const errorParts: string[] = [];
        if (attentionCount > 0) errorParts.push(`${attentionCount} 个分类的已保存计费分组已失效或存在重叠模型冲突，请重新选择`);
        if (unsupportedCount > 0) errorParts.push(`${unsupportedCount} 个模型不受支持（首个：${firstUnsupportedReason}）`);
        if (missingCount > 0) errorParts.push(`${missingCount} 个模型已无可用上游价格，已暂停新请求`);
        if (unresolvedCount > 0) errorParts.push(`${unresolvedCount} 个模型所属分组未启用`);
        if (unroutedCount > 0) errorParts.push(`已列出 ${syncedCount} 个模型，其中 ${routableCount} 个可调用，${unroutedCount} 个尚未绑定启用渠道`);
        const lastError = errorParts.length ? errorParts.join("；") : null;

        await tx`
          UPDATE "pricingSyncState"
          SET "syncStatus" = ${nextStatus},
              "lastSuccessAt" = ${syncedNow},
              "lastError" = ${lastError},
              "upstreamUserGroup" = ${catalog.userGroup ?? "default"},
              "categories" = ${catalog.categories}::jsonb,
              "groups" = ${enrichedGroups}::jsonb,
              "categoryGroupReports" = ${catalog.categoryGroups}::jsonb,
              "leaseOwner" = NULL,
              "leaseExpiresAt" = NULL,
              "updatedAt" = now()
          WHERE "id" = 1
        `;

        if (verifiedActorId) {
          await writeAudit(tx, {
            actorId: verifiedActorId,
            targetType: "pricingSync",
            targetId: claim.snapshot.sourceChannelId,
            beforeSummary: { pointsPerUsd: claim.snapshot.pointsPerUsd },
            afterSummary: {
              syncStatus: nextStatus,
              syncedCount,
              routableCount,
              unroutedCount,
              changedPriceCount,
              unsupportedCount,
              missingCount,
              unresolvedCount,
              pointsPerUsd: claim.snapshot.pointsPerUsd,
            },
            ip: options?.ip ?? "unknown",
          });
        }
      });
    } catch (writeError) {
      const safeMsg = writeError instanceof Error && writeError.message
        ? writeError.message.slice(0, 256)
        : "保存定价同步结果失败";
      await sql.begin(async tx => {
        await tx`SELECT pg_advisory_xact_lock(hashtext('ssoAdmin:write'))`;
        const rows = await tx`
          SELECT "sourceChannelId", "sourceRevision"::text AS "sourceRevision", "leaseOwner"
          FROM "pricingSyncState"
          WHERE "id" = 1
          FOR UPDATE
        ` as { sourceChannelId: string | null; sourceRevision: string; leaseOwner: string | null }[];
        const cur = rows[0];
        if (
          cur &&
          cur.sourceChannelId?.toLowerCase() === claim.snapshot.sourceChannelId &&
          String(cur.sourceRevision) === claim.snapshot.sourceRevision &&
          cur.leaseOwner === claim.snapshot.leaseToken
        ) {
          await tx`
            UPDATE "pricingSyncState"
            SET "syncStatus" = 'failed',
                "lastError" = ${safeMsg},
                "leaseOwner" = NULL,
                "leaseExpiresAt" = NULL,
                "updatedAt" = now()
            WHERE "id" = 1
          `;
          await tx`
            UPDATE "modelPrices"
            SET "pricingSyncStatus" = 'stale',
                "pricingSyncReason" = ${`最近一次同步写入异常（${safeMsg}），当前保留最近一次可验证价格`},
                "updatedAt" = now()
            WHERE "pricingSourceChannelId" = ${claim.snapshot.sourceChannelId}::uuid
              AND "pricingSyncStatus" = 'synced'
          `;
        }
      }).catch(() => {});
      const errStatus = (writeError as { status?: number } | undefined)?.status;
      if ((options?.session || options?.actorId) && (errStatus === 401 || errStatus === 403)) {
        throw writeError;
      }
    }

    return readPricingSyncSummary(sql);
  }

  return {
    readChannelCatalog,
    saveModelInTx,
    syncDefaultPricingSource,
  };
}

export type AdminPricingSync = ReturnType<typeof createAdminPricingSync>;
