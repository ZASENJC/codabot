// 渠道目录持久快照同步（fullCatalog）：拉取、版本租约防重叠、按 30 分钟节奏重试（含 sourceInvalid，仅成功授权恢复）。
import { randomUUID } from "node:crypto";
import { createNewApiIdentityProvider } from "@coda/identity/newApi";
import type { SiteCatalogReadOptions, SiteModelCatalog } from "@coda/identity/types";
import type { SsoDatabase } from "@/utils/sso/database";
import { assertHttpsOrLoopbackOrigin, createSafeOutboundFetch } from "@/utils/sso/database";
import type { SsoAuthenticatedSession } from "@/utils/sso/identity";
import type { AdminContext } from "@/utils/sso/adminContext";
import {
  normalizeFullCatalog,
  recomputeModelBillingGroupsInTx,
  type ChannelCatalogSyncStatus,
} from "@/utils/sso/adminCatalog";
import { verifyAdminActor, writeAudit } from "@/utils/sso/adminActor";
import { catalogSyncIntervalMs, lockAdminWrite, logSyncFailure, syncLeaseMs } from "@/utils/sso/adminSyncShared";

export interface AdminCatalogSyncDeps {
  // 目录成功落库后，若该渠道是默认定价来源则在同一事务内重算基础价格。
  syncPricesFromChannelCatalogInTx: (
    tx: SsoDatabase["sql"],
    options?: { actorId?: string | null; ip?: string; expectedPricingSourceRevision?: string },
  ) => Promise<void>;
  // 目录成功认证后，为该渠道下待签发的分组补发持久密钥（内部已按分组隔离失败）。
  provisionPendingGroupKeysForChannel: (channelId: string) => Promise<void>;
}

