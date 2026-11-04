import type { OidcTokenAudience, TenantId } from "@coda/identity/oidc";
import type { UsageRecord } from "@coda/billing";
import { formatQuotaToPoints } from "@coda/billing";
import type { SsoAuthenticatedSession } from "@/utils/sso/identity";
import type { MailConfig } from "@/utils/sso/mail";
import type { TurnstileConfig } from "@/utils/sso/turnstile";
import { capabilitySpecs, describeBillingExpr, paginationQuerySchema, sectionSchema, usageStateFilterSchema } from "@/utils/sso/adminSchemas";
import type { AdminContext } from "@/utils/sso/adminContext";
import { readPricingSyncSummary } from "@/utils/sso/adminCatalog";
import { verifyAdminActor } from "@/utils/sso/adminActor";
import { readRelayRoute } from "@/utils/sso/relayRoute";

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
                     u."username", u."displayName", u."totpEnabled", u."role", u."status",
                     COALESCE(w."balance", 0)::text AS "balance", u."createdAt", u."updatedAt"
              FROM "users" u
              LEFT JOIN "wallets" w ON w."userId" = u."id"
              WHERE u."tenant" = ${query.tenant}
              ORDER BY u."createdAt" DESC, u."id" ASC
              LIMIT ${query.limit} OFFSET ${query.offset}
            `
          : await sql`
              SELECT u."id", u."tenant", u."subject", u."email", u."emailVerified",
                     u."username", u."displayName", u."totpEnabled", u."role", u."status",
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
          role: "user" | "admin";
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

      case "models": {
        const [rows, pricingSync] = await Promise.all([
          sql`
            SELECT mp."modelId", mp."label", mp."mediaType", mp."billingMode",
                   mp."inputPointsPer1m"::text AS "inputPointsPer1m",
                   mp."outputPointsPer1m"::text AS "outputPointsPer1m",
                   mp."pointsPerCall"::text AS "pointsPerCall",
                   mp."pointsPerSecond"::text AS "pointsPerSecond",
                   mp."defaultMaxTokens", mp."enabled", mp."specs",
                   mp."pricingSourceChannelId",
                   mp."pricingPointsPerUsd"::text AS "pricingPointsPerUsd",
                   mp."pricingCategory", mp."pricingGroup", mp."pricingGroupRatio",
                   mp."pricingModelRatio", mp."pricingCompletionRatio", mp."pricingModelPrice",
                   mp."pricingInputPer1mText", mp."pricingOutputPer1mText", mp."pricingPerCallText", mp."pricingBillingExpr",
                   mp."pricingManualLocked",
                   mp."pricingSyncStatus", mp."pricingSyncReason", mp."pricingSyncedAt", mp."updatedAt",
                   EXISTS (
                     SELECT 1 FROM "channels" c
                     WHERE c."enabled" = true AND c."models" ? mp."modelId"
                   ) AS "hasEnabledChannel"
            FROM "modelPrices" mp
            WHERE mp."pricingSyncStatus" IN ('synced', 'stale')
              AND mp."pricingSourceChannelId" = (SELECT "sourceChannelId" FROM "pricingSyncState" WHERE "id" = 1)
              AND mp."pricingSyncedAt" IS NOT NULL
              AND mp."billingMode" IN ('tokens', 'perCall')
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
            hasEnabledChannel: boolean;
          }[]>,
          readPricingSyncSummary(sql),
        ]);
        return {
          items: rows.map(r => ({
            modelId: r.modelId,
            label: r.label,
            mediaType: r.mediaType,
            billingMode: r.billingMode,
            inputPointsPer1m: formatQuotaToPoints(r.inputPointsPer1m),
            outputPointsPer1m: formatQuotaToPoints(r.outputPointsPer1m),
            pointsPerCall: formatQuotaToPoints(r.pointsPerCall),
            defaultMaxTokens: Number(r.defaultMaxTokens),
            enabled: r.enabled,
            hasEnabledChannel: Boolean(r.hasEnabledChannel),
            specs: capabilitySpecs(r.specs),
            pricingSourceChannelId: r.pricingSourceChannelId ? r.pricingSourceChannelId.toLowerCase() : null,
            pricingPointsPerUsd: r.pricingPointsPerUsd ? String(r.pricingPointsPerUsd) : null,
            pricingCategory: r.pricingCategory ?? null,
            pricingGroup: r.pricingGroup ?? null,
            pricingGroupRatio: r.pricingGroupRatio !== null && r.pricingGroupRatio !== undefined ? Number(r.pricingGroupRatio) : null,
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
          })),
          pricingSync,
        };
      }

      case "channels": {
        const [rows, pricingSync] = await Promise.all([
          sql`
            SELECT "id", "name", "baseUrl", "sealedApiKey", "sealedAccessToken", "models", "weight",
                   "priority", "downloadOrigins", "enabled", "createdAt", "updatedAt"
            FROM "channels"
            ORDER BY "priority" DESC, "createdAt" ASC, "id" ASC
          ` as Promise<{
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
            createdAt: Date;
            updatedAt: Date;
          }[]>,
          readPricingSyncSummary(sql),
        ]);
        return {
          items: rows.map(r => {
            let apiKeyLast4 = "****";
            try {
              const rawKey = database.unseal<string>(r.sealedApiKey, `channel:${r.id.toLowerCase()}`);
              apiKeyLast4 = rawKey.slice(-4);
            } catch {
              apiKeyLast4 = "invalid";
            }
            let accessTokenLast4 = "";
            if (r.sealedAccessToken) {
              try {
                const rawToken = database.unseal<string>(r.sealedAccessToken, `channelAccess:${r.id.toLowerCase()}`);
                accessTokenLast4 = rawToken.slice(-4);
              } catch {
                accessTokenLast4 = "invalid";
              }
            }
            return {
              id: r.id,
              name: r.name,
              baseUrl: r.baseUrl,
              apiKeyLast4,
              accessTokenLast4,
              models: Array.isArray(r.models) ? r.models : [],
              weight: Number(r.weight),
              priority: Number(r.priority),
              downloadOrigins: Array.isArray(r.downloadOrigins) ? r.downloadOrigins : [],
              enabled: r.enabled,
              createdAt: r.createdAt.toISOString(),
              updatedAt: r.updatedAt.toISOString(),
            };
          }),
          pricingSync,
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
        const cfg = rows[0]?.value;
        return {
          enabled: Boolean(cfg?.enabled),
          siteKey: cfg?.siteKey ?? "",
          secretConfigured: Boolean(cfg?.sealedSecretKey),
        };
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

      case "payment": {
        const cfg = await payments.readConfig();
        return cfg
          ? {
              configured: true,
              enabled: cfg.enabled,
              gatewayOrigin: cfg.gatewayOrigin,
              pid: cfg.pid,
              keyLast4: cfg.keyLast4,
            }
          : {
              configured: false,
              enabled: false,
              gatewayOrigin: "",
              pid: "",
              keyLast4: "",
            };
      }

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
                     "points"::text AS "points", "payType", "state", "channelTradeNo",
                     "gatewayOrigin", "pid", "expiresAt", "paidAt", "createdAt", "updatedAt"
              FROM "orders"
              WHERE "userId" = ${query.userId}::uuid AND "state" = ${query.state}
              ORDER BY "createdAt" DESC, "id" DESC
              LIMIT ${query.limit} OFFSET ${query.offset}
            `
          : query.userId
            ? await sql`
                SELECT "id", "userId", "packageId", "amountCents"::text AS "amountCents",
                       "points"::text AS "points", "payType", "state", "channelTradeNo",
                       "gatewayOrigin", "pid", "expiresAt", "paidAt", "createdAt", "updatedAt"
                FROM "orders"
                WHERE "userId" = ${query.userId}::uuid
                ORDER BY "createdAt" DESC, "id" DESC
                LIMIT ${query.limit} OFFSET ${query.offset}
              `
            : query.state
              ? await sql`
                  SELECT "id", "userId", "packageId", "amountCents"::text AS "amountCents",
                         "points"::text AS "points", "payType", "state", "channelTradeNo",
                         "gatewayOrigin", "pid", "expiresAt", "paidAt", "createdAt", "updatedAt"
                  FROM "orders"
                  WHERE "state" = ${query.state}
                  ORDER BY "createdAt" DESC, "id" DESC
                  LIMIT ${query.limit} OFFSET ${query.offset}
                `
              : await sql`
                  SELECT "id", "userId", "packageId", "amountCents"::text AS "amountCents",
                         "points"::text AS "points", "payType", "state", "channelTradeNo",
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

      case "usage": {
        const usageState = usageStateFilterSchema.parse(rawQuery.state === "" ? undefined : rawQuery.state);
        const rows = await sql`
          SELECT "id", "userId", "tenant", "requestId", "modelId", "mediaType", "channelId",
                 "inputTokens", "outputTokens", "cachedTokens", "cacheCreationTokens",
                 "pointsCharged"::text AS "pointsCharged",
                 "platformSubsidyPoints"::text AS "platformSubsidyPoints",
                 "state", "reconcileReason", "createdAt", "updatedAt", "sealedTask", "nextCheckAt"
          FROM "usage"
          WHERE (${query.userId ?? null}::uuid IS NULL OR "userId" = ${query.userId ?? null}::uuid)
            AND (${usageState ?? null}::text IS NULL OR "state" = ${usageState ?? null})
          ORDER BY "createdAt" DESC, "id" DESC
          LIMIT ${query.limit} OFFSET ${query.offset}
        ` as {
          id: string;
          userId: string;
          tenant: TenantId;
          requestId: string;
          modelId: string;
          mediaType: string;
          channelId: string | null;
          inputTokens: number;
          outputTokens: number;
          cachedTokens: number;
          cacheCreationTokens: number;
          pointsCharged: string;
          platformSubsidyPoints: string;
          state: string;
          reconcileReason?: string | null;
          createdAt: Date;
          updatedAt: Date;
          sealedTask: string | null;
          nextCheckAt: Date | null;
        }[];
        return {
          items: rows.map(r => {
            const resolveDecisions = billing.unknownUsageDecisions(r as UsageRecord);
            return {
              id: r.id,
              userId: r.userId,
              tenant: r.tenant,
              requestId: r.requestId,
              modelId: r.modelId,
              mediaType: r.mediaType,
              channelId: r.channelId,
              inputTokens: Number(r.inputTokens),
              outputTokens: Number(r.outputTokens),
              cachedTokens: Number(r.cachedTokens),
              cacheCreationTokens: Number(r.cacheCreationTokens),
              pointsCharged: formatQuotaToPoints(r.pointsCharged),
              platformSubsidyPoints: formatQuotaToPoints(r.platformSubsidyPoints),
              state: r.state,
              reconcileReason: r.reconcileReason ?? null,
              resolvable: resolveDecisions.length > 0,
              resolveDecisions,
              createdAt: r.createdAt.toISOString(),
              updatedAt: r.updatedAt.toISOString(),
            };
          }),
          limit: query.limit,
          offset: query.offset,
        };
      }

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
