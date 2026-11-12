import type { OidcTokenAudience, TenantId } from "@coda/identity/oidc";
import type { SiteModelCatalog } from "@coda/identity/types";
import { formatQuotaToPoints } from "@coda/billing";
import type { SsoAuthenticatedSession } from "@/utils/sso/identity";
import type { MailConfig } from "@/utils/sso/mail";
import { summarizeCaptchaConfig, type TurnstileConfig } from "@/utils/sso/turnstile";
import { capabilitySpecs, describeBillingExpr, paginationQuerySchema, sectionSchema, storedPreferredProtocol } from "@/utils/sso/adminSchemas";
import type { AdminContext } from "@/utils/sso/adminContext";
import {
  formatChannelCatalogView,
  getCatalogGroupModelIds,
  normalizeFullCatalog,
  readPricingSyncSummary,
  type BillingGroupSyncStatus,
} from "@/utils/sso/adminCatalog";
import { verifyAdminActor } from "@/utils/sso/adminActor";
import { readRelayRoute } from "@/utils/sso/relayRoute";
import { readSiteGroups } from "@/utils/sso/adminSiteGroups";
import { readAdminUsage } from "@/utils/sso/adminUsageView";
import { providerViewOf, readRechargeOptions, readStoredProviderConfig } from "@/utils/sso/payConfig";

