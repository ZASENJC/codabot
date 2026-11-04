import { randomUUID } from "node:crypto";
import { z } from "zod";
import { uncategorizedCategoryName } from "@coda/identity/newApi";
import type { SsoDatabase } from "@/utils/sso/database";
import { assertHttpsOrLoopbackOrigin } from "@/utils/sso/database";
import type { SsoAuthenticatedSession } from "@/utils/sso/identity";
import { channelSaveSchema, defaultPointsPerUsd, pricingSourceActionSchema, sameStringSet } from "@/utils/sso/adminSchemas";
import type { AdminContext, AdminSaveInput, AdminChannelSaveInput } from "@/utils/sso/adminContext";
import { normalizeCategoryGroups, readPricingSyncSummary } from "@/utils/sso/adminCatalog";
import { verifyAdminActor, writeAudit } from "@/utils/sso/adminActor";
import type { AdminPricingSync } from "@/utils/sso/adminPricingSync";

// 模型、渠道与全局定价来源的管理写入。
export function createAdminSaveChannels(ctx: AdminContext, { saveModelInTx, syncDefaultPricingSource }: AdminPricingSync) {
  const { database, sql } = ctx;

  async function savePricingAction(session: SsoAuthenticatedSession, pricingAction: z.infer<typeof pricingSourceActionSchema>, ip: string) {
    const actionMeta = await sql.begin(async tx => {
      await tx`SELECT pg_advisory_xact_lock(hashtext('ssoAdmin:write'))`;
      const { actorId } = await verifyAdminActor(tx, session, true);
      await tx`INSERT INTO "pricingSyncState" ("id") VALUES (1) ON CONFLICT ("id") DO NOTHING`;
      const stateRows = await tx`
          SELECT "sourceChannelId", "pointsPerUsd"::text AS "pointsPerUsd",
                 "categoryGroups", "categories",
                 "sourceRevision"::text AS "sourceRevision", "syncStatus"
          FROM "pricingSyncState"
          WHERE "id" = 1
          FOR UPDATE
        ` as {
        sourceChannelId: string | null;
        pointsPerUsd: string;
        categoryGroups: unknown;
        categories: { id: string; name: string }[] | null;
        sourceRevision: string;
        syncStatus: string;
      }[];
      const prev = stateRows[0]!;
      const prevSourceChannelId = prev.sourceChannelId ? prev.sourceChannelId.toLowerCase() : null;
      const nextSourceChannelId = pricingAction.action === "setPricingSource"
        ? (pricingAction.sourceChannelId ? pricingAction.sourceChannelId.toLowerCase() : null)
        : prevSourceChannelId;
      const sourceChannelSwitched = nextSourceChannelId !== prevSourceChannelId;
      const nextPointsPerUsd = pricingAction.action === "setPricingSource"
        ? pricingAction.pointsPerUsd
        : String(prev.pointsPerUsd ?? defaultPointsPerUsd);
      const prevCategoryGroups = normalizeCategoryGroups(prev.categoryGroups);
      const nextCategoryGroups = pricingAction.action === "setPricingSource" && pricingAction.categoryGroups !== undefined
        ? normalizeCategoryGroups(pricingAction.categoryGroups)
        : (pricingAction.action === "setPricingSource" && sourceChannelSwitched ? {} : prevCategoryGroups);
      if (pricingAction.action === "setPricingSource" && prevSourceChannelId) {
        const sourceChanged = sourceChannelSwitched || String(prev.pointsPerUsd ?? defaultPointsPerUsd) !== nextPointsPerUsd;
        const changedCategoryIds = [...new Set([...Object.keys(prevCategoryGroups), ...Object.keys(nextCategoryGroups)])]
          // 键缺失（默认）与空数组（明确不启用）语义不同，视为变化。
          .filter(id => !(id in prevCategoryGroups && id in nextCategoryGroups && sameStringSet(prevCategoryGroups[id]!, nextCategoryGroups[id]!)));
        if (sourceChanged) {
          await tx`
              UPDATE "modelPrices"
              SET "pricingSyncStatus" = 'missing',
                  "pricingSyncReason" = '全局定价来源配置已变更，等待重新同步', "updatedAt" = now()
              WHERE "pricingSourceChannelId" = ${prevSourceChannelId}::uuid
                AND "pricingSyncStatus" IN ('synced', 'stale')
            `;
        } else if (changedCategoryIds.length) {
          // 只下线计费分组选择发生变化的分类；pricingCategory 保存分类名，空串键对应未分类分组。
          const names = new Map((Array.isArray(prev.categories) ? prev.categories : []).map(item => [item.id, item.name]));
          const changedNames = changedCategoryIds.map(id => id ? names.get(id) : uncategorizedCategoryName).filter((name): name is string => Boolean(name));
          if (changedNames.length) {
            await tx`
                UPDATE "modelPrices"
                SET "pricingSyncStatus" = 'missing',
                    "pricingSyncReason" = '分类计费分组已变更，等待重新同步', "updatedAt" = now()
                WHERE "pricingSourceChannelId" = ${prevSourceChannelId}::uuid
                  AND "pricingSyncStatus" IN ('synced', 'stale')
                  AND COALESCE("pricingCategory", ${uncategorizedCategoryName}) IN (SELECT jsonb_array_elements_text(${changedNames}::jsonb))
              `;
          }
        }
      }

      if (pricingAction.action === "syncPricingNow" && !nextSourceChannelId) {
        throw Object.assign(new Error("请先选择一个已配置访问令牌的上游渠道作为默认定价来源"), { status: 400 });
      }

      if (nextSourceChannelId) {
        const chRows = await tx`
            SELECT "id", "name", "enabled", "sealedAccessToken"
            FROM "channels"
            WHERE "id" = ${nextSourceChannelId}::uuid
            FOR SHARE
          ` as { id: string; name: string; enabled: boolean; sealedAccessToken: string | null }[];
        const ch = chRows[0];
        if (!ch) throw Object.assign(new Error("所选上游渠道不存在"), { status: 404 });
        if (!ch.enabled) throw Object.assign(new Error("所选默认定价来源渠道处于停用状态，请先启用该渠道"), { status: 400 });
        if (!ch.sealedAccessToken) throw Object.assign(new Error("所选渠道尚未保存访问令牌，无法读取上游模型与分组倍率"), { status: 400 });
        // 切换来源时清掉上一个渠道的分类与分组报告，避免新渠道首次同步失败后残留旧数据。
        await tx`
            UPDATE "pricingSyncState"
            SET "sourceChannelId" = ${nextSourceChannelId}::uuid,
                "pointsPerUsd" = ${nextPointsPerUsd}::bigint,
                "categoryGroups" = ${nextCategoryGroups}::jsonb,
                "categoryGroupReports" = CASE WHEN ${sourceChannelSwitched}::boolean THEN '[]'::jsonb ELSE "categoryGroupReports" END,
                "categories" = CASE WHEN ${sourceChannelSwitched}::boolean THEN '[]'::jsonb ELSE "categories" END,
                "groups" = CASE WHEN ${sourceChannelSwitched}::boolean THEN '[]'::jsonb ELSE "groups" END,
                "upstreamUserGroup" = CASE WHEN ${sourceChannelSwitched}::boolean THEN NULL ELSE "upstreamUserGroup" END,
                "lastError" = CASE WHEN ${sourceChannelSwitched}::boolean THEN NULL ELSE "lastError" END,
                "sourceRevision" = "sourceRevision" + 1,
                "syncStatus" = 'idle',
                "leaseOwner" = NULL,
                "leaseExpiresAt" = NULL,
                "updatedAt" = now()
            WHERE "id" = 1
          `;
      } else {
        await tx`
            UPDATE "pricingSyncState"
            SET "sourceChannelId" = NULL,
                "pointsPerUsd" = ${nextPointsPerUsd}::bigint,
                "categoryGroups" = ${nextCategoryGroups}::jsonb,
                "categoryGroupReports" = '[]'::jsonb,
                "categories" = '[]'::jsonb,
                "groups" = '[]'::jsonb,
                "upstreamUserGroup" = NULL,
                "sourceRevision" = "sourceRevision" + 1,
                "syncStatus" = 'disabled',
                "lastError" = NULL,
                "leaseOwner" = NULL,
                "leaseExpiresAt" = NULL,
                "updatedAt" = now()
            WHERE "id" = 1
          `;
      }

      await writeAudit(tx, {
        actorId,
        targetType: "pricingSync",
        targetId: nextSourceChannelId ?? "disabled",
        beforeSummary: {
          sourceChannelId: prev.sourceChannelId,
          pointsPerUsd: String(prev.pointsPerUsd),
          categoryGroups: prevCategoryGroups,
          syncStatus: prev.syncStatus,
        },
        afterSummary: {
          action: pricingAction.action,
          sourceChannelId: nextSourceChannelId,
          pointsPerUsd: nextPointsPerUsd,
          categoryGroups: nextCategoryGroups,
        },
        ip,
      });
      return { actorId, shouldSync: Boolean(nextSourceChannelId) };
    });

    const pricingSync = actionMeta.shouldSync
      ? await syncDefaultPricingSource({ force: true, actorId: actionMeta.actorId, session, ip })
      : await readPricingSyncSummary(sql);
    return { pricingSync };
  }

  async function saveModels(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
    return saveModelInTx(tx, rawInput, actorId, ip);
  }

  async function saveChannels(tx: SsoDatabase["sql"], { actorId, rawInput, ip, channelSync, channelCatalogResult, requestAutoSync }: AdminChannelSaveInput) {
    if (channelSync && channelCatalogResult) {
      const currentRows = await tx`
              SELECT "id", "baseUrl", "models", "enabled", "sealedApiKey", "sealedAccessToken"
              FROM "channels"
              WHERE "id" = ${channelSync.id}::uuid
              FOR UPDATE
            ` as {
        id: string;
        baseUrl: string;
        models: string[];
        enabled: boolean;
        sealedApiKey: string;
        sealedAccessToken: string | null;
      }[];
      const current = currentRows[0];
      if (!current) throw Object.assign(new Error("上游渠道不存在"), { status: 404 });
      await tx`INSERT INTO "pricingSyncState" ("id") VALUES (1) ON CONFLICT ("id") DO NOTHING`;
      const syncRows = await tx`
              SELECT "sourceChannelId", "sourceRevision"::text AS "sourceRevision"
              FROM "pricingSyncState"
              WHERE "id" = 1
              FOR UPDATE
            ` as { sourceChannelId: string | null; sourceRevision: string }[];
      const currentRevision = String(syncRows[0]?.sourceRevision ?? "1");
      if (
        current.baseUrl !== channelCatalogResult.snapshot.baseUrl ||
        current.sealedApiKey !== channelCatalogResult.snapshot.sealedApiKey ||
        current.sealedAccessToken !== channelCatalogResult.snapshot.sealedAccessToken ||
        current.enabled !== channelCatalogResult.snapshot.enabled ||
        currentRevision !== channelCatalogResult.snapshot.sourceRevision
      ) {
        throw Object.assign(new Error("渠道凭据或定价同步配置已变化，请重新读取模型目录"), { status: 409 });
      }
      const listedRows = await tx`
              SELECT "modelId" FROM "modelPrices"
              WHERE "pricingSyncStatus" IN ('synced', 'stale')
                AND "pricingSourceChannelId" = ${syncRows[0]?.sourceChannelId ?? null}::uuid
                AND "pricingSyncedAt" IS NOT NULL
                AND "billingMode" IN ('tokens', 'perCall')
              FOR SHARE
            ` as { modelId: string }[];
      const listed = new Set(listedRows.map(row => row.modelId));
      const available = new Set(channelCatalogResult.rawCatalog.availableModelIds);
      const syncedIds = Array.from(new Set(channelSync.modelIds ?? [])).filter(id => listed.has(id) && available.has(id));
      if (!syncedIds.length) throw Object.assign(new Error("所选模型均不在当前可绑定目录中"), { status: 400 });
      const existingModels = Array.isArray(current.models) ? current.models : [];
      const mergedModels = Array.from(new Set([...existingModels, ...syncedIds]));
      await tx`UPDATE "channels" SET "models" = ${mergedModels}::jsonb, "updatedAt" = now() WHERE "id" = ${channelSync.id}::uuid`;
      await writeAudit(tx, {
        actorId,
        targetType: "channel",
        targetId: channelSync.id,
        beforeSummary: { models: current.models },
        afterSummary: {
          models: mergedModels,
          boundModels: syncedIds,
        },
        ip,
      });
      return { id: channelSync.id, models: mergedModels, boundCount: syncedIds.length };
    }

    const input = channelSaveSchema.parse(rawInput);
    const baseOrigin = assertHttpsOrLoopbackOrigin(input.baseUrl, "渠道上游地址").origin;
    const downloadOrigins = Array.from(
      new Set(input.downloadOrigins.map(o => assertHttpsOrLoopbackOrigin(o, "媒体下载源地址").origin)),
    );
    const channelId = (input.id ?? randomUUID()).toLowerCase();
    const aad = `channel:${channelId}`;

    const existingRows = await tx`
            SELECT "id", "name", "baseUrl", "sealedApiKey", "sealedAccessToken", "models", "weight",
                   "priority", "downloadOrigins", "enabled"
            FROM "channels"
            WHERE "id" = ${channelId}::uuid
            FOR UPDATE
          ` as {
      id: string;
      name: string;
      baseUrl: string;
      sealedApiKey: string;
      sealedAccessToken: string | null;
      models: string[];
      weight: number;
      priority: number;
      downloadOrigins: string[];
      enabled: boolean;
    }[];
    const existing = existingRows[0] ?? null;

    if (existing && existing.baseUrl !== baseOrigin) {
      const usageRef = await tx`
              SELECT "id" FROM "usage" WHERE "channelId" = ${channelId}::uuid LIMIT 1
            ` as { id: string }[];
      if (usageRef[0]) {
        throw Object.assign(
          new Error("该渠道已有历史调用记录，不允许修改上游地址，请停用旧渠道并新建渠道"),
          { status: 400 },
        );
      }
    }

    let resolvedKey: string;
    if (input.apiKey !== undefined && input.apiKey !== "") {
      resolvedKey = input.apiKey;
    } else if (existing?.sealedApiKey) {
      if (existing.baseUrl !== baseOrigin) {
        throw Object.assign(new Error("修改渠道上游地址时必须重新提供 API Key"), { status: 400 });
      }
      resolvedKey = database.unseal<string>(existing.sealedApiKey, aad);
    } else {
      throw Object.assign(new Error("新建渠道必须提供 API Key"), { status: 400 });
    }
    // 未结束的任务按渠道 ID 读取当前 Key 查询与对账；更换 Key（可能属于另一个上游账号）会让它们无法查询，必须等其结算后再更换。
    if (existing?.sealedApiKey && resolvedKey !== database.unseal<string>(existing.sealedApiKey, aad)) {
      const outstanding = await tx`
              SELECT "id" FROM "usage" WHERE "channelId" = ${channelId}::uuid AND "state" IN ('running', 'unknown') LIMIT 1
            ` as { id: string }[];
      if (outstanding[0]) {
        throw Object.assign(
          new Error("该渠道仍有未结束或结果未知的任务，暂不能更换 API Key；可先停用渠道阻止新请求，待任务结算后再更换"),
          { status: 409, code: "channel_has_outstanding_tasks" },
        );
      }
    }

    const sealedApiKey = database.seal(resolvedKey, aad);
    const apiKeyLast4 = resolvedKey.slice(-4);
    const rawAccessToken = input.accessToken?.trim() ?? "";
    const resolvedAccessToken = rawAccessToken
      ? rawAccessToken
      : existing?.sealedAccessToken && existing.baseUrl === baseOrigin
        ? database.unseal<string>(existing.sealedAccessToken, `channelAccess:${channelId}`)
        : null;
    const sealedAccessToken = resolvedAccessToken ? database.seal(resolvedAccessToken, `channelAccess:${channelId}`) : null;
    const accessTokenLast4 = resolvedAccessToken?.slice(-4) ?? "";


    await tx`
            INSERT INTO "channels" (
              "id", "name", "baseUrl", "sealedApiKey", "sealedAccessToken", "models", "weight",
              "priority", "downloadOrigins", "enabled", "updatedAt"
            ) VALUES (
              ${channelId}::uuid,
              ${input.name},
              ${baseOrigin},
              ${sealedApiKey},
              ${sealedAccessToken},
              ${input.models}::jsonb,
              ${input.weight},
              ${input.priority},
              ${downloadOrigins}::jsonb,
              ${input.enabled},
              now()
            )
            ON CONFLICT ("id") DO UPDATE SET
              "name" = EXCLUDED."name",
              "baseUrl" = EXCLUDED."baseUrl",
              "sealedApiKey" = EXCLUDED."sealedApiKey",
              "sealedAccessToken" = EXCLUDED."sealedAccessToken",
              "models" = EXCLUDED."models",
              "weight" = EXCLUDED."weight",
              "priority" = EXCLUDED."priority",
              "downloadOrigins" = EXCLUDED."downloadOrigins",
              "enabled" = EXCLUDED."enabled",
              "updatedAt" = now()
          `;

    await tx`INSERT INTO "pricingSyncState" ("id") VALUES (1) ON CONFLICT ("id") DO NOTHING`;
    const syncStateRows = await tx`
            SELECT "sourceChannelId", "pointsPerUsd"::text AS "pointsPerUsd"
            FROM "pricingSyncState"
            WHERE "id" = 1
            FOR UPDATE
          ` as { sourceChannelId: string | null; pointsPerUsd: string }[];
    const currentSyncState = syncStateRows[0];
    const wasPricingSource = currentSyncState?.sourceChannelId?.toLowerCase() === channelId;
    if (wasPricingSource) {
      const invalidReason = !input.enabled
        ? "默认定价来源渠道已停用"
        : !sealedAccessToken ? "默认定价来源渠道缺少访问令牌" : null;
      await tx`
              UPDATE "pricingSyncState"
              SET "sourceRevision" = "sourceRevision" + 1,
                  "syncStatus" = ${invalidReason ? "sourceInvalid" : "idle"},
                  "lastError" = ${invalidReason}, "leaseOwner" = NULL,
                  "leaseExpiresAt" = NULL, "updatedAt" = now()
              WHERE "id" = 1
            `;
      if (invalidReason || existing?.baseUrl !== baseOrigin || input.accessToken) {
        await tx`
                UPDATE "modelPrices"
                SET "pricingSyncStatus" = 'missing',
                    "pricingSyncReason" = ${invalidReason ?? "定价来源凭据已变更，等待重新同步"},
                    "updatedAt" = now()
                WHERE "pricingSourceChannelId" = ${channelId}::uuid
                  AND "pricingSyncStatus" IN ('synced', 'stale')
              `;
      }
      if (!invalidReason) requestAutoSync(actorId);
    }

    const beforeSummary = existing
      ? {
          id: existing.id,
          name: existing.name,
          baseUrl: existing.baseUrl,
          models: existing.models,
          weight: existing.weight,
          priority: existing.priority,
          downloadOrigins: existing.downloadOrigins,
          enabled: existing.enabled,
        }
      : null;
    const afterSummary = {
      id: channelId,
      name: input.name,
      baseUrl: baseOrigin,
      apiKeyLast4,
      accessTokenLast4,
      models: input.models,
      weight: input.weight,
      priority: input.priority,
      downloadOrigins,
      enabled: input.enabled,
    };
    await writeAudit(tx, {
      actorId,
      targetType: "channel",
      targetId: channelId,
      beforeSummary,
      afterSummary,
      ip,
    });
    return afterSummary;
  }

  return {
    savePricingAction,
    saveModels,
    saveChannels,
  };
}

export type AdminSaveChannels = ReturnType<typeof createAdminSaveChannels>;
