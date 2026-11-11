import { randomUUID } from "node:crypto";
import { estimateSiteDeepseekRebate, formatQuotaToPoints } from "@coda/billing";
import type { UsageRecord } from "@coda/billing";
import { formatSafeErrorSummary } from "@coda/server-kit/response";
import { maxPostgresBigInt } from "@/utils/sso/adminSchemas";
import type { SsoDatabase } from "@/utils/sso/database";
import type { SsoAuthenticatedSession } from "@/utils/sso/identity";
import type { CodaIdentityProvider, CodaLinkLoginInput, CodaLinkRegistrationInput } from "@/utils/sso/codaProvider";
import type { SsoTurnstile } from "@/utils/sso/turnstile";

type PromoConfigRow = {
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
};

type PromoConfig = Omit<PromoConfigRow, "codaModelIds" | "codaDiscountBps" | "rebateBps"> & {
  codaModelIds: string[];
  codaDiscountBps: number;
  rebateBps: number;
};

type SiteTenant = "siteA" | "siteB";

type LinkedCodaRow = {
  codaUserId: string;
  email: string | null;
  username: string;
  displayName: string;
  createdAt: Date;
};

type SummaryRow = { sumQuota: string; count: number };

type SiteRebateRow = {
  usageId: string;
  siteTenant: SiteTenant;
  siteUsername: string;
  modelId: string;
  groupId: string;
  estimatedSiteQuota: string;
  rebateQuota: string;
  createdAt: Date;
};

type UsageCandidateRow = {
  id: string;
  userId: string;
  tenant: SiteTenant;
  requestId: string;
  modelId: string;
  mediaType: string;
  inputTokens: number;
  outputTokens: number;
  cachedTokens: number;
  cacheCreationTokens: number;
  pointsCharged: string;
  platformSubsidyPoints: string;
  state: UsageRecord["state"];
  createdAt: Date;
  telemetry: UsageRecord["telemetry"];
  codaUserId: string;
  siteTenant: SiteTenant;
  siteUsername: string;
  linkedAt: Date;
};

type SiteUserRow = {
  id: string;
  tenant: string;
  status: string;
  username: string;
  emailVerified: boolean;
  authVersion: string;
};

type SiteLinkTokenPayload = {
  siteUserId: string;
  siteTenant: SiteTenant;
  siteSubject: string;
  siteUsername: string;
  issuedAtMs: number;
};

const siteLinkTokenTtlMs = 7 * 24 * 60 * 60 * 1000;

function normalizeModelIds(value: unknown): string[] {
  return Array.isArray(value)
    ? value.filter((item): item is string => typeof item === "string" && item.trim().length > 0)
    : [];
}

function normalizePromoConfig(row: PromoConfigRow): PromoConfig {
  return {
    ...row,
    codaModelIds: normalizeModelIds(row.codaModelIds),
    codaDiscountBps: Number(row.codaDiscountBps),
    rebateBps: Number(row.rebateBps),
  };
}

async function readPromoConfig(sql: SsoDatabase["sql"]): Promise<PromoConfig | null> {
  const rows = await sql`
    SELECT "enabled", "startsAt", "endsAt", "codaEnabled", "codaModelIds", "codaDiscountBps",
           "siteAEnabled", "siteAGroupId", "siteBEnabled", "siteBGroupId", "rebateBps"
    FROM "deepseekPromoConfig"
    WHERE "id" = 1
  ` as PromoConfigRow[];
  return rows[0] ? normalizePromoConfig(rows[0]) : null;
}

function promoView(config: PromoConfig) {
  const now = Date.now();
  return {
    enabled: config.enabled,
    activeNow: config.enabled && now >= config.startsAt.getTime() && now < config.endsAt.getTime(),
    startsAt: config.startsAt.toISOString(),
    endsAt: config.endsAt.toISOString(),
    codaEnabled: config.codaEnabled,
    codaModelIds: config.codaModelIds,
    codaDiscountBps: config.codaDiscountBps,
    siteAEnabled: config.siteAEnabled,
    siteAGroupId: config.siteAGroupId,
    siteBEnabled: config.siteBEnabled,
    siteBGroupId: config.siteBGroupId,
    rebateBps: config.rebateBps,
  };
}