// 管理后台各模块的只读查询。
export function createAdminRead(ctx: AdminContext) {
  const { database, payments, billing, sql } = ctx;

  async function read(
    session: SsoAuthenticatedSession,
    rawSection: string,
    rawQuery: Record<string, unknown> = {},
  ) {
    const sectionParsed = sectionSchema.safeParse(rawSection);
    if (!sectionParsed.success) {
      throw Object.assign(new Error("不支持的管理后台模块"), { status: 404 });
    }
    const section = sectionParsed.data;
    const query = paginationQuerySchema.parse(rawQuery);
    await verifyAdminActor(sql, session, false);

    switch (section) {
      case "users": {
        const rows = (query.tenant
          ? await sql`
              SELECT u."id", u."tenant", u."subject", u."email", u."emailVerified",
                     u."username", u."displayName", u."totpEnabled", u."sealedTotpSecret" IS NOT NULL AS "hasTotp", u."sealedPasskey" IS NOT NULL AS "hasPasskey", u."role", u."status",
                     COALESCE(w."balance", 0)::text AS "balance", u."createdAt", u."updatedAt"
              FROM "users" u
              LEFT JOIN "wallets" w ON w."userId" = u."id"
              WHERE u."tenant" = ${query.tenant}
              ORDER BY u."createdAt" DESC, u."id" ASC
              LIMIT ${query.limit} OFFSET ${query.offset}
            `
          : await sql`
              SELECT u."id", u."tenant", u."subject", u."email", u."emailVerified",
                     u."username", u."displayName", u."totpEnabled", u."sealedTotpSecret" IS NOT NULL AS "hasTotp", u."sealedPasskey" IS NOT NULL AS "hasPasskey", u."role", u."status",
                     COALESCE(w."balance", 0)::text AS "balance", u."createdAt", u."updatedAt"
              FROM "users" u
              LEFT JOIN "wallets" w ON w."userId" = u."id"
              ORDER BY u."createdAt" DESC, u."id" ASC
              LIMIT ${query.limit} OFFSET ${query.offset}
            `) as {
          id: string;
          tenant: TenantId;
          subject: string;
          email: string | null;
          emailVerified: boolean;
          username: string;
          displayName: string;
          totpEnabled: boolean;
          hasTotp: boolean;
          hasPasskey: boolean;
          role: "user" | "admin" | "root";
          status: "active" | "disabled";
          balance: string;
          createdAt: Date;
          updatedAt: Date;
        }[];
        return {
          items: rows.map(r => ({
            id: r.id,
            tenant: r.tenant,
            subject: r.subject,
            email: r.email,
            emailVerified: r.emailVerified,
            username: r.username,
            displayName: r.displayName,
            totpEnabled: r.totpEnabled,
            twoFactor: { totp: r.hasTotp, passkey: r.hasPasskey },
            role: r.role,
            status: r.status,
            balance: formatQuotaToPoints(r.balance),
            createdAt: r.createdAt.toISOString(),
            updatedAt: r.updatedAt.toISOString(),
          })),
          limit: query.limit,
          offset: query.offset,
        };
      }

      case "points": {
        const rows = await sql`
          SELECT "value" FROM "ssoConfig" WHERE "key" = 'points'
        ` as { value: { pointsPerYuan?: number | string; registerGift?: number | string; expiryDays?: number | null } }[];
        const val = rows[0]?.value ?? {};
        const rawExpiry = val.expiryDays;
        const expiryDays =
          typeof rawExpiry === "number" && Number.isInteger(rawExpiry) && rawExpiry >= 1 && rawExpiry <= 3650
            ? rawExpiry
            : null;
        return {
          pointsPerYuan: String(val.pointsPerYuan ?? 1),
          registerGift: String(val.registerGift ?? 0),
          expiryDays,
          expirySupported: true,
        };
      }

      case "packages": {
        const rows = await sql`
          SELECT "id", "name", "amountCents"::text AS "amountCents", "points"::text AS "points",
                 "bonusPoints"::text AS "bonusPoints", "enabled", "sortOrder", "createdAt", "updatedAt"
          FROM "rechargePackages"
          ORDER BY "sortOrder" ASC, "amountCents" ASC, "id" ASC
        ` as {
          id: string;
          name: string;
          amountCents: string;
          points: string;
          bonusPoints: string;
          enabled: boolean;
          sortOrder: number;
          createdAt: Date;
          updatedAt: Date;
        }[];
        return {
          items: rows.map(r => ({
            id: r.id,
            name: r.name,
            amountCents: String(r.amountCents),
            points: String(r.points),
            bonusPoints: String(r.bonusPoints),
            totalPoints: (BigInt(r.points) + BigInt(r.bonusPoints)).toString(),
            enabled: r.enabled,
            sortOrder: Number(r.sortOrder),
            createdAt: r.createdAt.toISOString(),
            updatedAt: r.updatedAt.toISOString(),
          })),
        };
      }

      case "groups": {
        const [rows, sourceRows] = await Promise.all([
          sql`
            SELECT bg."id", bg."label", bg."ratio", bg."discountBps",
                   bg."sourceChannelId", c."name" AS "channelName", bg."upstreamGroupId",
                   bg."syncStatus", bg."syncError",
                   bg."createdAt", bg."updatedAt",
                   cc."catalog",
                   (SELECT COUNT(*)::int FROM "modelBillingGroups" mbg WHERE mbg."billingGroupId" = bg."id") AS "assignedModelCount"
            FROM "billingGroups" bg
            LEFT JOIN "channels" c ON c."id" = bg."sourceChannelId"
            LEFT JOIN "channelCatalogs" cc ON cc."channelId" = bg."sourceChannelId"
            ORDER BY bg."label" ASC, bg."id" ASC
          ` as Promise<{
            id: string;
            label: string;
            ratio: number | null;
            discountBps: number;
            sourceChannelId: string | null;
            channelName: string | null;
            upstreamGroupId: string | null;
            syncStatus: BillingGroupSyncStatus;
            syncError: string | null;
            createdAt: Date;
            updatedAt: Date;
            catalog: SiteModelCatalog | null;
            assignedModelCount: number;
          }[]>,
          sql`
            SELECT "id", "name", "enabled" FROM "channels" ORDER BY "createdAt" ASC, "id" ASC
          ` as Promise<{ id: string; name: string; enabled: boolean }[]>,
        ]);
        return {
          items: rows.map(row => {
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
          }),
          channels: sourceRows.map(row => ({ id: row.id.toLowerCase(), name: row.name, enabled: row.enabled })),
        };
      }

      case "models": {
        const [rows, groupRows, pricingSync] = await Promise.all([
          sql`
            SELECT mp."modelId", mp."label", mp."mediaType", mp."billingMode",
                   mp."inputPointsPer1m"::text AS "inputPointsPer1m",
                   mp."outputPointsPer1m"::text AS "outputPointsPer1m",
                   mp."pointsPerCall"::text AS "pointsPerCall",
                   mp."pointsPerSecond"::text AS "pointsPerSecond",
                   mp."defaultMaxTokens", mp."enabled", mp."specs",
                   mp."pricingSourceChannelId",
                   mp."pricingPointsPerUsd"::text AS "pricingPointsPerUsd",
                   mp."pricingCategory", mp."pricingGroup", mp."billingGroupId", mp."billingGroupReason",
                   bg."label" AS "billingGroupLabel",
                   bg."ratio" AS "billingGroupRatio",
                   mp."pricingGroupRatio",
                   mp."pricingModelRatio", mp."pricingCompletionRatio", mp."pricingModelPrice",
                   mp."pricingInputPer1mText", mp."pricingOutputPer1mText", mp."pricingPerCallText", mp."pricingBillingExpr",
                   mp."pricingManualLocked",
                   mp."pricingSyncStatus", mp."pricingSyncReason", mp."pricingSyncedAt", mp."updatedAt",
                   COALESCE((
                     SELECT jsonb_agg(jsonb_build_object('id', g."id", 'label', g."label", 'ratio', g."ratio") ORDER BY g."createdAt", g."id")
                     FROM "modelBillingGroups" m
                     JOIN "billingGroups" g ON g."id" = m."billingGroupId"
                     WHERE m."modelId" = mp."modelId"
                   ), '[]'::jsonb) AS "billingGroups",
                   (
                     mp."enabled" = true
                     AND mp."pricingSyncStatus" IN ('synced', 'stale')
                     AND mp."pricingSyncedAt" IS NOT NULL
                     AND mp."billingMode" IN ('tokens', 'perCall')
                     AND mp."billingGroupId" IS NOT NULL
                     AND mp."billingGroupReason" IS NULL
                     AND pc."enabled" = true
                     AND pcc."lastSuccessAt" IS NOT NULL
                     AND pcc."syncStatus" IN ('synced', 'stale')
                     AND ps."catalogSourceRevision" IS NOT NULL
                     AND ps."catalogSourceRevision" = pcc."sourceRevision"
                     AND EXISTS (
                       SELECT 1
                       FROM "modelBillingGroups" mbg
                       JOIN "billingGroups" rbg ON rbg."id" = mbg."billingGroupId"
                       JOIN "channels" c ON c."id" = rbg."sourceChannelId"
                       JOIN "channelCatalogs" cc ON cc."channelId" = c."id"
                       WHERE mbg."modelId" = mp."modelId"
                         AND rbg."upstreamGroupId" IS NOT NULL
                         AND rbg."ratio" > 0 AND rbg."ratio" <= 1000
                         AND rbg."sealedApiKey" IS NOT NULL
                         AND rbg."syncStatus" IN ('synced', 'stale')
                         AND rbg."credentialRevision" IS NOT NULL
                         AND rbg."credentialRevision" = cc."sourceRevision"
                         AND c."enabled" = true
                         AND cc."lastSuccessAt" IS NOT NULL
                         AND cc."syncStatus" IN ('synced', 'stale')
                     )
                   ) AS "canRoute"
            FROM "modelPrices" mp
            JOIN "pricingSyncState" ps ON ps."id" = 1
            LEFT JOIN "channels" pc ON pc."id" = ps."sourceChannelId"
            LEFT JOIN "channelCatalogs" pcc ON pcc."channelId" = pc."id"
            LEFT JOIN "billingGroups" bg ON bg."id" = mp."billingGroupId"
            WHERE ps."sourceChannelId" IS NOT NULL
              AND mp."pricingSourceChannelId" = ps."sourceChannelId"
            ORDER BY mp."modelId" ASC
          ` as Promise<{
            modelId: string;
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
            billingGroupLabel: string | null;
            billingGroupRatio: number | null;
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
            updatedAt: Date;
            billingGroups: { id: string; label: string; ratio: number | null }[];
            canRoute: boolean;
          }[]>,
          sql`
            SELECT "id", "label", "ratio"
            FROM "billingGroups"
            ORDER BY "label" ASC, "id" ASC
          ` as Promise<{ id: string; label: string; ratio: number | null }[]>,
          readPricingSyncSummary(sql),
        ]);
        return {
          items: rows.map(r => {
            const canRoute = Boolean(r.canRoute);
            return {
              modelId: r.modelId,
              label: r.label,
              mediaType: r.mediaType,
              billingMode: r.billingMode === "perCall" ? ("perCall" as const) : ("tokens" as const),
              inputPointsPer1m: formatQuotaToPoints(r.inputPointsPer1m),
              outputPointsPer1m: formatQuotaToPoints(r.outputPointsPer1m),
              pointsPerCall: formatQuotaToPoints(r.pointsPerCall),
              defaultMaxTokens: Number(r.defaultMaxTokens),
              enabled: r.enabled,
              canRoute,
              hasEnabledChannel: canRoute,
              specs: capabilitySpecs(r.specs),
              preferredProtocol: r.mediaType === "text" ? storedPreferredProtocol(r.specs) ?? "auto" : "auto",
              supportedProtocols: r.mediaType === "text" && Array.isArray(r.specs?.supportedProtocols)
                ? (r.specs.supportedProtocols as unknown[]).filter(item => item === "openai-completions" || item === "openai-responses")
                : [],
              pricingSourceChannelId: r.pricingSourceChannelId ? r.pricingSourceChannelId.toLowerCase() : null,
              pricingPointsPerUsd: r.pricingPointsPerUsd ? String(r.pricingPointsPerUsd) : null,
              pricingCategory: r.pricingCategory ?? null,
              pricingGroup: r.pricingGroup ?? "base",
              billingGroupId: r.billingGroupId ? r.billingGroupId.toLowerCase() : null,
              billingGroupLabel: r.billingGroupLabel ?? null,
              billingGroupRatio: r.billingGroupRatio !== null && r.billingGroupRatio !== undefined ? Number(r.billingGroupRatio) : null,
              billingGroupReason: r.billingGroupReason ?? null,
              // 所属全部本地分组（首项为主分组），按分组筛选时任一命中即可。
              billingGroups: (Array.isArray(r.billingGroups) ? r.billingGroups : []).map(g => ({
                id: g.id.toLowerCase(),
                label: g.label,
                ratio: g.ratio === null || g.ratio === undefined ? null : Number(g.ratio),
              })),
              pricingGroupRatio: r.pricingGroupRatio !== null && r.pricingGroupRatio !== undefined ? Number(r.pricingGroupRatio) : 1,
              pricingModelRatio: r.pricingModelRatio !== null && r.pricingModelRatio !== undefined ? Number(r.pricingModelRatio) : null,
              pricingCompletionRatio: r.pricingCompletionRatio !== null && r.pricingCompletionRatio !== undefined ? Number(r.pricingCompletionRatio) : null,
              pricingModelPrice: r.pricingModelPrice !== null && r.pricingModelPrice !== undefined ? Number(r.pricingModelPrice) : null,
              pricingInputPer1mText: r.pricingInputPer1mText ?? null,
              pricingOutputPer1mText: r.pricingOutputPer1mText ?? null,
              pricingPerCallText: r.pricingPerCallText ?? null,
              pricingBillingExpr: r.pricingBillingExpr ?? null,
              pricingTokenRates: describeBillingExpr(r.pricingBillingExpr),
              pricingSyncStatus: r.pricingSyncStatus ?? "manual",
              pricingSyncReason: r.pricingSyncReason ?? null,
              pricingSyncedAt: r.pricingSyncedAt ? r.pricingSyncedAt.toISOString() : null,
              updatedAt: r.updatedAt.toISOString(),
            };
          }),
          groups: groupRows.map(g => ({
            id: g.id.toLowerCase(),
            label: g.label,
            ratio: g.ratio === null ? null : Number(g.ratio),
          })),
          pricingSync,
        };
      }

      case "channels": {
        const [rows, pricingSync] = await Promise.all([
          sql`
            SELECT c."id", c."name", c."baseUrl", c."sealedAccessToken", c."models",
                   c."downloadOrigins", c."enabled", c."createdAt", c."updatedAt",
                   cc."catalog", cc."syncStatus" AS "catalogSyncStatus",
                   cc."lastAttemptAt" AS "catalogLastAttemptAt",
                   cc."lastSuccessAt" AS "catalogLastSuccessAt",
                   cc."lastError" AS "catalogLastError"
            FROM "channels" c
            LEFT JOIN "channelCatalogs" cc ON cc."channelId" = c."id"
            ORDER BY c."createdAt" ASC, c."id" ASC
          ` as Promise<{
            id: string;
            name: string;
            baseUrl: string;
            sealedAccessToken: string | null;
            models: string[];
            downloadOrigins: string[];
            enabled: boolean;
            createdAt: Date;
            updatedAt: Date;
            catalog: SiteModelCatalog | null;
            catalogSyncStatus: string | null;
            catalogLastAttemptAt: Date | null;
            catalogLastSuccessAt: Date | null;
            catalogLastError: string | null;
          }[]>,
          readPricingSyncSummary(sql),
        ]);
        const pricingSourceId = pricingSync.sourceChannelId ? pricingSync.sourceChannelId.toLowerCase() : null;
        return {
          items: rows.map(r => {
            const channelId = r.id.toLowerCase();
            let accessTokenLast4 = "";
            if (r.sealedAccessToken) {
              try {
                const rawToken = database.unseal<string>(r.sealedAccessToken, `channelAccess:${channelId}`);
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
              id: channelId,
              name: r.name,
              baseUrl: r.baseUrl,
              accessTokenLast4,
              models,
              downloadOrigins: Array.isArray(r.downloadOrigins) ? r.downloadOrigins : [],
              enabled: r.enabled,
              isPricingSource: pricingSourceId === channelId,
              catalog,
              createdAt: r.createdAt.toISOString(),
              updatedAt: r.updatedAt.toISOString(),
            };
          }),
          pricingSync,
        };
      }

      case "siteGroups":
        return readSiteGroups(sql, query.tenant);

      case "deepseekPromo": {
        const configRows = await sql`
          SELECT "enabled", "startsAt", "endsAt", "codaEnabled", "codaModelIds", "codaDiscountBps",
                 "siteAEnabled", "siteAGroupId", "siteBEnabled", "siteBGroupId", "rebateBps", "updatedAt"
          FROM "deepseekPromoConfig"
          WHERE "id" = 1
        ` as {
          enabled: boolean;
          startsAt: Date;
          endsAt: Date;
          codaEnabled: boolean;
          codaModelIds: unknown;
          codaDiscountBps: number;
          siteAEnabled: boolean;
          siteAGroupId: string;
          siteBEnabled: boolean;
          siteBGroupId: string;
          rebateBps: number;
          updatedAt: Date;
        }[];
        const configRow = configRows[0];
        if (!configRow) throw Object.assign(new Error("DeepSeek 活动配置尚未初始化"), { status: 503 });
        type GroupRow = { tenant: "siteA" | "siteB"; groupId: string };
        const [modelRows, catalogGroupRows, siteGroupRows, usageGroupRows, statsRows, recentRows] = await Promise.all([
          sql`
            SELECT "modelId" FROM "modelPrices"
            WHERE "enabled" = true AND "mediaType" = 'text'
            ORDER BY "modelId" ASC
          ` as Promise<{ modelId: string }[]>,
          sql`
            SELECT DISTINCT groupItem->>'id' AS "groupId"
            FROM "channelCatalogs" cc
            CROSS JOIN LATERAL jsonb_array_elements(
              CASE WHEN jsonb_typeof(cc."catalog"->'groups') = 'array' THEN cc."catalog"->'groups' ELSE '[]'::jsonb END
            ) AS groupItem
          ` as Promise<{ groupId: string | null }[]>,
          sql`
            SELECT DISTINCT "tenant", "groupId"
            FROM "siteGroups"
            WHERE "tenant" IN ('siteA', 'siteB')
          ` as Promise<GroupRow[]>,
          sql`
            SELECT DISTINCT "tenant", "telemetry"->>'groupId' AS "groupId"
            FROM "usage"
            WHERE "tenant" IN ('siteA', 'siteB')
              AND "telemetry"->>'groupId' IS NOT NULL
              AND "telemetry"->>'groupId' <> ''
          ` as Promise<GroupRow[]>,
          sql`
            SELECT
              (SELECT COUNT(*)::int FROM "siteCodaLinks" WHERE "siteTenant" = 'siteA') AS "linkedSiteACount",
              (SELECT COUNT(*)::int FROM "siteCodaLinks" WHERE "siteTenant" = 'siteB') AS "linkedSiteBCount",
              (SELECT COUNT(*)::int FROM "siteRebates" WHERE "status" = 'credited') AS "creditedCount",
              (SELECT COUNT(*)::int FROM "siteRebates" WHERE "status" = 'skipped') AS "skippedCount",
              (SELECT COALESCE(SUM("rebateQuota"), 0)::text FROM "siteRebates" WHERE "status" = 'credited') AS "totalRebateQuota"
          ` as Promise<{
            linkedSiteACount: number;
            linkedSiteBCount: number;
            creditedCount: number;
            skippedCount: number;
            totalRebateQuota: string;
          }[]>,
          sql`
            SELECT sr."usageId", sr."siteTenant", l."siteUsername", u."email" AS "codaEmail",
                   u."username" AS "codaUsername", sr."modelId", sr."groupId",
                   sr."estimatedSiteQuota"::text AS "estimatedSiteQuota",
                   sr."rebateQuota"::text AS "rebateQuota", sr."status", sr."skipReason", sr."createdAt"
            FROM "siteRebates" sr
            JOIN "users" u ON u."id" = sr."codaUserId"
            LEFT JOIN "siteCodaLinks" l ON l."siteUserId" = sr."siteUserId"
            ORDER BY sr."createdAt" DESC, sr."usageId" DESC
            LIMIT 50
          ` as Promise<{
            usageId: string;
            siteTenant: "siteA" | "siteB";
            siteUsername: string | null;
            codaEmail: string | null;
            codaUsername: string;
            modelId: string;
            groupId: string;
            estimatedSiteQuota: string;
            rebateQuota: string;
            status: "credited" | "skipped";
            skipReason: string | null;
            createdAt: Date;
          }[]>,
        ]);
        const groupIdsFor = (tenant: "siteA" | "siteB", includeCatalog: boolean) => {
          const ids = [
            ...(includeCatalog ? catalogGroupRows.map(row => row.groupId) : []),
            ...siteGroupRows.filter(row => row.tenant === tenant).map(row => row.groupId),
            ...usageGroupRows.filter(row => row.tenant === tenant).map(row => row.groupId),
          ];
          return Array.from(new Set(ids.map(id => id?.trim()).filter((id): id is string => Boolean(id)))).sort();
        };
        const stats = statsRows[0];
        return {
          config: {
            enabled: configRow.enabled,
            startsAt: configRow.startsAt.toISOString(),
            endsAt: configRow.endsAt.toISOString(),
            codaEnabled: configRow.codaEnabled,
            codaModelIds: Array.isArray(configRow.codaModelIds)
              ? configRow.codaModelIds.filter((id): id is string => typeof id === "string" && id.trim().length > 0)
              : [],
            codaDiscountBps: Number(configRow.codaDiscountBps),
            siteAEnabled: configRow.siteAEnabled,
            siteAGroupId: configRow.siteAGroupId,
            siteBEnabled: configRow.siteBEnabled,
            siteBGroupId: configRow.siteBGroupId,
            rebateBps: Number(configRow.rebateBps),
            updatedAt: configRow.updatedAt.toISOString(),
          },
          knownModels: modelRows.map(row => row.modelId),
          knownSiteAGroups: groupIdsFor("siteA", true),
          knownSiteBGroups: groupIdsFor("siteB", false),
          stats: {
            linkedSiteACount: Number(stats?.linkedSiteACount ?? 0),
            linkedSiteBCount: Number(stats?.linkedSiteBCount ?? 0),
            creditedCount: Number(stats?.creditedCount ?? 0),
            skippedCount: Number(stats?.skippedCount ?? 0),
            totalRebatePoints: formatQuotaToPoints(stats?.totalRebateQuota ?? "0"),
          },
          recentRebates: recentRows.map(row => ({
            usageId: row.usageId,
            siteTenant: row.siteTenant,
            siteUsername: row.siteUsername ?? "",
            codaEmail: row.codaEmail,
            codaUsername: row.codaUsername,
            modelId: row.modelId,
            groupId: row.groupId,
            estimatedSitePoints: formatQuotaToPoints(row.estimatedSiteQuota),
            rebatePoints: formatQuotaToPoints(row.rebateQuota),
            status: row.status,
            skipReason: row.skipReason,
            createdAt: row.createdAt.toISOString(),
          })),
        };
      }

      case "mail": {
        const rows = await sql`
          SELECT "value" FROM "ssoConfig" WHERE "key" = 'mail'
        ` as { value: MailConfig }[];
        const cfg = rows[0]?.value;
        return cfg
          ? {
              configured: true,
              provider: cfg.provider,
              apiBaseUrl: cfg.apiBaseUrl,
              from: cfg.from,
              apiKeyLast4: cfg.apiKeyLast4,
            }
          : {
              configured: false,
              provider: "resend" as const,
              apiBaseUrl: "https://api.resend.com",
              from: "",
              apiKeyLast4: "",
            };
      }

      case "turnstile": {
        const rows = await sql`
          SELECT "value" FROM "ssoConfig" WHERE "key" = 'turnstile'
        ` as { value: TurnstileConfig }[];
        return summarizeCaptchaConfig(rows[0]?.value);
      }

      case "registration": {
        const rows = await sql`
          SELECT "value" FROM "ssoConfig" WHERE "key" = 'registration'
        ` as { value: { enabled?: boolean } }[];
        return {
          enabled: rows[0]?.value?.enabled !== false,
        };
      }

      case "relay": {
        const rows = await sql`SELECT "value" FROM "ssoConfig" WHERE "key" = 'relay'` as { value: { workerOrigin?: string } }[];
        return { ...(await readRelayRoute(sql)), workerOrigin: rows[0]?.value?.workerOrigin ?? "" };
      }

      case "payment":
        return { ...providerViewOf("ezpay", await readStoredProviderConfig(sql, "ezpay")), notifyUrl: payments.notifyUrls.ezpay };

      case "payAlipay":
        return { ...providerViewOf("alipay", await readStoredProviderConfig(sql, "alipay")), notifyUrl: payments.notifyUrls.alipay };

      case "payWechat":
        return { ...providerViewOf("wechatPay", await readStoredProviderConfig(sql, "wechatPay")), notifyUrl: payments.notifyUrls.wechatPay };

      case "payStripe":
        return { ...providerViewOf("stripe", await readStoredProviderConfig(sql, "stripe")), notifyUrl: payments.notifyUrls.stripe };

      case "rechargeOptions":
        return readRechargeOptions(sql);

      case "clients": {
        const rows = await sql`
          SELECT "clientId", "name", "clientType", "secretHash", "redirectUris",
                 "postLogoutRedirectUris", "allowedTenants", "allowedScopes",
                 "defaultAudience", "allowedAudiences", "requireConsent", "enabled",
                 "createdAt", "updatedAt"
          FROM "oidcClients"
          ORDER BY "clientId" ASC
        ` as {
          clientId: string;
          name: string;
          clientType: "confidential" | "public";
          secretHash: string | null;
          redirectUris: string[];
          postLogoutRedirectUris: string[];
          allowedTenants: TenantId[];
          allowedScopes: string[];
          defaultAudience: OidcTokenAudience;
          allowedAudiences: OidcTokenAudience[];
          requireConsent: boolean;
          enabled: boolean;
          createdAt: Date;
          updatedAt: Date;
        }[];
        return {
          items: rows.map(r => ({
            clientId: r.clientId,
            name: r.name,
            clientType: r.clientType,
            secretConfigured: Boolean(r.secretHash),
            redirectUris: r.redirectUris,
            postLogoutRedirectUris: r.postLogoutRedirectUris,
            allowedTenants: r.allowedTenants,
            allowedScopes: r.allowedScopes,
            defaultAudience: r.defaultAudience,
            allowedAudiences: r.allowedAudiences,
            requireConsent: r.requireConsent,
            enabled: r.enabled,
            createdAt: r.createdAt.toISOString(),
            updatedAt: r.updatedAt.toISOString(),
          })),
        };
      }

      case "orders": {
        const rows = (query.userId && query.state
          ? await sql`
              SELECT "id", "userId", "packageId", "amountCents"::text AS "amountCents",
                     "points"::text AS "points", "payType", "provider", "state", "channelTradeNo",
                     "gatewayOrigin", "pid", "expiresAt", "paidAt", "createdAt", "updatedAt"
              FROM "orders"
              WHERE "userId" = ${query.userId}::uuid AND "state" = ${query.state}
              ORDER BY "createdAt" DESC, "id" DESC
              LIMIT ${query.limit} OFFSET ${query.offset}
            `
          : query.userId
            ? await sql`
                SELECT "id", "userId", "packageId", "amountCents"::text AS "amountCents",
                       "points"::text AS "points", "payType", "provider", "state", "channelTradeNo",
                       "gatewayOrigin", "pid", "expiresAt", "paidAt", "createdAt", "updatedAt"
                FROM "orders"
                WHERE "userId" = ${query.userId}::uuid
                ORDER BY "createdAt" DESC, "id" DESC
                LIMIT ${query.limit} OFFSET ${query.offset}
              `
            : query.state
              ? await sql`
                  SELECT "id", "userId", "packageId", "amountCents"::text AS "amountCents",
                         "points"::text AS "points", "payType", "provider", "state", "channelTradeNo",
                         "gatewayOrigin", "pid", "expiresAt", "paidAt", "createdAt", "updatedAt"
                  FROM "orders"
                  WHERE "state" = ${query.state}
                  ORDER BY "createdAt" DESC, "id" DESC
                  LIMIT ${query.limit} OFFSET ${query.offset}
                `
              : await sql`
                  SELECT "id", "userId", "packageId", "amountCents"::text AS "amountCents",
                         "points"::text AS "points", "payType", "provider", "state", "channelTradeNo",
                         "gatewayOrigin", "pid", "expiresAt", "paidAt", "createdAt", "updatedAt"
                  FROM "orders"
                  ORDER BY "createdAt" DESC, "id" DESC
                  LIMIT ${query.limit} OFFSET ${query.offset}
                `) as {
          id: string;
          userId: string;
          packageId: string | null;
          amountCents: string;
          points: string;
          payType: string;
          provider: string;
          state: string;
          channelTradeNo: string | null;
          gatewayOrigin: string | null;
          pid: string | null;
          expiresAt: Date;
          paidAt: Date | null;
          createdAt: Date;
          updatedAt: Date;
        }[];
        return {
          items: rows.map(r => ({
            id: r.id,
            userId: r.userId,
            packageId: r.packageId,
            amountCents: String(r.amountCents),
            points: String(r.points),
            payType: r.payType,
            provider: r.provider,
            state: r.state,
            channelTradeNo: r.channelTradeNo,
            gatewayOrigin: r.gatewayOrigin,
            pid: r.pid,
            expiresAt: r.expiresAt.toISOString(),
            paidAt: r.paidAt ? r.paidAt.toISOString() : null,
            createdAt: r.createdAt.toISOString(),
            updatedAt: r.updatedAt.toISOString(),
          })),
          limit: query.limit,
          offset: query.offset,
        };
      }

      case "usage":
        return readAdminUsage(sql, billing, query, rawQuery.state);

      case "ledger": {
        const rows = (query.userId
          ? await sql`
              SELECT "id", "userId", "type", "delta"::text AS "delta",
                     "balanceAfter"::text AS "balanceAfter",
                     "referenceType", "referenceId", "note", "createdAt"
              FROM "ledger"
              WHERE "userId" = ${query.userId}::uuid
              ORDER BY "createdAt" DESC, "id" DESC
              LIMIT ${query.limit} OFFSET ${query.offset}
            `
          : await sql`
              SELECT "id", "userId", "type", "delta"::text AS "delta",
                     "balanceAfter"::text AS "balanceAfter",
                     "referenceType", "referenceId", "note", "createdAt"
              FROM "ledger"
              ORDER BY "createdAt" DESC, "id" DESC
              LIMIT ${query.limit} OFFSET ${query.offset}
            `) as {
          id: string;
          userId: string;
          type: string;
          delta: string;
          balanceAfter: string;
          referenceType: string;
          referenceId: string;
          note: string;
          createdAt: Date;
        }[];
        return {
          items: rows.map(r => ({
            id: r.id,
            userId: r.userId,
            type: r.type,
            delta: formatQuotaToPoints(r.delta),
            balanceAfter: formatQuotaToPoints(r.balanceAfter),
            referenceType: r.referenceType,
            referenceId: r.referenceId,
            note: r.note,
            createdAt: r.createdAt.toISOString(),
          })),
          limit: query.limit,
          offset: query.offset,
        };
      }

      case "audit": {
        const rows = await sql`
          SELECT "id", "actorId", "targetType", "targetId", "beforeSummary",
                 "afterSummary", "ip", "createdAt"
          FROM "adminAudit"
          ORDER BY "createdAt" DESC, "id" DESC
          LIMIT ${query.limit} OFFSET ${query.offset}
        ` as {
          id: string;
          actorId: string;
          targetType: string;
          targetId: string;
          beforeSummary: Record<string, unknown> | null;
          afterSummary: Record<string, unknown> | null;
          ip: string;
          createdAt: Date;
        }[];
        return {
          items: rows.map(r => ({
            id: r.id,
            actorId: r.actorId,
            targetType: r.targetType,
            targetId: r.targetId,
            beforeSummary: r.beforeSummary,
            afterSummary: r.afterSummary,
            ip: r.ip,
            createdAt: r.createdAt.toISOString(),
          })),
          limit: query.limit,
          offset: query.offset,
        };
      }

      case "payNotifications": {
        const rows = (query.orderId
          ? await sql`
              SELECT "id", "orderId", "channelTradeNo", "verified", "outcome",
                     "summary", "ip", "createdAt"
              FROM "payNotifications"
              WHERE "orderId" = ${query.orderId}
              ORDER BY "createdAt" DESC, "id" DESC
              LIMIT ${query.limit} OFFSET ${query.offset}
            `
          : await sql`
              SELECT "id", "orderId", "channelTradeNo", "verified", "outcome",
                     "summary", "ip", "createdAt"
              FROM "payNotifications"
              ORDER BY "createdAt" DESC, "id" DESC
              LIMIT ${query.limit} OFFSET ${query.offset}
            `) as {
          id: string;
          orderId: string;
          channelTradeNo: string | null;
          verified: boolean;
          outcome: string;
          summary: Record<string, unknown>;
          ip: string;
          createdAt: Date;
        }[];
        return {
          items: rows.map(r => ({
            id: r.id,
            orderId: r.orderId,
            channelTradeNo: r.channelTradeNo,
            verified: r.verified,
            outcome: r.outcome,
            summary: r.summary,
            ip: r.ip,
            createdAt: r.createdAt.toISOString(),
          })),
          limit: query.limit,
          offset: query.offset,
        };
      }
    }
  }

  return {
    read,
  };
}

export type AdminRead = ReturnType<typeof createAdminRead>;
