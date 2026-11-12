import { randomUUID } from "node:crypto";
import type { SiteModelCatalog } from "@coda/identity/types";
import { billingGroupDeleteSchema, billingGroupSaveSchema } from "@/utils/sso/adminSchemas";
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
// 除分组名称不能重复（不区分大小写，重复返回 409）外不限制模型重叠，同一模型可由多个分组提供、各走自己的上游与倍率。
// 仅换绑递增 bindingRevision，源变更立即清除旧组凭据并在事务外通过 CAS 签发持久分组密钥。
export function createAdminGroups(ctx: AdminContext, pricingSync: AdminPricingSync) {
  const { sql } = ctx;

  async function readGroupItem(sqlOrTx: SsoDatabase["sql"], rawGroupId: string) {
    const groupId = rawGroupId.toLowerCase();
    const rows = await sqlOrTx`
      SELECT bg."id", bg."label", bg."ratio", bg."discountBps", bg."sourceChannelId",
             c."name" AS "channelName", bg."upstreamGroupId",
             bg."bindingRevision"::text AS "bindingRevision",
             bg."syncStatus", bg."syncError",
             bg."createdAt", bg."updatedAt",
             cc."catalog",
             (SELECT COUNT(*)::int FROM "modelBillingGroups" mbg WHERE mbg."billingGroupId" = bg."id") AS "assignedModelCount"
      FROM "billingGroups" bg
      LEFT JOIN "channels" c ON c."id" = bg."sourceChannelId"
      LEFT JOIN "channelCatalogs" cc ON cc."channelId" = bg."sourceChannelId"
      WHERE bg."id" = ${groupId}::uuid
    ` as {
      id: string;
      label: string;
      ratio: number | null;
      discountBps: number;
      sourceChannelId: string | null;
      channelName: string | null;
      upstreamGroupId: string | null;
      bindingRevision: string;
      syncStatus: BillingGroupSyncStatus;
      syncError: string | null;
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
    return {
      id: row.id.toLowerCase(),
      label: row.label,
      ratio: row.ratio === null ? null : Number(row.ratio),
      discountBps: Number(row.discountBps),
      sourceChannelId: row.sourceChannelId ? row.sourceChannelId.toLowerCase() : null,
      channelName: row.channelName ?? null,
      upstreamGroupId: row.upstreamGroupId ?? null,
      modelCount: assignedCount > 0 ? assignedCount : catalogCount,
      syncStatus: row.syncStatus,
      syncError: row.syncError ?? null,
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
      SELECT "id", "label", "ratio", "discountBps", "sourceChannelId", "upstreamGroupId",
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
      discountBps: number;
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
    const discountBps = input.discountBps ?? (existing ? Number(existing.discountBps) : 10000);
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

    // 全部分组已在上方 FOR UPDATE 锁定，名称查重与写入处于同一事务，不会并发写出同名分组。
    const labelKey = input.label.toLowerCase();
    const sameLabel = allBillingGroups.find(g => g.id.toLowerCase() !== groupId && g.label.trim().toLowerCase() === labelKey);
    if (sameLabel) {
      throw Object.assign(new Error(`分组名称「${sameLabel.label}」已存在，请换一个名称`), { status: 409, code: "billing_group_label_conflict" });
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
              "discountBps" = ${discountBps},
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
              "discountBps" = ${discountBps},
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
        // 普通改名、改倍率或折扣：保留现有密钥与 bindingRevision。
        await tx`
          UPDATE "billingGroups"
          SET "label" = ${input.label},
              "ratio" = ${ratio},
              "discountBps" = ${discountBps},
              "updatedAt" = now()
          WHERE "id" = ${groupId}::uuid
        `;
      }
    } else {
      await tx`
        INSERT INTO "billingGroups" (
          "id", "label", "ratio", "discountBps", "sourceChannelId", "upstreamGroupId",
          "sealedApiKey", "credentialRevision", "bindingRevision",
          "syncStatus", "syncError", "conflictModelIds"
        ) VALUES (
          ${groupId}::uuid, ${input.label}, ${ratio}, ${discountBps}, ${sourceChannelId}::uuid, ${upstreamGroupId},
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
            discountBps: Number(existing.discountBps),
            sourceChannelId: existing.sourceChannelId,
            upstreamGroupId: existing.upstreamGroupId,
            bindingRevision: existing.bindingRevision,
          }
        : null,
      afterSummary: {
        label: input.label,
        ratio,
        discountBps,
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
      discountBps,
      sourceChannelId,
      channelName: targetChannel.name,
      upstreamGroupId,
      modelCount: targetModels.length,
      syncStatus: (hasValidKey ? (targetCatalogRow.syncStatus === "stale" ? "stale" : "synced") : "idle") as BillingGroupSyncStatus,
      syncError: hasValidKey ? null : "正在签发分组访问密钥",
      createdAt: new Date().toISOString(),
      updatedAt: new Date().toISOString(),
    };
  }

  // 删除分组：先按网关同序锁住全部渠道、目录与分组行，再删行（modelBillingGroups 级联删除、modelPrices 主分组置空），
  // 随后重算归属；以该分组为主分组的模型主分组保持为空，裸模型 ID 失效，用户须改选该模型的其他分组条目。
  // 未派发的预扣在网关核对路由时拒绝并释放；已派发请求与异步任务按快照及任务内凭据结算，不受影响。
  // ACT: 上游站点为该分组签发的 sk- 密钥不删除（与换绑一致），需要时到上游控制台手动清理。
  async function deleteGroup(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
    const { id: groupId } = billingGroupDeleteSchema.parse(rawInput);
    if (pricingSync.isGroupKeySyncing(groupId)) {
      throw Object.assign(new Error("该分组正在同步上游访问密钥，请稍后再试"), { status: 409 });
    }

    await tx`SELECT "id" FROM "channels" ORDER BY "id" ASC FOR SHARE`;
    await tx`SELECT "channelId" FROM "channelCatalogs" ORDER BY "channelId" ASC FOR SHARE`;
    const groupRows = await tx`
      SELECT "id", "label", "ratio", "discountBps", "sourceChannelId", "upstreamGroupId",
             "bindingRevision"::text AS "bindingRevision", "lockToken", "lockUntil"
      FROM "billingGroups"
      ORDER BY "id" ASC
      FOR UPDATE
    ` as {
      id: string;
      label: string;
      ratio: number | null;
      discountBps: number;
      sourceChannelId: string | null;
      upstreamGroupId: string | null;
      bindingRevision: string;
      lockToken: string | null;
      lockUntil: Date | null;
    }[];
    const existing = groupRows.find(g => g.id.toLowerCase() === groupId);
    if (!existing) {
      throw Object.assign(new Error("分组不存在或已被删除"), { status: 404 });
    }
    if (existing.lockToken && existing.lockUntil && existing.lockUntil.getTime() > Date.now()) {
      throw Object.assign(new Error("该分组正在同步上游访问密钥，请稍后再试"), { status: 409 });
    }

    // 外键置空前先持久标记，重算据此不再为这些模型补主分组（m038）。
    await tx`UPDATE "modelPrices" SET "primaryGroupRetired" = true, "updatedAt" = now() WHERE "billingGroupId" = ${groupId}::uuid`;
    await tx`DELETE FROM "billingGroups" WHERE "id" = ${groupId}::uuid`;
    await recomputeModelBillingGroupsInTx(tx);
    await writeAudit(tx, {
      actorId,
      targetType: "billingGroup",
      targetId: groupId,
      beforeSummary: {
        label: existing.label,
        ratio: existing.ratio === null ? null : Number(existing.ratio),
        discountBps: Number(existing.discountBps),
        sourceChannelId: existing.sourceChannelId,
        upstreamGroupId: existing.upstreamGroupId,
        bindingRevision: existing.bindingRevision,
      },
      afterSummary: null,
      ip,
    });
    return { id: groupId, deleted: true };
  }

  return {
    readGroupItem: (groupId: string) => readGroupItem(sql, groupId),
    saveGroups,
    deleteGroup,
  };
}

export type AdminGroups = ReturnType<typeof createAdminGroups>;
