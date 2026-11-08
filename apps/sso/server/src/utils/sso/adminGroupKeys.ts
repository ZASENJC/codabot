// 独立计费分组持久密钥签发与待签发分组轮询。
// 在事务外调用上游 /api/token 签发或复用固定分组持久 sk- 密钥，完成后通过 CAS（核验 bindingRevision + channel sourceRevision + lockToken）写入 billingGroups。
import { randomUUID } from "node:crypto";
import { createNewApiIdentityProvider } from "@coda/identity/newApi";
import type { SiteModelCatalog } from "@coda/identity/types";
import type { SsoDatabase } from "@/utils/sso/database";
import { assertHttpsOrLoopbackOrigin, createSafeOutboundFetch } from "@/utils/sso/database";
import { billingGroupKeyAad, buildBillingGroupPersistentName } from "@/utils/sso/adminSchemas";
import type { AdminContext } from "@/utils/sso/adminContext";
import {
  getCatalogGroupModelIds,
  normalizeFullCatalog,
  recomputeModelBillingGroupsInTx,
  type BillingGroupSyncStatus,
  type ChannelCatalogSyncStatus,
} from "@/utils/sso/adminCatalog";
import { lockAdminWrite, logSyncFailure, syncLeaseMs } from "@/utils/sso/adminSyncShared";

