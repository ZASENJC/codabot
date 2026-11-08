import { randomUUID } from "node:crypto";
import { z } from "zod";
import type { SiteModelCatalog } from "@coda/identity/types";
import type { SsoDatabase } from "@/utils/sso/database";
import { assertHttpsOrLoopbackOrigin } from "@/utils/sso/database";
import type { SsoAuthenticatedSession } from "@/utils/sso/identity";
import { channelSaveSchema, channelSyncSchema, defaultPointsPerUsd, pricingSourceActionSchema } from "@/utils/sso/adminSchemas";
import type { AdminContext, AdminSaveInput, AdminChannelSaveInput } from "@/utils/sso/adminContext";
import { formatChannelCatalogView, readPricingSyncSummary, recomputeModelBillingGroupsInTx } from "@/utils/sso/adminCatalog";
import { verifyAdminActor, writeAudit } from "@/utils/sso/adminActor";
import { lockAdminWrite } from "@/utils/sso/adminSyncShared";
import type { AdminPricingSync } from "@/utils/sso/adminPricingSync";

// 模型、渠道、单渠道目录刷新与全局基础定价来源的管理写入。
export function createAdminSaveChannels(ctx: AdminContext, pricingSync: AdminPricingSync) {
  const { database, sql } = ctx;
  const { saveModelInTx, syncChannelCatalog, syncDefaultPricingSource } = pricingSync;

  async function readChannelItem(sqlOrTx: SsoDatabase["sql"], rawChannelId: string) {
    const channelId = rawChannelId.toLowerCase();
    const rows = await sqlOrTx`
      SELECT c."id", c."name", c."baseUrl", c."sealedAccessToken", c."models",
             c."downloadOrigins", c."enabled", c."createdAt", c."updatedAt",
             (ps."sourceChannelId" = c."id") AS "isPricingSource",
             cc."catalog", cc."syncStatus" AS "catalogSyncStatus",
             cc."lastAttemptAt" AS "catalogLastAttemptAt",
             cc."lastSuccessAt" AS "catalogLastSuccessAt",
             cc."lastError" AS "catalogLastError"
      FROM "channels" c
      LEFT JOIN "pricingSyncState" ps ON ps."id" = 1
      LEFT JOIN "channelCatalogs" cc ON cc."channelId" = c."id"
      WHERE c."id" = ${channelId}::uuid
    ` as {
      id: string;
      name: string;
      baseUrl: string;
      sealedAccessToken: string | null;
      models: string[];
      downloadOrigins: string[];
      enabled: boolean;
      createdAt: Date;
      updatedAt: Date;
      isPricingSource: boolean | null;
      catalog: SiteModelCatalog | null;
      catalogSyncStatus: string | null;
      catalogLastAttemptAt: Date | null;
      catalogLastSuccessAt: Date | null;
      catalogLastError: string | null;
    }[];
    const r = rows[0];
    if (!r) return null;
    let accessTokenLast4 = "";
    if (r.sealedAccessToken) {
      try {
        const rawToken = database.unseal<string>(r.sealedAccessToken, `channelAccess:${r.id.toLowerCase()}`);
        accessTokenLast4 = rawToken.slice(-4);
      } catch {
        accessTokenLast4 = "invalid";
      }
    }
    const catalog = formatChannelCatalogView({
      enabled: r.enabled,
      models: r.models,
      catalog: r.catalog,
      syncStatus: r.catalogSyncStatus,
      lastAttemptAt: r.catalogLastAttemptAt,
      lastSuccessAt: r.catalogLastSuccessAt,
      lastError: r.catalogLastError,
    });
    const models = r.catalog && Array.isArray(r.catalog.availableModelIds)
      ? r.catalog.availableModelIds
      : (Array.isArray(r.models) ? r.models : []);
    return {
      id: r.id.toLowerCase(),
      name: r.name,
      baseUrl: r.baseUrl,
      accessTokenLast4,
      models,
      downloadOrigins: Array.isArray(r.downloadOrigins) ? r.downloadOrigins : [],
      enabled: r.enabled,
      isPricingSource: Boolean(r.isPricingSource),
      catalog,
      createdAt: r.createdAt.toISOString(),
      updatedAt: r.updatedAt.toISOString(),
    };
  }

  async function saveChannelCatalogAction(
    session: SsoAuthenticatedSession,
    channelSync: z.infer<typeof channelSyncSchema>,
    ip: string,
  ) {
    const channelId = channelSync.id.toLowerCase();
    await syncChannelCatalog(channelId, {
      force: true,
      throwOnBusy: true,
      session,
      ip,
    });
    const [channelItem, summary] = await Promise.all([
      readChannelItem(sql, channelId),
      readPricingSyncSummary(sql),
    ]);
    if (!channelItem) {
      throw Object.assign(new Error("上游渠道不存在"), { status: 404 });
    }
    return {
      ...channelItem,
      channel: channelItem,
      pricingSync: summary,
    };
  }

  async function savePricingAction(
    session: SsoAuthenticatedSession,
    pricingAction: z.infer<typeof pricingSourceActionSchema>,
    ip: string,
  ) {
    const actionMeta = await sql.begin(async tx => {
      await lockAdminWrite(tx);
      const { actorId } = await verifyAdminActor(tx, session, true);
      await tx`INSERT INTO "pricingSyncState" ("id") VALUES (1) ON CONFLICT ("id") DO NOTHING`;
      const stateRows = await tx`
        SELECT "sourceChannelId", "pointsPerUsd"::text AS "pointsPerUsd",
               "sourceRevision"::text AS "sourceRevision", "syncStatus",
               "leaseOwner", "leaseExpiresAt"
        FROM "pricingSyncState"
        WHERE "id" = 1
        FOR UPDATE
      ` as {
        sourceChannelId: string | null;
        pointsPerUsd: string;
        sourceRevision: string;
        syncStatus: string;
        leaseOwner: string | null;
        leaseExpiresAt: Date | null;
      }[];
      const prev = stateRows[0]!;
      const nowMs = Date.now();
      if (prev.leaseOwner && prev.leaseExpiresAt && prev.leaseExpiresAt.getTime() > nowMs) {
        throw Object.assign(new Error("全局定价同步正在执行中，请稍后再试"), { status: 409 });
      }

      const prevSourceChannelId = prev.sourceChannelId ? prev.sourceChannelId.toLowerCase() : null;
      const nextSourceChannelId = pricingAction.action === "setPricingSource"
        ? (pricingAction.sourceChannelId ? pricingAction.sourceChannelId.toLowerCase() : null)
        : prevSourceChannelId;
      const sourceChannelSwitched = nextSourceChannelId !== prevSourceChannelId;
      const nextPointsPerUsd = pricingAction.action === "setPricingSource"
        ? pricingAction.pointsPerUsd
        : String(prev.pointsPerUsd ?? defaultPointsPerUsd);

      const sourceChanged =
        pricingAction.action === "setPricingSource" &&
        (sourceChannelSwitched || String(prev.pointsPerUsd ?? defaultPointsPerUsd) !== nextPointsPerUsd);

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
        const catRows = await tx`
          SELECT "lockToken", "lockUntil"
          FROM "channelCatalogs"
          WHERE "channelId" = ${nextSourceChannelId}::uuid
          FOR SHARE
        ` as { lockToken: string | null; lockUntil: Date | null }[];
        const ch = chRows[0];
        if (!ch) throw Object.assign(new Error("所选上游渠道不存在"), { status: 404 });
        if (!ch.enabled) throw Object.assign(new Error("所选默认定价来源渠道处于停用状态，请先启用该渠道"), { status: 400 });
        if (!ch.sealedAccessToken) throw Object.assign(new Error("所选渠道尚未保存访问令牌，无法读取上游模型与价格"), { status: 400 });
        const cat = catRows[0];
        if (cat?.lockToken && cat.lockUntil && cat.lockUntil.getTime() > nowMs) {
          throw Object.assign(new Error("所选渠道目录正在同步中，请稍后再试"), { status: 409 });
        }

        await tx`
          UPDATE "pricingSyncState"
          SET "sourceChannelId" = ${nextSourceChannelId}::uuid,
              "pointsPerUsd" = ${nextPointsPerUsd}::bigint,
              "categoryGroups" = '{}'::jsonb,
              "categoryGroupIds" = '{}'::jsonb,
              "categoryGroupReports" = '[]'::jsonb,
              "categories" = CASE WHEN ${sourceChannelSwitched}::boolean THEN '[]'::jsonb ELSE "categories" END,
              "groups" = CASE WHEN ${sourceChannelSwitched}::boolean THEN '[]'::jsonb ELSE "groups" END,
              "upstreamUserGroup" = CASE WHEN ${sourceChannelSwitched}::boolean THEN NULL ELSE "upstreamUserGroup" END,
              "lastError" = CASE WHEN ${sourceChannelSwitched}::boolean THEN NULL ELSE "lastError" END,
              "sourceRevision" = "sourceRevision" + 1,
              "catalogSourceRevision" = CASE WHEN ${sourceChanged}::boolean THEN NULL ELSE "catalogSourceRevision" END,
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
              "categoryGroups" = '{}'::jsonb,
              "categoryGroupIds" = '{}'::jsonb,
              "categoryGroupReports" = '[]'::jsonb,
              "categories" = '[]'::jsonb,
              "groups" = '[]'::jsonb,
              "upstreamUserGroup" = NULL,
              "sourceRevision" = "sourceRevision" + 1,
              "catalogSourceRevision" = NULL,
              "syncStatus" = 'disabled',
              "lastError" = NULL,
              "leaseOwner" = NULL,
              "leaseExpiresAt" = NULL,
              "updatedAt" = now()
          WHERE "id" = 1
        `;
      }

      if (sourceChanged && prevSourceChannelId) {
        await tx`
          UPDATE "modelPrices"
          SET "pricingSyncStatus" = 'missing',
              "pricingSyncReason" = '全局定价来源配置已变更，等待重新同步',
              "updatedAt" = now()
          WHERE "pricingSourceChannelId" = ${prevSourceChannelId}::uuid
            AND "pricingSyncStatus" IN ('synced', 'stale')
        `;
      }

      await writeAudit(tx, {
        actorId,
        targetType: "pricingSync",
        targetId: nextSourceChannelId ?? "disabled",
        beforeSummary: {
          sourceChannelId: prev.sourceChannelId,
          pointsPerUsd: String(prev.pointsPerUsd),
          syncStatus: prev.syncStatus,
        },
        afterSummary: {
          action: pricingAction.action,
          sourceChannelId: nextSourceChannelId,
          pointsPerUsd: nextPointsPerUsd,
        },
        ip,
      });
      return {
        actorId,
        shouldSync: Boolean(nextSourceChannelId),
        forceCatalogRefresh: pricingAction.action === "syncPricingNow",
      };
    });

    const summary = actionMeta.shouldSync
      ? await syncDefaultPricingSource({
          force: actionMeta.forceCatalogRefresh,
          throwOnBusy: true,
          actorId: actionMeta.actorId,
          session,
          ip,
        })
      : await readPricingSyncSummary(sql);
    return { pricingSync: summary };
  }

  async function saveModels(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
    return saveModelInTx(tx, rawInput, actorId, ip);
  }

  async function saveChannels(tx: SsoDatabase["sql"], { actorId, rawInput, ip, requestCatalogSync }: AdminChannelSaveInput) {
    const input = channelSaveSchema.parse(rawInput);
    const baseOrigin = assertHttpsOrLoopbackOrigin(input.baseUrl, "渠道上游地址").origin;
    const downloadOrigins = Array.from(
      new Set(input.downloadOrigins.map(o => assertHttpsOrLoopbackOrigin(o, "媒体下载源地址").origin)),
    );
    const channelId = (input.id ?? randomUUID()).toLowerCase();

    await tx`INSERT INTO "pricingSyncState" ("id") VALUES (1) ON CONFLICT ("id") DO NOTHING`;
    const syncStateRows = await tx`
      SELECT "sourceChannelId"
      FROM "pricingSyncState"
      WHERE "id" = 1
      FOR UPDATE
    ` as { sourceChannelId: string | null }[];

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
      sealedApiKey: string | null;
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

    const catLockRows = await tx`
      SELECT "lockToken", "lockUntil"
      FROM "channelCatalogs"
      WHERE "channelId" = ${channelId}::uuid
      FOR UPDATE
    ` as { lockToken: string | null; lockUntil: Date | null }[];
    if (catLockRows[0]?.lockToken && catLockRows[0].lockUntil && catLockRows[0].lockUntil.getTime() > Date.now()) {
      throw Object.assign(new Error("该渠道目录正在同步中，请稍后再修改渠道配置"), { status: 409 });
    }

    const rawAccessToken = input.accessToken?.trim() ?? "";
    const existingAccessToken = existing?.sealedAccessToken
      ? database.unseal<string>(existing.sealedAccessToken, `channelAccess:${channelId}`)
      : null;

    let resolvedAccessToken: string;
    if (rawAccessToken) {
      resolvedAccessToken = rawAccessToken;
    } else if (!existing) {
      throw Object.assign(new Error("新建渠道必须提供访问令牌"), { status: 400 });
    } else if (existing.baseUrl !== baseOrigin) {
      throw Object.assign(new Error("修改渠道上游地址时必须重新提供访问令牌"), { status: 400 });
    } else if (!existingAccessToken) {
      throw Object.assign(new Error("该渠道尚未保存访问令牌，请提供访问令牌"), { status: 400 });
    } else {
      resolvedAccessToken = existingAccessToken;
    }

    const credentialsChanged =
      !existing ||
      existing.baseUrl !== baseOrigin ||
      resolvedAccessToken !== existingAccessToken;

    const sealedAccessToken = database.seal(resolvedAccessToken, `channelAccess:${channelId}`);
    const accessTokenLast4 = resolvedAccessToken.slice(-4);
    const preservedModels = existing && !credentialsChanged && Array.isArray(existing.models) ? existing.models : [];

    await tx`
      INSERT INTO "channels" (
        "id", "name", "baseUrl", "sealedApiKey", "sealedAccessToken", "models", "weight",
        "priority", "downloadOrigins", "enabled", "updatedAt"
      ) VALUES (
        ${channelId}::uuid,
        ${input.name},
        ${baseOrigin},
        ${existing?.sealedApiKey ?? null},
        ${sealedAccessToken},
        ${preservedModels}::jsonb,
        ${existing?.weight ?? 1},
        ${existing?.priority ?? 0},
        ${downloadOrigins}::jsonb,
        ${input.enabled},
        now()
      )
      ON CONFLICT ("id") DO UPDATE SET
        "name" = EXCLUDED."name",
        "baseUrl" = EXCLUDED."baseUrl",
        "sealedAccessToken" = EXCLUDED."sealedAccessToken",
        "models" = EXCLUDED."models",
        "downloadOrigins" = EXCLUDED."downloadOrigins",
        "enabled" = EXCLUDED."enabled",
        "updatedAt" = now()
    `;

    if (!existing) {
      await tx`
        INSERT INTO "channelCatalogs" ("channelId", "catalog", "sourceRevision", "syncStatus")
        VALUES (${channelId}::uuid, NULL, 1, ${input.enabled ? "idle" : "disabled"})
        ON CONFLICT ("channelId") DO UPDATE SET
          "catalog" = NULL,
          "sourceRevision" = "channelCatalogs"."sourceRevision" + 1,
          "syncStatus" = EXCLUDED."syncStatus",
          "lastSuccessAt" = NULL,
          "lastError" = NULL,
          "lockToken" = NULL,
          "lockUntil" = NULL,
          "updatedAt" = now()
      `;
    } else if (credentialsChanged) {
      await tx`
        INSERT INTO "channelCatalogs" ("channelId", "catalog", "sourceRevision", "syncStatus")
        VALUES (${channelId}::uuid, NULL, 1, ${input.enabled ? "idle" : "disabled"})
        ON CONFLICT ("channelId") DO UPDATE SET
          "catalog" = NULL,
          "sourceRevision" = "channelCatalogs"."sourceRevision" + 1,
          "syncStatus" = ${input.enabled ? "idle" : "disabled"},
          "lastSuccessAt" = NULL,
          "lastError" = NULL,
          "lockToken" = NULL,
          "lockUntil" = NULL,
          "updatedAt" = now()
      `;
      // 渠道凭据或上游地址变化时，立即清空绑定该渠道的所有计费分组旧密钥，防止继续使用旧凭据派发。
      await tx`
        UPDATE "billingGroups"
        SET "sealedApiKey" = NULL,
            "credentialRevision" = NULL,
            "lockToken" = NULL,
            "lockUntil" = NULL,
            "syncStatus" = 'idle',
            "syncError" = '渠道凭据已变更，等待重新同步目录与分组密钥',
            "updatedAt" = now()
        WHERE "sourceChannelId" = ${channelId}::uuid
      `;
    } else if (!input.enabled) {
      await tx`
        UPDATE "channelCatalogs"
        SET "syncStatus" = CASE WHEN "syncStatus" = 'sourceInvalid' THEN 'sourceInvalid' ELSE 'disabled' END,
            "lockToken" = NULL,
            "lockUntil" = NULL,
            "updatedAt" = now()
        WHERE "channelId" = ${channelId}::uuid
      `;
    } else {
      await tx`
        UPDATE "channelCatalogs"
        SET "syncStatus" = CASE
              WHEN "catalog" IS NOT NULL AND "lastSuccessAt" IS NOT NULL THEN 'synced'
              ELSE 'idle'
            END,
            "lockToken" = NULL,
            "lockUntil" = NULL,
            "updatedAt" = now()
        WHERE "channelId" = ${channelId}::uuid
          AND "syncStatus" = 'disabled'
      `;
    }

    const wasPricingSource = syncStateRows[0]?.sourceChannelId?.toLowerCase() === channelId;
    if (wasPricingSource) {
      const invalidReason = !input.enabled ? "默认定价来源渠道已停用" : null;
      if (invalidReason || credentialsChanged) {
        await tx`
          UPDATE "pricingSyncState"
          SET "sourceRevision" = "sourceRevision" + 1,
              "catalogSourceRevision" = NULL,
              "syncStatus" = ${invalidReason ? "sourceInvalid" : "idle"},
              "lastError" = ${invalidReason},
              "leaseOwner" = NULL,
              "leaseExpiresAt" = NULL,
              "updatedAt" = now()
          WHERE "id" = 1
        `;
        await tx`
          UPDATE "modelPrices"
          SET "pricingSyncStatus" = 'missing',
              "pricingSyncReason" = ${invalidReason ?? "定价来源凭据已变更，等待重新同步"},
              "updatedAt" = now()
          WHERE "pricingSourceChannelId" = ${channelId}::uuid
            AND "pricingSyncStatus" IN ('synced', 'stale')
        `;
      } else if (input.enabled && existing && !existing.enabled) {
        await tx`
          UPDATE "pricingSyncState"
          SET "syncStatus" = 'idle',
              "lastError" = NULL,
              "leaseOwner" = NULL,
              "leaseExpiresAt" = NULL,
              "updatedAt" = now()
          WHERE "id" = 1
        `;
      }
    }

    await recomputeModelBillingGroupsInTx(tx);

    if (input.enabled && (credentialsChanged || !existing?.enabled)) {
      requestCatalogSync(channelId, actorId);
    }

    const beforeSummary = existing
      ? {
          id: existing.id.toLowerCase(),
          name: existing.name,
          baseUrl: existing.baseUrl,
          downloadOrigins: existing.downloadOrigins,
          enabled: existing.enabled,
        }
      : null;
    const afterSummary = {
      id: channelId,
      name: input.name,
      baseUrl: baseOrigin,
      accessTokenLast4,
      models: preservedModels,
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
    readChannelItem: (channelId: string) => readChannelItem(sql, channelId),
    saveChannelCatalogAction,
    savePricingAction,
    saveModels,
    saveChannels,
  };
}

export type AdminSaveChannels = ReturnType<typeof createAdminSaveChannels>;