function disabledPromoView() {
  const epoch = new Date(0).toISOString();
  return {
    enabled: false,
    activeNow: false,
    startsAt: epoch,
    endsAt: epoch,
    codaEnabled: false,
    codaModelIds: [] as string[],
    codaDiscountBps: 10000,
    siteAEnabled: false,
    siteAGroupId: "",
    siteBEnabled: false,
    siteBGroupId: "",
    rebateBps: 0,
  };
}

function summaryView(row: SummaryRow | undefined) {
  return {
    totalRebatePoints: formatQuotaToPoints(row?.sumQuota ?? "0"),
    creditedCount: Number(row?.count ?? 0),
  };
}

function sanitizeUsername(raw: string): string {
  return raw.replace(/[^A-Za-z0-9_.\-\u4e00-\u9fa5]/g, "").trim().slice(0, 32);
}

function suggestUsername(rawUsername: string, rawDisplayName: string): string {
  const primary = sanitizeUsername(rawUsername);
  if (primary.length >= 2) return primary;
  const secondary = sanitizeUsername(rawDisplayName);
  if (secondary.length >= 2) return secondary;
  const ascii = (rawUsername + rawDisplayName).replace(/[^A-Za-z0-9]/g, "").slice(0, 27);
  return ascii ? `coda_${ascii}`.slice(0, 32) : "codaUser";
}