export function createAdminGroupKeys(ctx: AdminContext) {
  const { database, sites, sql } = ctx;
  const inFlightGroupKeySyncs = new Set<string>();

  function isGroupKeySyncing(groupId: string): boolean {
    return inFlightGroupKeySyncs.has(groupId.toLowerCase());
  }

  async function provisionBillingGroupKey(
    rawGroupId: string,
    options?: {
      sampleModelId?: string;
      throwOnBusy?: boolean;
    },
  ) {
    const groupId = rawGroupId.toLowerCase();
    const throwOnBusy = options?.throwOnBusy === true;
    if (inFlightGroupKeySyncs.has(groupId)) {
      if (throwOnBusy) {
        throw Object.assign(new Error("该分组正在同步上游访问密钥，请稍后再试"), { status: 409 });
      }
      return;
    }
    inFlightGroupKeySyncs.add(groupId);
    try {
      const claim = await sql.begin(async tx => {
        await lockAdminWrite(tx);
        await tx`SELECT "id" FROM "channels" ORDER BY "id" ASC FOR SHARE`;
        await tx`SELECT "channelId" FROM "channelCatalogs" ORDER BY "channelId" ASC FOR SHARE`;
        const bgRows = await tx`
          SELECT "id", "sourceChannelId", "upstreamGroupId", "ratio",
                 "bindingRevision"::text AS "bindingRevision",
                 "syncStatus", "lockToken", "lockUntil"
          FROM "billingGroups"
          WHERE "id" = ${groupId}::uuid
          FOR UPDATE
        ` as {
          id: string;
          sourceChannelId: string | null;
          upstreamGroupId: string | null;
          ratio: number | null;
          bindingRevision: string;
          syncStatus: BillingGroupSyncStatus;
          lockToken: string | null;
          lockUntil: Date | null;
        }[];
        const bg = bgRows[0];
        if (!bg || !bg.sourceChannelId || !bg.upstreamGroupId) {
          return { kind: "notConfigured" as const };
        }
        const nowMs = Date.now();
        const leaseActive = Boolean(bg.lockToken && bg.lockUntil && bg.lockUntil.getTime() > nowMs);
        if (leaseActive) {
          if (throwOnBusy) {
            throw Object.assign(new Error("该分组正在同步上游访问密钥，请稍后再试"), { status: 409 });
          }
          return { kind: "busy" as const };
        }
        const sourceChannelId = bg.sourceChannelId.toLowerCase();
        const upstreamGroupId = bg.upstreamGroupId.trim();
        const chRows = await tx`
          SELECT "id", "baseUrl", "sealedAccessToken", "enabled"
          FROM "channels"
          WHERE "id" = ${sourceChannelId}::uuid
        ` as {
          id: string;
          baseUrl: string;
          sealedAccessToken: string | null;
          enabled: boolean;
        }[];
        const catRows = await tx`
          SELECT "catalog", "sourceRevision"::text AS "sourceRevision",
                 "syncStatus", "lastSuccessAt"
          FROM "channelCatalogs"
          WHERE "channelId" = ${sourceChannelId}::uuid
        ` as {
          catalog: SiteModelCatalog | null;
          sourceRevision: string;
          syncStatus: ChannelCatalogSyncStatus;
          lastSuccessAt: Date | null;
        }[];
        const ch = chRows[0];
        const cat = catRows[0];
        if (
          !ch ||
          !ch.enabled ||
          !ch.sealedAccessToken ||
          !cat ||
          !cat.catalog ||
          !cat.lastSuccessAt ||
          !["synced", "stale"].includes(cat.syncStatus)
        ) {
          return { kind: "notReady" as const };
        }

        const selectedGroup = normalizeFullCatalog(cat.catalog).groups.find(group => group.id === upstreamGroupId);
        const ratio = Number(bg.ratio);
        if (!Number.isFinite(ratio) || ratio <= 0 || ratio > 1000 || !selectedGroup
          || selectedGroup.subscriptionOnly || selectedGroup.autoRouting || upstreamGroupId === "auto") {
          return { kind: "notReady" as const };
        }

        const lockToken = randomUUID();
        const lockUntil = new Date(nowMs + syncLeaseMs);
        await tx`
          UPDATE "billingGroups"
          SET "lockToken" = ${lockToken}::uuid,
              "lockUntil" = ${lockUntil},
              "updatedAt" = now()
          WHERE "id" = ${groupId}::uuid
        `;
        return {
          kind: "claimed" as const,
          snapshot: {
            groupId,
            sourceChannelId,
            upstreamGroupId,
            bindingRevision: String(bg.bindingRevision),
            sourceRevision: String(cat.sourceRevision),
            lockToken,
            baseUrl: ch.baseUrl,
            sealedAccessToken: ch.sealedAccessToken,
            catalog: cat.catalog,
          },
        };
      });

      if (claim.kind !== "claimed") {
        return;
      }

      const normalizedCatalog = normalizeFullCatalog(claim.snapshot.catalog);
      const groupModels = getCatalogGroupModelIds(normalizedCatalog, claim.snapshot.upstreamGroupId);
      const sampleModelId = options?.sampleModelId || groupModels[0] || normalizedCatalog.availableModelIds[0] || "";
      const persistentName = buildBillingGroupPersistentName({
        ssoOrigin: sites.ssoOrigin,
        groupId: claim.snapshot.groupId,
        bindingRevision: claim.snapshot.bindingRevision,
        sourceChannelId: claim.snapshot.sourceChannelId,
        sourceRevision: claim.snapshot.sourceRevision,
        upstreamGroupId: claim.snapshot.upstreamGroupId,
      });

      let resolvedApiKey: string | null = null;
      let resolveError: string | null = null;
      let resolveErrorStatus: number | null = null;
      try {
        const baseOrigin = assertHttpsOrLoopbackOrigin(claim.snapshot.baseUrl, "分组渠道上游地址").origin;
        const accessToken = database.unseal<string>(
          claim.snapshot.sealedAccessToken,
          `channelAccess:${claim.snapshot.sourceChannelId}`,
        );
        const provider = createNewApiIdentityProvider({
          baseUrl: baseOrigin,
          fetchRequest: createSafeOutboundFetch([baseOrigin], 2 * 1024 * 1024),
        });
        if (!provider.resolveGroupApiKey) {
          throw new Error("当前上游不支持签发分组访问密钥");
        }
        resolvedApiKey = await provider.resolveGroupApiKey(
          { accessToken, expiresAt: Date.now() + 60 * 60 * 1000 },
          {
            group: claim.snapshot.upstreamGroupId,
            modelId: sampleModelId,
            persistent: true,
            persistentName,
          },
        );
      } catch (error) {
        resolveError = error instanceof Error && error.message ? error.message.slice(0, 256) : "签发分组访问密钥失败";
        const status = (error as { status?: unknown } | null | undefined)?.status;
        resolveErrorStatus = typeof status === "number" ? status : null;
      }

      try {
        await sql.begin(async tx => {
          await lockAdminWrite(tx);
          await tx`SELECT "id" FROM "channels" ORDER BY "id" ASC FOR SHARE`;
          await tx`SELECT "channelId" FROM "channelCatalogs" ORDER BY "channelId" ASC FOR SHARE`;
          const bgRows = await tx`
            SELECT "id", "sourceChannelId", "upstreamGroupId",
                   "bindingRevision"::text AS "bindingRevision", "lockToken"
            FROM "billingGroups"
            WHERE "id" = ${groupId}::uuid
            FOR UPDATE
          ` as {
            id: string;
            sourceChannelId: string | null;
            upstreamGroupId: string | null;
            bindingRevision: string;
            lockToken: string | null;
          }[];
          const curBg = bgRows[0];
          const chRows = await tx`
            SELECT "id", "baseUrl", "sealedAccessToken", "enabled"
            FROM "channels"
            WHERE "id" = ${claim.snapshot.sourceChannelId}::uuid
          ` as { id: string; baseUrl: string; sealedAccessToken: string | null; enabled: boolean }[];
          const catRows = await tx`
            SELECT "sourceRevision"::text AS "sourceRevision", "syncStatus", "lastSuccessAt"
            FROM "channelCatalogs"
            WHERE "channelId" = ${claim.snapshot.sourceChannelId}::uuid
          ` as { sourceRevision: string; syncStatus: ChannelCatalogSyncStatus; lastSuccessAt: Date | null }[];
          const curCh = chRows[0];
          const curCat = catRows[0];

          const casMatches =
            Boolean(curBg) &&
            curBg?.sourceChannelId?.toLowerCase() === claim.snapshot.sourceChannelId &&
            curBg?.upstreamGroupId?.trim() === claim.snapshot.upstreamGroupId &&
            String(curBg?.bindingRevision) === claim.snapshot.bindingRevision &&
            curBg?.lockToken?.toLowerCase() === claim.snapshot.lockToken.toLowerCase() &&
            Boolean(curCh?.enabled) &&
            curCh?.baseUrl === claim.snapshot.baseUrl &&
            curCh?.sealedAccessToken === claim.snapshot.sealedAccessToken &&
            Boolean(curCat) &&
            String(curCat?.sourceRevision) === claim.snapshot.sourceRevision &&
            curCat?.syncStatus !== "sourceInvalid";

          if (!casMatches) {
            if (
              curBg &&
              String(curBg.bindingRevision) === claim.snapshot.bindingRevision &&
              curBg.lockToken?.toLowerCase() === claim.snapshot.lockToken.toLowerCase()
            ) {
              await tx`
                UPDATE "billingGroups"
                SET "lockToken" = NULL, "lockUntil" = NULL, "updatedAt" = now()
                WHERE "id" = ${groupId}::uuid
                  AND "bindingRevision" = ${claim.snapshot.bindingRevision}::bigint
                  AND "lockToken" = ${claim.snapshot.lockToken}::uuid
              `;
            }
            return;
          }

          if (resolvedApiKey && !resolveError) {
            const aad = billingGroupKeyAad(groupId, claim.snapshot.sourceChannelId, claim.snapshot.upstreamGroupId);
            const sealedApiKey = database.seal(resolvedApiKey, aad);
            const nextStatus = curCat!.syncStatus === "stale" ? "stale" : "synced";
            await tx`
              UPDATE "billingGroups"
              SET "sealedApiKey" = ${sealedApiKey},
                  "credentialRevision" = ${claim.snapshot.sourceRevision}::bigint,
                  "syncStatus" = ${nextStatus},
                  "syncError" = NULL,
                  "lockToken" = NULL,
                  "lockUntil" = NULL,
                  "updatedAt" = now()
              WHERE "id" = ${groupId}::uuid
                AND "bindingRevision" = ${claim.snapshot.bindingRevision}::bigint
                AND "lockToken" = ${claim.snapshot.lockToken}::uuid
            `;
          } else {
            const sourceInvalid = resolveErrorStatus === 401 || resolveErrorStatus === 403;
            const nextStatus = sourceInvalid ? "sourceInvalid" : "error";
            const errMsg = resolveError ?? "签发分组访问密钥失败";
            await tx`
              UPDATE "billingGroups"
              SET "sealedApiKey" = NULL,
                  "credentialRevision" = NULL,
                  "syncStatus" = ${nextStatus},
                  "syncError" = ${errMsg},
                  "lockToken" = NULL,
                  "lockUntil" = NULL,
                  "updatedAt" = now()
              WHERE "id" = ${groupId}::uuid
                AND "bindingRevision" = ${claim.snapshot.bindingRevision}::bigint
                AND "lockToken" = ${claim.snapshot.lockToken}::uuid
            `;
            if (sourceInvalid) {
              await tx`
                UPDATE "channelCatalogs"
                SET "syncStatus" = 'sourceInvalid',
                    "lastError" = ${errMsg},
                    "updatedAt" = now()
                WHERE "channelId" = ${claim.snapshot.sourceChannelId}::uuid
                  AND "sourceRevision" = ${claim.snapshot.sourceRevision}::bigint
              `;
              await tx`
                UPDATE "pricingSyncState"
                SET "catalogSourceRevision" = NULL, "syncStatus" = 'sourceInvalid',
                    "lastError" = ${errMsg}, "updatedAt" = now()
                WHERE "id" = 1 AND "sourceChannelId" = ${claim.snapshot.sourceChannelId}::uuid
              `;
              await tx`
                UPDATE "modelPrices"
                SET "pricingSyncStatus" = 'missing', "pricingSyncReason" = ${errMsg}, "updatedAt" = now()
                WHERE "pricingSourceChannelId" = ${claim.snapshot.sourceChannelId}::uuid
                  AND "pricingSyncStatus" IN ('synced', 'stale')
              `;
            }
          }
          await recomputeModelBillingGroupsInTx(tx);
        });
      } catch (writeError) {
        logSyncFailure(`分组密钥写回失败 group=${groupId}`, writeError);
        try {
          await sql.begin(async tx => {
            await lockAdminWrite(tx);
            await tx`
              UPDATE "billingGroups"
              SET "lockToken" = NULL, "lockUntil" = NULL, "updatedAt" = now()
              WHERE "id" = ${groupId}::uuid
                AND "bindingRevision" = ${claim.snapshot.bindingRevision}::bigint
                AND "lockToken" = ${claim.snapshot.lockToken}::uuid
            `;
          });
        } catch (releaseError) {
          logSyncFailure(`分组密钥租约释放失败 group=${groupId}`, releaseError);
        }
        throw writeError;
      }
    } finally {
      inFlightGroupKeySyncs.delete(groupId);
    }
  }

  async function provisionPendingGroupKeysForChannel(rawChannelId: string) {
    const channelId = rawChannelId.toLowerCase();
    const pendingRows = await sql`
      SELECT bg."id"
      FROM "billingGroups" bg
      JOIN "channels" ch ON ch."id" = bg."sourceChannelId"
      JOIN "channelCatalogs" cat ON cat."channelId" = ch."id"
      WHERE bg."sourceChannelId" = ${channelId}::uuid
        AND bg."upstreamGroupId" IS NOT NULL
        AND ch."enabled" = true
        AND ch."sealedAccessToken" IS NOT NULL
        AND cat."lastSuccessAt" IS NOT NULL
        AND cat."syncStatus" IN ('synced', 'stale')
        AND bg."syncStatus" <> 'sourceInvalid'
        AND (
          bg."sealedApiKey" IS NULL
          OR bg."credentialRevision" IS NULL
          OR bg."credentialRevision" <> cat."sourceRevision"
          OR bg."syncStatus" IN ('idle', 'error')
        )
      ORDER BY bg."id" ASC
    ` as { id: string }[];
    for (const row of pendingRows) {
      try {
        await provisionBillingGroupKey(row.id, { throwOnBusy: false });
      } catch (error) {
        logSyncFailure(`分组密钥同步失败 group=${row.id}`, error);
      }
    }
  }

  return { isGroupKeySyncing, provisionBillingGroupKey, provisionPendingGroupKeysForChannel };
}
