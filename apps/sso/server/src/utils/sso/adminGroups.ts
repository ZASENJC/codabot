import { randomUUID } from "node:crypto";
import type { SiteModelCatalog } from "@coda/identity/types";
import { billingGroupSaveSchema } from "@/utils/sso/adminSchemas";
import type { AdminContext, AdminSaveInput } from "@/utils/sso/adminContext";
import {
  getCatalogGroupModelIds,
  normalizeFullCatalog,
  recomputeModelBillingGroupsInTx,
  type BillingGroupSyncStatus,
  type ChannelCatalogSyncStatus,
} from "@/utils/sso/adminCatalog";
import { writeAudit } from "@/utils/sso/adminActor";
import type { AdminPricingSync } from "@/utils/sso/adminPricingSync";
import type { SsoDatabase } from "@/utils/sso/database";

// 分组定价管理：每个本地分组固定独立 UUID、名称、本地 ratio，单选上游渠道与上游分组；
// 严格校验与其他分组模型集合无交集（冲突返回 409，禁止抢占），仅换绑递增 bindingRevision，源变更立即清除旧组凭据并在事务外通过 CAS 签发持久分组密钥。
export function createAdminGroups(ctx: AdminContext, pricingSync: AdminPricingSync) {
  const { sql } = ctx;

  async function readGroupItem(sqlOrTx: SsoDatabase["sql"], rawGroupId: string) {
    const groupId = rawGroupId.toLowerCase();
    const rows = await sqlOrTx`
      SELECT bg."id", bg."label", bg."ratio", bg."sourceChannelId",
             c."name" AS "channelName", bg."upstreamGroupId",
             bg."bindingRevision"::text AS "bindingRevision",
             bg."syncStatus", bg."syncError", bg."conflictModelIds",
             bg."createdAt", bg."updatedAt",
             cc."catalog",
             (SELECT COUNT(*)::int FROM "modelPrices" mp WHERE mp."billingGroupId" = bg."id") AS "assignedModelCount"
      FROM "billingGroups" bg
      LEFT JOIN "channels" c ON c."id" = bg."sourceChannelId"
      LEFT JOIN "channelCatalogs" cc ON cc."channelId" = bg."sourceChannelId"
      WHERE bg."id" = ${groupId}::uuid
    ` as {
      id: string;
      label: string;
      ratio: number | null;
      sourceChannelId: string | null;
      channelName: string | null;
      upstreamGroupId: string | null;
      bindingRevision: string;
      syncStatus: BillingGroupSyncStatus;
      syncError: string | null;
      conflictModelIds: unknown;
      createdAt: Date;
      updatedAt: Date;
      catalog: SiteModelCatalog | null;
      assignedModelCount: number;
    }[];
    const row = rows[0];
    if (!row) return null;
    const assignedCount = Number(row.assignedModelCount ?? 0);
    const catalogCount = row.catalog && row.upstreamGroupId
      ? getCatalogGroupModelIds(normalizeFullCatalog(row.catalog), row.upstreamGroupId).length
      : 0;
    const conflictModelIds = Array.isArray(row.conflictModelIds)
      ? row.conflictModelIds.filter((id): id is string => typeof id === "string")
      : [];
    return {
      id: row.id.toLowerCase(),
      label: row.label,
      ratio: row.ratio === null ? null : Number(row.ratio),
      sourceChannelId: row.sourceChannelId ? row.sourceChannelId.toLowerCase() : null,
      channelName: row.channelName ?? null,
      upstreamGroupId: row.upstreamGroupId ?? null,
      modelCount: assignedCount > 0 ? assignedCount : catalogCount,
      syncStatus: row.syncStatus,
      syncError: row.syncError ?? null,
      conflictModelIds,
      createdAt: row.createdAt.toISOString(),
      updatedAt: row.updatedAt.toISOString(),
    };
  }

  async function saveGroups(
    tx: SsoDatabase["sql"],
    {
      actorId,
      rawInput,
      ip,
      requestGroupKeyProvision,
    }: AdminSaveInput & {
      requestGroupKeyProvision?: (info: { groupId: string; sampleModelId: string }) => void;
    },
  ) {
    const input = billingGroupSaveSchema.parse(rawInput);
    const groupId = (input.id ?? randomUUID()).toLowerCase();
    const sourceChannelId = input.sourceChannelId.toLowerCase();
    const upstreamGroupId = input.upstreamGroupId.trim();
    const ratio = input.ratio;

    if (pricingSync.isGroupKeySyncing(groupId)) {
      throw Object.assign(new Error("该分组正在同步上游访问密钥，请稍后再试"), { status: 409 });
    }

    // 严格按 channels -> channelCatalogs -> billingGroups 顺序加锁，与网关 holdForRequest 保持一致。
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
             "syncStatus", "lastSuccessAt", "lockToken", "lockUntil"
      FROM "channelCatalogs"
      ORDER BY "channelId" ASC
      FOR SHARE
    ` as {
      channelId: string;
      catalog: SiteModelCatalog | null;
      sourceRevision: string;
      syncStatus: ChannelCatalogSyncStatus;
      lastSuccessAt: Date | null;
      lockToken: string | null;
      lockUntil: Date | null;
    }[];

    const allBillingGroups = await tx`
      SELECT "id", "label", "ratio", "sourceChannelId", "upstreamGroupId",
             "sealedApiKey", "credentialRevision"::text AS "credentialRevision",
             "bindingRevision"::text AS "bindingRevision",
             "syncStatus", "syncError", "lockToken", "lockUntil"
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
      lockToken: string | null;
      lockUntil: Date | null;
    }[];

    const channelMap = new Map(channelRows.map(ch => [ch.id.toLowerCase(), ch]));
    const catalogMap = new Map(catalogRows.map(cat => [cat.channelId.toLowerCase(), cat]));

    const nowMs = Date.now();
    const existing = allBillingGroups.find(g => g.id.toLowerCase() === groupId) ?? null;
    if (existing?.lockToken && existing.lockUntil && existing.lockUntil.getTime() > nowMs) {
      throw Object.assign(new Error("该分组正在同步上游访问密钥，请稍后再试"), { status: 409 });
    }

    const targetChannel = channelMap.get(sourceChannelId);
    if (!targetChannel) {
      throw Object.assign(new Error("所选上游渠道不存在"), { status: 404 });
    }
    if (!targetChannel.sealedAccessToken) {
      throw Object.assign(new Error("所选上游渠道尚未配置访问令牌"), { status: 400 });
    }

    const targetCatalogRow = catalogMap.get(sourceChannelId);
    if (
      targetCatalogRow?.lockToken &&
      targetCatalogRow.lockUntil &&
      targetCatalogRow.lockUntil.getTime() > nowMs &&
      !targetCatalogRow.catalog
    ) {
      throw Object.assign(new Error("所选上游渠道目录正在同步中，请稍后再试"), { status: 409 });
    }
    if (
      !targetCatalogRow ||
      !targetCatalogRow.catalog ||
      !targetCatalogRow.lastSuccessAt ||
      !["synced", "stale"].includes(targetCatalogRow.syncStatus)
    ) {
      throw Object.assign(new Error("所选上游渠道目录尚未同步或已失效，请先刷新该渠道目录"), { status: 400 });
    }

    const normalizedTargetCatalog = normalizeFullCatalog(targetCatalogRow.catalog);
    const upstreamGroup = normalizedTargetCatalog.groups.find(g => g.id === upstreamGroupId);
    if (!upstreamGroup) {
      throw Object.assign(new Error(`所选上游渠道目录中不存在分组 "${upstreamGroupId}"`), { status: 400 });
    }
    if (upstreamGroup.subscriptionOnly) {
      throw Object.assign(new Error(`上游分组 "${upstreamGroupId}" 为订阅专属分组，不支持作为本地计费分组`), { status: 400 });
    }
    if (upstreamGroup.autoRouting || upstreamGroupId === "auto") {
      throw Object.assign(new Error(`上游分组 "${upstreamGroupId}" 为自动路由分组，不支持作为固定计费分组`), { status: 400 });
    }

    const targetModels = getCatalogGroupModelIds(normalizedTargetCatalog, upstreamGroupId);
    const targetModelSet = new Set(targetModels);

    for (const other of allBillingGroups) {
      const otherId = other.id.toLowerCase();
      if (otherId === groupId) continue;
      const otherChannelId = other.sourceChannelId?.toLowerCase() ?? null;
      const otherUpstreamGroupId = other.upstreamGroupId?.trim() ?? null;
      if (!otherChannelId || !otherUpstreamGroupId) continue;

      if (otherChannelId === sourceChannelId && otherUpstreamGroupId === upstreamGroupId) {
        throw Object.assign(
          new Error(`分组「${other.label}」已绑定该渠道的上游分组 "${upstreamGroupId}"，禁止抢占或重复绑定`),
          { status: 409, code: "billing_group_conflict" },
        );
      }

      const otherCatRow = catalogMap.get(otherChannelId);
      if (!otherCatRow?.catalog) continue;
      const otherCatalog = normalizeFullCatalog(otherCatRow.catalog);
      const otherModels = getCatalogGroupModelIds(otherCatalog, otherUpstreamGroupId);
      const sharedModels = otherModels.filter(m => targetModelSet.has(m));
      if (sharedModels.length > 0) {
        const preview = sharedModels.length <= 3
          ? sharedModels.join("、")
          : `${sharedModels.slice(0, 3).join("、")} 等 ${sharedModels.length} 个模型`;
        throw Object.assign(
          new Error(`与分组「${other.label}」存在重叠模型（${preview}），每个模型只能归属唯一分组`),
          { status: 409, code: "billing_group_model_conflict" },
        );
      }
    }

    const sourceChanged =
      !existing ||
      existing.sourceChannelId?.toLowerCase() !== sourceChannelId ||
      existing.upstreamGroupId?.trim() !== upstreamGroupId;
    const hasValidKey =
      !sourceChanged &&
      Boolean(existing?.sealedApiKey) &&
      existing?.credentialRevision !== null &&
      String(existing.credentialRevision) === String(targetCatalogRow.sourceRevision) &&
      (existing?.syncStatus === "synced" || existing?.syncStatus === "stale");

    if (existing) {
      if (sourceChanged) {
        // 仅换绑（映射变更）递增 bindingRevision，立即清除旧组凭据与租约，防止 A -> B -> A 迟到结果回写。
        await tx`
          UPDATE "billingGroups"
          SET "label" = ${input.label},
              "ratio" = ${ratio},
              "sourceChannelId" = ${sourceChannelId}::uuid,
              "upstreamGroupId" = ${upstreamGroupId},
              "sealedApiKey" = NULL,
              "credentialRevision" = NULL,
              "bindingRevision" = "bindingRevision" + 1,
              "syncStatus" = 'idle',
              "syncError" = '正在签发分组访问密钥',
              "conflictModelIds" = '[]'::jsonb,
              "lockToken" = NULL,
              "lockUntil" = NULL,
              "updatedAt" = now()
          WHERE "id" = ${groupId}::uuid
        `;
      } else if (!hasValidKey) {
        // 映射未变但密钥缺失或失效重试：不递增 bindingRevision。
        await tx`
          UPDATE "billingGroups"
          SET "label" = ${input.label},
              "ratio" = ${ratio},
              "sealedApiKey" = NULL,
              "credentialRevision" = NULL,
              "syncStatus" = 'idle',
              "syncError" = '正在签发分组访问密钥',
              "conflictModelIds" = '[]'::jsonb,
              "lockToken" = NULL,
              "lockUntil" = NULL,
              "updatedAt" = now()
          WHERE "id" = ${groupId}::uuid
        `;
      } else {
        // 普通改名或改倍率：保留现有密钥与 bindingRevision。
        await tx`
          UPDATE "billingGroups"
          SET "label" = ${input.label},
              "ratio" = ${ratio},
              "updatedAt" = now()
          WHERE "id" = ${groupId}::uuid
        `;
      }
    } else {
      await tx`
        INSERT INTO "billingGroups" (
          "id", "label", "ratio", "sourceChannelId", "upstreamGroupId",
          "sealedApiKey", "credentialRevision", "bindingRevision",
          "syncStatus", "syncError", "conflictModelIds"
        ) VALUES (
          ${groupId}::uuid, ${input.label}, ${ratio}, ${sourceChannelId}::uuid, ${upstreamGroupId},
          NULL, NULL, 1, 'idle', '正在签发分组访问密钥', '[]'::jsonb
        )
      `;
    }

    await recomputeModelBillingGroupsInTx(tx);

    await writeAudit(tx, {
      actorId,
      targetType: "billingGroup",
      targetId: groupId,
      beforeSummary: existing
        ? {
            label: existing.label,
            ratio: existing.ratio === null ? null : Number(existing.ratio),
            sourceChannelId: existing.sourceChannelId,
            upstreamGroupId: existing.upstreamGroupId,
            bindingRevision: existing.bindingRevision,
          }
        : null,
      afterSummary: {
        label: input.label,
        ratio,
        sourceChannelId,
        channelName: targetChannel.name,
        upstreamGroupId,
      },
      ip,
    });

    if (!hasValidKey) {
      requestGroupKeyProvision?.({
        groupId,
        sampleModelId: targetModels[0] ?? "",
      });
    }

    const currentItem = await readGroupItem(tx, groupId);
    return currentItem ?? {
      id: groupId,
      label: input.label,
      ratio,
      sourceChannelId,
      channelName: targetChannel.name,
      upstreamGroupId,
      modelCount: targetModels.length,
      syncStatus: (hasValidKey ? (targetCatalogRow.syncStatus === "stale" ? "stale" : "synced") : "idle") as BillingGroupSyncStatus,
      syncError: hasValidKey ? null : "正在签发分组访问密钥",
      conflictModelIds: [] as string[],
      createdAt: new Date().toISOString(),
      updatedAt: new Date().toISOString(),
    };
  }

  return {
    readGroupItem: (groupId: string) => readGroupItem(sql, groupId),
    saveGroups,
  };
}

export type AdminGroups = ReturnType<typeof createAdminGroups>;