export function createSiteRebates({
  database,
  codaProvider,
  turnstile,
  registrationEnabled,
}: {
  database: SsoDatabase;
  codaProvider: CodaIdentityProvider;
  turnstile: SsoTurnstile;
  registrationEnabled: () => Promise<boolean>;
}) {
  const sql = database.sql;

  function requireSiteTenant(session: SsoAuthenticatedSession): SiteTenant {
    if (session.tenant === "siteA" || session.tenant === "siteB") return session.tenant;
    throw Object.assign(new Error("仅站点登录账号可执行此操作"), { status: 403 });
  }

  function issueSiteLinkToken(session: SsoAuthenticatedSession, siteTenant: SiteTenant): string {
    const payload: SiteLinkTokenPayload = {
      siteUserId: session.userId,
      siteTenant,
      siteSubject: session.profile.subject,
      siteUsername: session.profile.username,
      issuedAtMs: Date.now(),
    };
    return database.seal(payload, "siteRebateLink");
  }

  function verifySiteLinkToken(session: SsoAuthenticatedSession, rawToken: string): SiteLinkTokenPayload {
    let payload: SiteLinkTokenPayload;
    try {
      payload = database.unseal<SiteLinkTokenPayload>(rawToken.trim(), "siteRebateLink");
    } catch {
      if (session.tenant !== "siteA" && session.tenant !== "siteB") {
        throw Object.assign(new Error("仅站点登录账号可执行此操作"), { status: 403 });
      }
      throw Object.assign(new Error("站点账号确认凭据已失效，请刷新页面确认当前账号后再关联"), {
        status: 409,
        code: "site_identity_mismatch",
      });
    }
    const now = Date.now();
    if (
      !payload ||
      typeof payload.siteUserId !== "string" ||
      (payload.siteTenant !== "siteA" && payload.siteTenant !== "siteB") ||
      typeof payload.siteSubject !== "string" ||
      typeof payload.issuedAtMs !== "number" ||
      !Number.isFinite(payload.issuedAtMs) ||
      payload.issuedAtMs > now + 30_000 ||
      now - payload.issuedAtMs > siteLinkTokenTtlMs
    ) {
      throw Object.assign(new Error("站点账号确认凭据已过期，请刷新页面确认当前账号后再关联"), {
        status: 409,
        code: "site_identity_mismatch",
      });
    }
    if (
      session.tenant !== payload.siteTenant ||
      session.userId.toLowerCase() !== payload.siteUserId.toLowerCase() ||
      session.profile.subject !== payload.siteSubject
    ) {
      throw Object.assign(new Error("当前登录的站点账号已变化，请刷新页面确认当前账号后再关联"), {
        status: 409,
        code: "site_identity_mismatch",
      });
    }
    return payload;
  }

  async function readAccountStatus(session: SsoAuthenticatedSession, expectedLinkToken?: string) {
    if (expectedLinkToken !== undefined) {
      verifySiteLinkToken(session, expectedLinkToken);
    }
    const config = await readPromoConfig(sql);
    const promo = config ? promoView(config) : disabledPromoView();
    const [turnstileOptions, regEnabled] = await Promise.all([
      turnstile.publicOptions(),
      registrationEnabled(),
    ]);
    const suggestedUsername = suggestUsername(session.profile.username, session.profile.displayName);

    if (session.tenant === "siteA" || session.tenant === "siteB") {
      const [linkRows, summaryRows, recentRows] = await Promise.all([
        sql`
          SELECT l."codaUserId", u."email", u."username", u."displayName", l."createdAt"
          FROM "siteCodaLinks" l
          JOIN "users" u ON u."id" = l."codaUserId"
          WHERE l."siteUserId" = ${session.userId}::uuid
          LIMIT 1
        ` as Promise<LinkedCodaRow[]>,
        sql`
          SELECT COALESCE(SUM("rebateQuota"), 0)::text AS "sumQuota", COUNT(*)::int AS "count"
          FROM "siteRebates"
          WHERE "siteUserId" = ${session.userId}::uuid AND "status" = 'credited'
        ` as Promise<SummaryRow[]>,
        sql`
          SELECT "usageId", "siteTenant", "modelId", "groupId",
                 "estimatedSiteQuota"::text AS "estimatedSiteQuota",
                 "rebateQuota"::text AS "rebateQuota", "createdAt"
          FROM "siteRebates"
          WHERE "siteUserId" = ${session.userId}::uuid AND "status" = 'credited'
          ORDER BY "createdAt" DESC, "usageId" DESC
          LIMIT 20
        ` as Promise<Omit<SiteRebateRow, "siteUsername">[]>,
      ]);
      const linkRow = linkRows[0];
      return {
        tenant: session.tenant,
        siteUsername: session.profile.username,
        linkToken: expectedLinkToken ? expectedLinkToken.trim() : issueSiteLinkToken(session, session.tenant),
        promo,
        suggestedUsername,
        turnstileSiteKey: turnstileOptions.turnstileSiteKey,
        ...(turnstileOptions.captcha ? { captcha: turnstileOptions.captcha } : {}),
        registrationEnabled: regEnabled,
        linkedCoda: linkRow
          ? {
              codaUserId: linkRow.codaUserId,
              email: linkRow.email,
              username: linkRow.username,
              displayName: linkRow.displayName,
              linkedAt: linkRow.createdAt.toISOString(),
            }
          : null,
        summary: summaryView(summaryRows[0]),
        recentRebates: recentRows.map(row => ({
          usageId: row.usageId,
          siteTenant: row.siteTenant,
          siteUsername: session.profile.username,
          modelId: row.modelId,
          groupId: row.groupId,
          estimatedSitePoints: formatQuotaToPoints(row.estimatedSiteQuota),
          rebatePoints: formatQuotaToPoints(row.rebateQuota),
          createdAt: row.createdAt.toISOString(),
        })),
      };
    }

    const [linkRows, summaryRows, recentRows] = await Promise.all([
      sql`
        SELECT "siteTenant", "siteUsername", "createdAt"
        FROM "siteCodaLinks"
        WHERE "codaUserId" = ${session.userId}::uuid
        ORDER BY "createdAt" ASC
      ` as Promise<{ siteTenant: SiteTenant; siteUsername: string; createdAt: Date }[]>,
      sql`
        SELECT COALESCE(SUM("rebateQuota"), 0)::text AS "sumQuota", COUNT(*)::int AS "count"
        FROM "siteRebates"
        WHERE "codaUserId" = ${session.userId}::uuid AND "status" = 'credited'
      ` as Promise<SummaryRow[]>,
      sql`
        SELECT sr."usageId", sr."siteTenant", l."siteUsername", sr."modelId", sr."groupId",
               sr."estimatedSiteQuota"::text AS "estimatedSiteQuota",
               sr."rebateQuota"::text AS "rebateQuota", sr."createdAt"
        FROM "siteRebates" sr
        JOIN "siteCodaLinks" l ON l."siteUserId" = sr."siteUserId"
        WHERE sr."codaUserId" = ${session.userId}::uuid AND sr."status" = 'credited'
        ORDER BY sr."createdAt" DESC, sr."usageId" DESC
        LIMIT 20
      ` as Promise<SiteRebateRow[]>,
    ]);
    return {
      tenant: "coda" as const,
      promo,
      linkedSites: linkRows.map(row => ({
        siteTenant: row.siteTenant,
        siteUsername: row.siteUsername,
        linkedAt: row.createdAt.toISOString(),
      })),
      summary: summaryView(summaryRows[0]),
      recentRebates: recentRows.map(row => ({
        usageId: row.usageId,
        siteTenant: row.siteTenant,
        siteUsername: row.siteUsername,
        modelId: row.modelId,
        groupId: row.groupId,
        estimatedSitePoints: formatQuotaToPoints(row.estimatedSiteQuota),
        rebatePoints: formatQuotaToPoints(row.rebateQuota),
        createdAt: row.createdAt.toISOString(),
      })),
    };
  }

  async function createAndLinkCoda(session: SsoAuthenticatedSession, input: CodaLinkRegistrationInput & { linkToken: string }) {
    const confirmedSite = verifySiteLinkToken(session, input.linkToken);
    const siteTenant = requireSiteTenant(session);
    const existing = await sql`
      SELECT 1 FROM "siteCodaLinks" WHERE "siteUserId" = ${session.userId}::uuid LIMIT 1
    ` as unknown[];
    if (existing.length) throw Object.assign(new Error("当前站点账号已关联 Coda 账号"), { status: 409 });

    const prepared = await codaProvider.prepareRegistrationForLink(input);
    await sql.begin(async tx => {
      const siteRows = await tx`
        SELECT "id", "tenant", "status", "username", "emailVerified", "authVersion"
        FROM "users"
        WHERE "id" = ${session.userId}::uuid
        FOR UPDATE
      ` as SiteUserRow[];
      const siteUser = siteRows[0];
      if (!siteUser || siteUser.status !== "active" || siteUser.tenant !== siteTenant) {
        throw Object.assign(new Error("站点账号状态无效，请重新登录"), { status: 403 });
      }
      if (siteUser.id.toLowerCase() !== confirmedSite.siteUserId.toLowerCase() || siteUser.tenant !== confirmedSite.siteTenant) {
        throw Object.assign(new Error("当前登录的站点账号已变化，请刷新页面确认当前账号后再关联"), {
          status: 409,
          code: "site_identity_mismatch",
        });
      }
      const linked = await tx`
        SELECT 1 FROM "siteCodaLinks" WHERE "siteUserId" = ${session.userId}::uuid LIMIT 1
      ` as unknown[];
      if (linked.length) throw Object.assign(new Error("当前站点账号已关联 Coda 账号"), { status: 409 });
      const created = await prepared.finishInTx(tx);
      const siteUsername = (session.profile.username || siteUser.username || "siteUser").slice(0, 128);
      await tx`
        INSERT INTO "siteCodaLinks" ("siteUserId", "siteTenant", "siteUsername", "codaUserId")
        VALUES (${session.userId}::uuid, ${siteTenant}, ${siteUsername}, ${created.id}::uuid)
      `;
    });
    return readAccountStatus(session);
  }

  async function bindExistingCoda(session: SsoAuthenticatedSession, input: CodaLinkLoginInput & { linkToken: string }) {
    const confirmedSite = verifySiteLinkToken(session, input.linkToken);
    const siteTenant = requireSiteTenant(session);
    const existing = await sql`
      SELECT 1 FROM "siteCodaLinks" WHERE "siteUserId" = ${session.userId}::uuid LIMIT 1
    ` as unknown[];
    if (existing.length) throw Object.assign(new Error("当前站点账号已关联 Coda 账号"), { status: 409 });

    const codaUser = await codaProvider.verifyCodaAccountForLink(input);
    await sql.begin(async tx => {
      const [firstId, secondId] = [session.userId.toLowerCase(), codaUser.id.toLowerCase()].sort();
      const firstRows = await tx`
        SELECT "id", "tenant", "status", "username", "emailVerified", "authVersion"
        FROM "users" WHERE "id" = ${firstId}::uuid FOR UPDATE
      ` as SiteUserRow[];
      const secondRows = await tx`
        SELECT "id", "tenant", "status", "username", "emailVerified", "authVersion"
        FROM "users" WHERE "id" = ${secondId}::uuid FOR UPDATE
      ` as SiteUserRow[];
      const userById = new Map([...firstRows, ...secondRows].map(row => [row.id.toLowerCase(), row]));
      const siteUser = userById.get(session.userId.toLowerCase());
      const codaRow = userById.get(codaUser.id.toLowerCase());
      if (!siteUser || siteUser.status !== "active" || siteUser.tenant !== siteTenant) {
        throw Object.assign(new Error("站点账号状态无效，请重新登录"), { status: 403 });
      }
      if (siteUser.id.toLowerCase() !== confirmedSite.siteUserId.toLowerCase() || siteUser.tenant !== confirmedSite.siteTenant) {
        throw Object.assign(new Error("当前登录的站点账号已变化，请刷新页面确认当前账号后再关联"), {
          status: 409,
          code: "site_identity_mismatch",
        });
      }
      if (!codaRow || codaRow.status !== "active" || codaRow.tenant !== "coda" || !codaRow.emailVerified) {
        throw Object.assign(new Error("Coda 账号状态无效，请重新登录"), { status: 403 });
      }
      if (String(codaRow.authVersion) !== codaUser.authVersion) {
        throw Object.assign(new Error("Coda 账号认证状态已变化，请重新验证"), { status: 409 });
      }
      const linked = await tx`
        SELECT 1 FROM "siteCodaLinks" WHERE "siteUserId" = ${session.userId}::uuid LIMIT 1
      ` as unknown[];
      if (linked.length) throw Object.assign(new Error("当前站点账号已关联 Coda 账号"), { status: 409 });
      const linkedSameTenant = await tx`
        SELECT 1 FROM "siteCodaLinks"
        WHERE "codaUserId" = ${codaUser.id}::uuid AND "siteTenant" = ${siteTenant}
        LIMIT 1
      ` as unknown[];
      if (linkedSameTenant.length) {
        throw Object.assign(new Error("该 Coda 账号已关联过另一个同站点账号"), { status: 409 });
      }
      const siteUsername = (session.profile.username || siteUser.username || "siteUser").slice(0, 128);
      await tx`
        INSERT INTO "siteCodaLinks" ("siteUserId", "siteTenant", "siteUsername", "codaUserId")
        VALUES (${session.userId}::uuid, ${siteTenant}, ${siteUsername}, ${codaUser.id}::uuid)
      `;
    });
    return readAccountStatus(session);
  }

  let activeReconcile: Promise<{ processed: number; credited: number; skipped: number }> | null = null;

  async function insertSkipped(
    tx: SsoDatabase["sql"],
    row: UsageCandidateRow,
    config: PromoConfig,
    values: {
      modelId: string;
      groupId: string;
      estimatedSiteQuota: bigint;
      rebateQuota: bigint;
      skipReason: string;
    },
  ): Promise<boolean> {
    const inserted = await tx`
      INSERT INTO "siteRebates" (
        "usageId", "siteUserId", "siteTenant", "codaUserId", "modelId", "groupId",
        "estimatedSiteQuota", "rebateBps", "rebateQuota", "status", "skipReason"
      ) VALUES (
        ${row.id}::uuid, ${row.userId}::uuid, ${row.tenant}, ${row.codaUserId}::uuid,
        ${values.modelId}, ${values.groupId}, ${values.estimatedSiteQuota.toString()}::bigint,
        ${config.rebateBps}, ${values.rebateQuota.toString()}::bigint, 'skipped', ${values.skipReason}
      )
      ON CONFLICT ("usageId") DO NOTHING
      RETURNING "usageId"
    ` as { usageId: string }[];
    return inserted.length > 0;
  }

  async function reconcilePendingSiteRebates(): Promise<{ processed: number; credited: number; skipped: number }> {
    if (activeReconcile) return activeReconcile;
    const run = (async () => {
      const config = await readPromoConfig(sql);
      if (!config || !config.enabled) return { processed: 0, credited: 0, skipped: 0 };
      const enabledTenants: SiteTenant[] = [
        ...(config.siteAEnabled ? (["siteA"] as const) : []),
        ...(config.siteBEnabled ? (["siteB"] as const) : []),
      ];
      if (!enabledTenants.length) return { processed: 0, credited: 0, skipped: 0 };

      const candidates = await sql`
        SELECT u."id", u."userId", u."tenant", u."requestId", u."modelId", u."mediaType",
               u."inputTokens", u."outputTokens", u."cachedTokens", u."cacheCreationTokens",
               u."pointsCharged"::text AS "pointsCharged",
               u."platformSubsidyPoints"::text AS "platformSubsidyPoints",
               u."state", u."createdAt", u."telemetry",
               l."codaUserId", l."siteTenant", l."siteUsername", l."createdAt" AS "linkedAt"
        FROM "usage" u
        JOIN "siteCodaLinks" l ON l."siteUserId" = u."userId" AND l."siteTenant" = u."tenant"
        LEFT JOIN "siteRebates" sr ON sr."usageId" = u."id"
        WHERE sr."usageId" IS NULL
          AND ((${config.siteAEnabled} AND u."tenant" = 'siteA') OR (${config.siteBEnabled} AND u."tenant" = 'siteB'))
          AND u."state" = 'succeeded'
          AND u."mediaType" = 'text'
          AND u."createdAt" >= l."createdAt"
          AND u."createdAt" >= ${config.startsAt}
          AND u."createdAt" < ${config.endsAt}
        ORDER BY u."createdAt" ASC
        LIMIT 200
      ` as UsageCandidateRow[];

      let processed = 0;
      let credited = 0;
      let skipped = 0;
      for (const row of candidates) {
        processed += 1;
        const targetGroupId = row.tenant === "siteA" ? config.siteAGroupId : config.siteBGroupId;
        const estimate = estimateSiteDeepseekRebate(row, targetGroupId, config.rebateBps);
        const tenantGroup = String(row.telemetry?.groupId ?? "");

        try {
          const outcome = await sql.begin(async tx => {
            if (!estimate.ok) {
              const inserted = await insertSkipped(tx, row, config, {
                modelId: row.modelId,
                groupId: tenantGroup,
                estimatedSiteQuota: 0n,
                rebateQuota: 0n,
                skipReason: estimate.skipReason,
              });
              return inserted ? ("skipped" as const) : null;
            }

            // 先锁受益 Coda 用户行，串行化同一受益账户的并发返利扫描，随后再核对 siteRebates 幂等键，杜绝跨实例双发。
            const codaRows = await tx`
              SELECT "id", "tenant", "status"
              FROM "users"
              WHERE "id" = ${row.codaUserId}::uuid
              FOR UPDATE
            ` as { id: string; tenant: string; status: string }[];
            const existing = await tx`
              SELECT 1 FROM "siteRebates" WHERE "usageId" = ${row.id}::uuid
            ` as unknown[];
            if (existing.length) return null;

            const codaUser = codaRows[0];
            if (!codaUser || codaUser.tenant !== "coda" || codaUser.status !== "active") {
              const inserted = await insertSkipped(tx, row, config, {
                modelId: estimate.upstreamModelId,
                groupId: estimate.groupId,
                estimatedSiteQuota: estimate.estimatedSiteQuota,
                rebateQuota: estimate.rebateQuota,
                skipReason: "coda_user_inactive",
              });
              return inserted ? ("skipped" as const) : null;
            }

            await tx`
              INSERT INTO "wallets" ("userId", "balance")
              VALUES (${row.codaUserId}::uuid, 0)
              ON CONFLICT ("userId") DO NOTHING
            `;
            await tx`SELECT "ssoExpireUserAvailablePoints"(${row.codaUserId}::uuid)`;
            const walletRows = await tx`
              SELECT "balance"::text AS "balance"
              FROM "wallets"
              WHERE "userId" = ${row.codaUserId}::uuid
              FOR UPDATE
            ` as { balance: string }[];
            const heldRows = await tx`
              SELECT COALESCE(SUM("heldPoints"), 0)::text AS "held"
              FROM "holds"
              WHERE "userId" = ${row.codaUserId}::uuid AND "state" = 'held'
            ` as { held: string }[];
            const currentBalance = BigInt(walletRows[0]?.balance ?? "0");
            const heldInFlight = BigInt(heldRows[0]?.held ?? "0");
            if (currentBalance + heldInFlight + estimate.rebateQuota > maxPostgresBigInt) {
              const inserted = await insertSkipped(tx, row, config, {
                modelId: estimate.upstreamModelId,
                groupId: estimate.groupId,
                estimatedSiteQuota: estimate.estimatedSiteQuota,
                rebateQuota: estimate.rebateQuota,
                skipReason: "wallet_overflow",
              });
              return inserted ? ("skipped" as const) : null;
            }

            const nextBalance = currentBalance + estimate.rebateQuota;
            const ledgerId = randomUUID();
            const siteLabel = row.tenant === "siteA" ? "AITREEZ" : "🍑Code";
            const note = `DeepSeek 活动返利（${siteLabel} · ${estimate.upstreamModelId}）`;
            await tx`
              UPDATE "wallets"
              SET "balance" = ${nextBalance.toString()}::bigint, "updatedAt" = now()
              WHERE "userId" = ${row.codaUserId}::uuid
            `;
            await tx`
              INSERT INTO "ledger" ("id", "userId", "type", "delta", "balanceAfter", "referenceType", "referenceId", "note")
              VALUES (
                ${ledgerId}::uuid, ${row.codaUserId}::uuid, 'gift',
                ${estimate.rebateQuota.toString()}::bigint, ${nextBalance.toString()}::bigint,
                'siteRebate', ${row.id}, ${note}
              )
            `;
            const inserted = await tx`
              INSERT INTO "siteRebates" (
                "usageId", "siteUserId", "siteTenant", "codaUserId", "modelId", "groupId",
                "estimatedSiteQuota", "rebateBps", "rebateQuota", "status", "ledgerId"
              ) VALUES (
                ${row.id}::uuid, ${row.userId}::uuid, ${row.tenant}, ${row.codaUserId}::uuid,
                ${estimate.upstreamModelId}, ${estimate.groupId},
                ${estimate.estimatedSiteQuota.toString()}::bigint, ${config.rebateBps},
                ${estimate.rebateQuota.toString()}::bigint, 'credited', ${ledgerId}::uuid
              )
              RETURNING "usageId"
            ` as { usageId: string }[];
            return inserted.length > 0 ? ("credited" as const) : null;
          });

          if (outcome === "credited") credited += 1;
          else if (outcome === "skipped") skipped += 1;
        } catch (error) {
          console.error("站点返利单条入账失败", row.id, formatSafeErrorSummary(error));
        }
      }
      return { processed, credited, skipped };
    })();
    activeReconcile = run;
    try {
      return await run;
    } finally {
      if (activeReconcile === run) activeReconcile = null;
    }
  }

  return {
    readAccountStatus,
    createAndLinkCoda,
    bindExistingCoda,
    reconcilePendingSiteRebates,
  };
}

export type SsoSiteRebates = ReturnType<typeof createSiteRebates>;