export function createAdminCatalogSync(ctx: AdminContext, deps: AdminCatalogSyncDeps) {
  const { database, sql } = ctx;

  // 拉取并持久化单个渠道的全量目录（fullCatalog: true），使用源版本 + 租约防止过期写与重叠抢占。
  async function syncChannelCatalog(
    rawChannelId: string,
    options?: {
      force?: boolean;
      throwOnBusy?: boolean;
      actorId?: string | null;
      session?: SsoAuthenticatedSession;
      ip?: string;
    },
  ) {
    const channelId = rawChannelId.toLowerCase();
    const force = options?.force === true;
    const throwOnBusy = options?.throwOnBusy === true;

    const claim = await sql.begin(async tx => {
      await lockAdminWrite(tx);
      if (options?.session) {
        await verifyAdminActor(tx, options.session, false);
      }
      const chRows = await tx`
        SELECT "id", "name", "baseUrl", "sealedAccessToken", "enabled"
        FROM "channels"
        WHERE "id" = ${channelId}::uuid
        FOR SHARE
      ` as {
        id: string;
        name: string;
        baseUrl: string;
        sealedAccessToken: string | null;
        enabled: boolean;
      }[];
      const ch = chRows[0];
      if (!ch) {
        if (force) throw Object.assign(new Error("上游渠道不存在"), { status: 404 });
        return { kind: "missing" as const };
      }

      await tx`
        INSERT INTO "channelCatalogs" ("channelId", "syncStatus")
        VALUES (${ch.id}::uuid, ${ch.enabled ? "idle" : "disabled"})
        ON CONFLICT ("channelId") DO NOTHING
      `;
      const catRows = await tx`
        SELECT "channelId", "catalog", "sourceRevision"::text AS "sourceRevision",
               "syncStatus", "lastAttemptAt", "lastSuccessAt", "lastError",
               "lockToken", "lockUntil"
        FROM "channelCatalogs"
        WHERE "channelId" = ${ch.id}::uuid
        FOR UPDATE
      ` as {
        channelId: string;
        catalog: SiteModelCatalog | null;
        sourceRevision: string;
        syncStatus: ChannelCatalogSyncStatus;
        lastAttemptAt: Date | null;
        lastSuccessAt: Date | null;
        lastError: string | null;
        lockToken: string | null;
        lockUntil: Date | null;
      }[];
      const cat = catRows[0]!;

      if (!ch.enabled) {
        if (cat.syncStatus !== "disabled" || cat.lockToken) {
          await tx`
            UPDATE "channelCatalogs"
            SET "syncStatus" = CASE WHEN "syncStatus" = 'sourceInvalid' THEN 'sourceInvalid' ELSE 'disabled' END,
                "lockToken" = NULL, "lockUntil" = NULL, "updatedAt" = now()
            WHERE "channelId" = ${ch.id}::uuid
          `;
        }
        if (force && throwOnBusy) {
          throw Object.assign(new Error("该渠道处于停用状态，请先启用渠道后再刷新目录"), { status: 400 });
        }
        return { kind: "disabled" as const };
      }

      if (!ch.sealedAccessToken) {
        await tx`
          UPDATE "channelCatalogs"
          SET "syncStatus" = 'sourceInvalid',
              "lastAttemptAt" = now(),
              "lastError" = '渠道未配置系统访问令牌',
              "lockToken" = NULL,
              "lockUntil" = NULL,
              "updatedAt" = now()
          WHERE "channelId" = ${ch.id}::uuid
        `;
        if (force && throwOnBusy) {
          throw Object.assign(new Error("该渠道未配置系统访问令牌"), { status: 400 });
        }
        return { kind: "invalid" as const };
      }

      const nowMs = Date.now();
      const leaseActive = Boolean(cat.lockToken && cat.lockUntil && cat.lockUntil.getTime() > nowMs);
      if (leaseActive) {
        if (throwOnBusy) {
          throw Object.assign(new Error("该渠道目录正在同步中，请稍后再试"), { status: 409 });
        }
        return { kind: "busy" as const };
      }

      if (!force) {
        const lastAttemptMs = cat.lastAttemptAt?.getTime() ?? 0;
        const dueByInterval = lastAttemptMs <= 0 || nowMs - lastAttemptMs >= catalogSyncIntervalMs;
        // sourceInvalid 表示授权已失效：不按“未就绪立即重试”，但仍随 30 分钟节奏再次尝试，
        // 仅当某次拉取成功认证后才恢复 synced，避免永久停轮询，也避免凭据失效后每分钟打上游。
        const needsImmediate =
          cat.syncStatus !== "sourceInvalid" &&
          (cat.syncStatus === "idle" || cat.catalog === null || cat.lastSuccessAt === null);
        if (!needsImmediate && !dueByInterval) {
          return { kind: "notDue" as const };
        }
      }

      const lockToken = randomUUID();
      const lockUntil = new Date(nowMs + syncLeaseMs);
      await tx`
        UPDATE "channelCatalogs"
        SET "lastAttemptAt" = now(),
            "lockToken" = ${lockToken}::uuid,
            "lockUntil" = ${lockUntil},
            "updatedAt" = now()
        WHERE "channelId" = ${ch.id}::uuid
          AND "sourceRevision" = ${cat.sourceRevision}::bigint
      `;
      return {
        kind: "claimed" as const,
        snapshot: {
          channelId: ch.id.toLowerCase(),
          channelName: ch.name,
          baseUrl: ch.baseUrl,
          sealedAccessToken: ch.sealedAccessToken,
          sourceRevision: String(cat.sourceRevision),
          lockToken,
        },
      };
    });

    if (claim.kind !== "claimed") {
      return claim;
    }

    let fetchedCatalog: SiteModelCatalog | null = null;
    let fetchError: string | null = null;
    let fetchErrorStatus: number | null = null;
    try {
      const baseOrigin = assertHttpsOrLoopbackOrigin(claim.snapshot.baseUrl, "渠道上游地址").origin;
      const accessToken = database.unseal<string>(
        claim.snapshot.sealedAccessToken,
        `channelAccess:${claim.snapshot.channelId}`,
      );
      const provider = createNewApiIdentityProvider({
        baseUrl: baseOrigin,
        fetchRequest: createSafeOutboundFetch([baseOrigin], 4 * 1024 * 1024),
      });
      if (!provider.readCatalog) {
        throw new Error("当前上游不支持访问令牌目录读取");
      }
      const rawCatalog = await provider.readCatalog(
        accessToken,
        { fullCatalog: true } as SiteCatalogReadOptions & { fullCatalog?: boolean },
      );
      fetchedCatalog = normalizeFullCatalog(rawCatalog);
    } catch (error) {
      fetchError = error instanceof Error && error.message ? error.message.slice(0, 256) : "读取上游渠道目录失败";
      const status = (error as { status?: unknown } | null | undefined)?.status;
      fetchErrorStatus = typeof status === "number" ? status : null;
    }

    let catalogSyncedOk = false;
    try {
      await sql.begin(async tx => {
        await lockAdminWrite(tx);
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
            const actorRole = actor?.role === "admin" || actor?.role === "root" ? actor.role : null;
            if (
              !actor ||
              actor.tenant !== "coda" ||
              actorRole === null ||
              actor.status !== "active" ||
              !actor.emailVerified ||
              !actor.totpEnabled
            ) {
              throw Object.assign(new Error("需要已启用 TOTP 且验证邮箱的活跃 Coda Bot 管理员权限"), { status: 403 });
            }
            verifiedActorId = actor.id.toLowerCase();
          }
        }

        // 严格按 pricingSyncState -> channels -> channelCatalogs 加锁。
        await tx`INSERT INTO "pricingSyncState" ("id") VALUES (1) ON CONFLICT ("id") DO NOTHING`;
        const psRows = await tx`
          SELECT "sourceChannelId" FROM "pricingSyncState" WHERE "id" = 1 FOR UPDATE
        ` as { sourceChannelId: string | null }[];

        const chRows = await tx`
          SELECT "id", "baseUrl", "sealedAccessToken", "enabled"
          FROM "channels"
          WHERE "id" = ${claim.snapshot.channelId}::uuid
          FOR UPDATE
        ` as {
          id: string;
          baseUrl: string;
          sealedAccessToken: string | null;
          enabled: boolean;
        }[];

        const catRows = await tx`
          SELECT "catalog", "sourceRevision"::text AS "sourceRevision",
                 "syncStatus", "lastSuccessAt", "lockToken"
          FROM "channelCatalogs"
          WHERE "channelId" = ${claim.snapshot.channelId}::uuid
          FOR UPDATE
        ` as {
          catalog: SiteModelCatalog | null;
          sourceRevision: string;
          syncStatus: ChannelCatalogSyncStatus;
          lastSuccessAt: Date | null;
          lockToken: string | null;
        }[];

        const curCh = chRows[0];
        const curCat = catRows[0];
        if (!curCat) return;

        const snapshotMatches =
          Boolean(curCh?.enabled) &&
          curCh?.baseUrl === claim.snapshot.baseUrl &&
          curCh?.sealedAccessToken === claim.snapshot.sealedAccessToken &&
          String(curCat.sourceRevision) === claim.snapshot.sourceRevision &&
          curCat.lockToken?.toLowerCase() === claim.snapshot.lockToken.toLowerCase();

        if (!snapshotMatches) {
          if (
            String(curCat.sourceRevision) === claim.snapshot.sourceRevision &&
            curCat.lockToken?.toLowerCase() === claim.snapshot.lockToken.toLowerCase()
          ) {
            await tx`
              UPDATE "channelCatalogs"
              SET "lockToken" = NULL, "lockUntil" = NULL, "updatedAt" = now()
              WHERE "channelId" = ${claim.snapshot.channelId}::uuid
                AND "sourceRevision" = ${claim.snapshot.sourceRevision}::bigint
                AND "lockToken" = ${claim.snapshot.lockToken}::uuid
            `;
          }
          return;
        }

        let finalCatalogSyncStatus: ChannelCatalogSyncStatus = "synced";
        if (fetchError !== null || !fetchedCatalog) {
          const errMsg = fetchError ?? "上游未返回有效目录数据";
          const sourceInvalid =
            fetchErrorStatus === 401 ||
            fetchErrorStatus === 403 ||
            curCat.syncStatus === "sourceInvalid";
          // 仅当同一凭据版本曾处于 synced/stale 且存有成功快照时允许降级为 stale；sourceInvalid 严禁因网络错误回退为 stale。
          const canFallbackToStale = Boolean(
            !sourceInvalid &&
            curCat.catalog !== null &&
            curCat.lastSuccessAt !== null &&
            (curCat.syncStatus === "synced" || curCat.syncStatus === "stale"),
          );
          finalCatalogSyncStatus = sourceInvalid
            ? "sourceInvalid"
            : (canFallbackToStale ? "stale" : "error");

          await tx`
            UPDATE "channelCatalogs"
            SET "syncStatus" = ${finalCatalogSyncStatus},
                "lastError" = ${errMsg},
                "lockToken" = NULL,
                "lockUntil" = NULL,
                "updatedAt" = now()
            WHERE "channelId" = ${claim.snapshot.channelId}::uuid
              AND "sourceRevision" = ${claim.snapshot.sourceRevision}::bigint
              AND "lockToken" = ${claim.snapshot.lockToken}::uuid
          `;
        } else {
          catalogSyncedOk = true;
          finalCatalogSyncStatus = "synced";
          await tx`
            UPDATE "channels"
            SET "models" = ${fetchedCatalog.availableModelIds}::jsonb,
                "updatedAt" = now()
            WHERE "id" = ${claim.snapshot.channelId}::uuid
          `;
          await tx`
            UPDATE "channelCatalogs"
            SET "catalog" = ${fetchedCatalog}::jsonb,
                "syncStatus" = 'synced',
                "lastSuccessAt" = now(),
                "lastError" = NULL,
                "lockToken" = NULL,
                "lockUntil" = NULL,
                "updatedAt" = now()
            WHERE "channelId" = ${claim.snapshot.channelId}::uuid
              AND "sourceRevision" = ${claim.snapshot.sourceRevision}::bigint
              AND "lockToken" = ${claim.snapshot.lockToken}::uuid
          `;
          // 若渠道此前处于 sourceInvalid，本次目录成功认证后允许关联分组从 sourceInvalid 回到待签发或正常态。
          await tx`
            UPDATE "billingGroups"
            SET "syncStatus" = CASE
                  WHEN "sealedApiKey" IS NOT NULL AND "credentialRevision" = ${claim.snapshot.sourceRevision}::bigint THEN 'synced'
                  ELSE 'idle'
                END,
                "syncError" = CASE
                  WHEN "sealedApiKey" IS NOT NULL AND "credentialRevision" = ${claim.snapshot.sourceRevision}::bigint THEN NULL
                  ELSE '等待签发分组访问密钥'
                END,
                "updatedAt" = now()
            WHERE "sourceChannelId" = ${claim.snapshot.channelId}::uuid
              AND "syncStatus" = 'sourceInvalid'
          `;
        }

        const isPricingSource = psRows[0]?.sourceChannelId?.toLowerCase() === claim.snapshot.channelId;

        if (isPricingSource) {
          await deps.syncPricesFromChannelCatalogInTx(tx, {
            actorId: verifiedActorId,
            ip: options?.ip,
          });
        } else {
          await recomputeModelBillingGroupsInTx(tx);
        }

        if (verifiedActorId) {
          await writeAudit(tx, {
            actorId: verifiedActorId,
            targetType: "channelCatalog",
            targetId: claim.snapshot.channelId,
            beforeSummary: { sourceRevision: claim.snapshot.sourceRevision },
            afterSummary: {
              sourceRevision: claim.snapshot.sourceRevision,
              syncStatus: finalCatalogSyncStatus,
              modelCount: fetchedCatalog?.availableModelIds.length ?? 0,
              groupCount: fetchedCatalog?.groups.length ?? 0,
              lastError: fetchError,
            },
            ip: options?.ip ?? "unknown",
          });
        }
      });
    } catch (writeError) {
      logSyncFailure(`渠道目录写回失败 channel=${claim.snapshot.channelId}`, writeError);
      try {
        await sql.begin(async tx => {
          await lockAdminWrite(tx);
          await tx`
            UPDATE "channelCatalogs"
            SET "lockToken" = NULL, "lockUntil" = NULL, "updatedAt" = now()
            WHERE "channelId" = ${claim.snapshot.channelId}::uuid
              AND "sourceRevision" = ${claim.snapshot.sourceRevision}::bigint
              AND "lockToken" = ${claim.snapshot.lockToken}::uuid
          `;
        });
      } catch (releaseError) {
        logSyncFailure(`渠道目录租约释放失败 channel=${claim.snapshot.channelId}`, releaseError);
      }
      throw writeError;
    }

    if (catalogSyncedOk) {
      await deps.provisionPendingGroupKeysForChannel(claim.snapshot.channelId);
    }

    return { kind: "completed" as const };
  }

  return { syncChannelCatalog };
}
