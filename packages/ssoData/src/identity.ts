import { createIdentityService } from "@coda/identity/service";
import type { OidcAccessTokenClaims } from "@coda/identity/oidc";
import { resolveTokenPricing } from "@coda/identity/billingExpr";
import { getDirectMusicCapabilities, type MusicModelCapabilities } from "@coda/music";
import { resolveUpstreamCompatModel } from "@coda/providers/compat";
import type {
  IdentityProfile,
  IdentitySession,
  SiteEntitlement,
  SiteModelMetadata,
  SiteModelPricing,
  TenantId,
} from "@coda/identity/types";
import { formatQuotaToPoints } from "@coda/billing";
import type { SsoDatabase } from "./database";
import type { SsoSites } from "./sites";

// 工作台展示价：与 AITREEZ 一致的 积分/百万 Token（= 美元价 × 积分换算比例），未乘分组倍率；实际扣费同样以计费表达式为准。
function scaleRates<T extends Record<string, number | undefined>>(rates: T, scale: number): T {
  return Object.fromEntries(Object.entries(rates).map(([key, value]) => [key, Number((value! * scale).toPrecision(12))])) as T;
}

function codaPricing(row: {
  billingMode: "tokens" | "perCall" | "perSecond";
  pricingGroupRatio: number | null;
  pricingModelRatio: number | null;
  pricingModelPrice: number | null;
  pricingBillingExpr: string | null;
  pricingPointsPerUsd: string | null;
}): SiteModelPricing {
  const scale = Number(row.pricingPointsPerUsd ?? 1) || 1;
  const common = {
    currency: "积分",
    ...(row.pricingGroupRatio !== null && row.pricingGroupRatio !== undefined ? { groupRatio: Number(row.pricingGroupRatio) } : {}),
  };
  if (row.billingMode === "perCall") {
    // 无上游按次单价的按次模型由 model_ratio 折算：每次 model_ratio ÷ 500。
    const callUsd = row.pricingModelPrice ?? (row.pricingModelRatio !== null && row.pricingModelRatio !== undefined ? Number(row.pricingModelRatio) / 500 : null);
    return {
      quotaType: 1,
      ...common,
      ...(callUsd !== null ? { callPrice: Number((Number(callUsd) * scale).toPrecision(12)) } : {}),
    };
  }
  let tokenPrices: SiteModelPricing["tokenPrices"];
  try {
    if (row.pricingBillingExpr) {
      const { base, longContext, timeBased } = resolveTokenPricing(row.pricingBillingExpr);
      tokenPrices = { ...scaleRates(base, scale), ...(longContext ? { longContext: scaleRates(longContext, scale) } : {}), ...(timeBased ? { timeBased } : {}) };
    }
  } catch {
    tokenPrices = undefined;
  }
  return { quotaType: 0, ...common, ...(tokenPrices ? { tokenPrices } : {}) };
}

// 会话核验与权益：SSO 与网关进程共用。coda 会话只查数据库，站点会话经各站点身份服务实时核验。
export function createSessionAccess({
  database,
  sites,
  codaIssuer,
}: {
  database: SsoDatabase;
  sites: SsoSites;
  codaIssuer: string;
}) {
  const store = database.createIdentityStore(sites.siteMap);
  const siteServices = new Map(sites.sites.map(site => [
    site.origin,
    createIdentityService({ provider: site.identityProvider, store, sessionTtlSeconds: 7 * 24 * 3600 }),
  ] as const));

  function resolveTenantByIssuer(issuer: string): TenantId {
    if (issuer === codaIssuer || issuer === sites.ssoOrigin) return "coda";
    const found = sites.siteMap.get(issuer);
    if (!found) throw Object.assign(new Error("登录租户未配置，请重新登录"), { status: 401 });
    return found;
  }

  function siteServiceByIssuer(issuer: string) {
    const found = siteServices.get(issuer);
    if (!found) throw Object.assign(new Error("登录站点未配置，请重新登录"), { status: 401 });
    return found;
  }

  async function authenticateSiteSession(id: string, issuer: string): Promise<IdentitySession & { tenant: TenantId }> {
    const verified = await siteServiceByIssuer(issuer).authenticateStoredSession(id);
    return { ...verified, tenant: resolveTenantByIssuer(verified.profile.issuer) };
  }

  async function authenticateAccessSession(claims: OidcAccessTokenClaims): Promise<IdentitySession & { tenant: TenantId }> {
    if (!Number.isSafeInteger(claims.exp) || claims.exp * 1000 <= Date.now()) {
      throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
    }
    if (claims.tenant !== "coda") {
      const stored = await store.getSession(claims.sid);
      if (!stored || resolveTenantByIssuer(stored.profile.issuer) !== claims.tenant) {
        throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
      }
      const session = await authenticateSiteSession(claims.sid, stored.profile.issuer);
      if (session.userId !== claims.sub || session.tenant !== claims.tenant) {
        throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
      }
      return session;
    }
    const rows = await database.sql`
      SELECT s."id", s."userId", s."tenant", s."sealed", s."revoked",
             u."username", u."displayName", u."status", u."authVersion"
      FROM "sessions" s
      JOIN "users" u ON u."id" = s."userId"
      WHERE s."id" = ${claims.sid}
        AND s."userId" = ${claims.sub}::uuid
        AND s."tenant" = 'coda'
        AND u."tenant" = 'coda'
    ` as {
      id: string;
      userId: string;
      tenant: TenantId;
      sealed: string;
      revoked: boolean;
      username: string;
      displayName: string;
      status: string;
      authVersion: string;
    }[];
    const row = rows[0];
    if (!row || row.revoked || row.status !== "active") {
      throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
    }
    let payload: { profile: IdentitySession["profile"]; credentials: IdentitySession["credentials"] };
    try {
      payload = database.unseal<{ profile: IdentitySession["profile"]; credentials: IdentitySession["credentials"] }>(
        row.sealed,
        `session:${row.id}:${row.userId}:coda`,
      );
    } catch {
      throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
    }
    const expectedToken = `coda:${row.userId}:${row.authVersion}`;
    if (
      payload.credentials.accessToken !== expectedToken ||
      payload.profile.issuer !== codaIssuer ||
      payload.profile.subject !== row.userId
    ) {
      throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
    }
    return {
      id: row.id,
      userId: row.userId,
      profile: { ...payload.profile, username: row.username, displayName: row.displayName },
      credentials: payload.credentials,
      expiresAt: claims.exp * 1000,
      tenant: "coda",
    };
  }

  function shapeSiteEntitlement(entry: SsoSites["sites"][number], raw: SiteEntitlement): SiteEntitlement {
    const declaredMap = entry.models !== null ? new Map(entry.models.map(model => [model.id, model])) : null;
    const rawMetadata = raw.modelMetadata ?? {};
    const modelIds: string[] = [];
    const seen = new Set<string>();
    const modelMetadata: Record<string, SiteModelMetadata> = {};
    for (const rawId of raw.modelIds) {
      const id = rawId.trim();
      if (!id || seen.has(id)) continue;
      if (declaredMap && !declaredMap.has(id)) continue;
      seen.add(id);
      modelIds.push(id);
      const existing = rawMetadata[id] ?? rawMetadata[rawId];
      const declared = declaredMap?.get(id);
      const baseSpec = declared ?? resolveUpstreamCompatModel(id, existing);
      const declaredMusic = baseSpec.type === "audio" ? baseSpec.music as MusicModelCapabilities | undefined : undefined;
      const music = baseSpec.type === "audio" && baseSpec.protocol === "newApiMusicAsync"
        ? declaredMusic
          ? { ...declaredMusic, sources: { ...declaredMusic.sources, upload: false, work: false } }
          : getDirectMusicCapabilities(id)
        : undefined;
      modelMetadata[id] = {
        ...existing,
        modelSpec: baseSpec.type === "audio" && baseSpec.protocol === "newApiMusicAsync"
          ? {
              ...baseSpec,
              ...(music ? { music } : { music: undefined }),
            }
          : baseSpec,
      };
    }
    return {
      ...raw,
      modelIds,
      modelMetadata,
    };
  }

  async function entitlement(session: IdentitySession & { tenant?: TenantId }): Promise<SiteEntitlement> {
    const tenant = session.tenant ?? resolveTenantByIssuer(session.profile.issuer);
    if (tenant === "coda") {
      const [walletRows, priceRows, userRows] = await Promise.all([
        database.sql`
          SELECT GREATEST(0, w."balance" - COALESCE((
            SELECT SUM(pl."available") FROM "pointLots" pl
            WHERE pl."userId" = w."userId" AND pl."available" > 0 AND pl."expiresAt" IS NOT NULL AND pl."expiresAt" <= now()
          ), 0))::text AS "balance"
          FROM "wallets" w
          WHERE w."userId" = ${session.userId}::uuid
        ` as Promise<{ balance: string }[]>,
        database.sql`
          SELECT mp."modelId", mp."label", mp."mediaType", mp."billingMode", mp."defaultMaxTokens", mp."specs",
                 mp."pricingCategory", mp."pricingGroup", mp."pricingGroupRatio",
                 mp."pricingModelRatio", mp."pricingModelPrice", mp."pricingBillingExpr", mp."pricingPointsPerUsd"::text AS "pricingPointsPerUsd",
                 mp."pricingSyncStatus"
          FROM "modelPrices" mp
          WHERE mp."enabled" = true
            AND mp."pricingSyncStatus" IN ('synced', 'stale')
            AND mp."pricingSourceChannelId" = (SELECT "sourceChannelId" FROM "pricingSyncState" WHERE "id" = 1)
            AND mp."pricingSyncedAt" IS NOT NULL
            AND mp."billingMode" IN ('tokens', 'perCall')
            AND EXISTS (
              SELECT 1 FROM "channels" c
              WHERE c."enabled" = true AND c."models" ? mp."modelId"
            )
          ORDER BY mp."modelId" ASC
        ` as Promise<{
          modelId: string;
          label: string;
          mediaType: "text" | "image" | "video" | "audio" | "music";
          billingMode: "tokens" | "perCall" | "perSecond";
          defaultMaxTokens: number;
          specs: Record<string, unknown>;
          pricingCategory: string | null;
          pricingGroup: string | null;
          pricingGroupRatio: number | null;
          pricingModelRatio: number | null;
          pricingModelPrice: number | null;
          pricingBillingExpr: string | null;
          pricingPointsPerUsd: string | null;
          pricingSyncStatus: string;
        }[]>,
        database.sql`SELECT "status" FROM "users" WHERE "id" = ${session.userId}::uuid` as Promise<{ status: string }[]>,
      ]);
      const protocolByMediaType = {
        text: "openaiChatCompletions", image: "openaiImages", video: "newApiVideoAsync", audio: "openaiSpeech", music: "newApiMusicAsync",
      } as const;
      const modelMetadata: Record<string, SiteModelMetadata> = Object.fromEntries(priceRows.map(row => {
        const { specPricing: _specPricing, ...publicSpecs } = row.specs;
        const type = row.mediaType === "music" ? "audio" : row.mediaType;
        const protocol = protocolByMediaType[row.mediaType];
        // 类型与计费以后台配置为准；同类型的兼容目录只补未声明的能力，显式 specs 优先。
        const { id: _id, label: compatLabel, ...compat } = resolveUpstreamCompatModel(row.modelId);
        const defaults = row.mediaType === "text"
          ? { streaming: true, toolCalls: true }
          : compat.type === type && compat.protocol === protocol ? compat : {};
        const declaredMusic = publicSpecs.music as MusicModelCapabilities | undefined;
        return [row.modelId, {
          ...(row.pricingCategory ? { category: row.pricingCategory } : {}),
          ...(row.pricingGroup ? { group: row.pricingGroup, groups: [row.pricingGroup] } : {}),
          pricing: codaPricing(row),
          modelSpec: {
            ...defaults,
            ...publicSpecs,
            ...(row.mediaType === "text" ? { maxOutputTokens: row.defaultMaxTokens } : {}),
            ...(row.mediaType === "music" ? {
              music: declaredMusic
                ? { ...declaredMusic, sources: { ...declaredMusic.sources, upload: false, work: false } }
                : getDirectMusicCapabilities(row.modelId),
            } : {}),
            id: row.modelId,
            label: row.label === row.modelId && compatLabel ? compatLabel : row.label,
            type,
            protocol,
          },
        }];
      }));
      const balance = walletRows[0]?.balance ?? "0";
      const active = userRows[0]?.status === "active";
      return {
        status: active ? "active" : "disabled",
        plan: { code: "codaPoints", name: "Coda Bot 积分账户" },
        modelIds: priceRows.map(row => row.modelId),
        modelMetadata,
        quota: { unit: "积分", remaining: formatQuotaToPoints(balance), resetAt: null },
        manageUrl: `${sites.ssoOrigin}/sso/`,
        rechargeUrl: `${sites.ssoOrigin}/sso/wallet`,
      };
    }
    const entry = sites.sites.find(item => item.id === tenant);
    if (!entry) throw Object.assign(new Error("登录站点未配置，请重新登录"), { status: 401 });
    if (!entry.identityProvider.entitlement) throw Object.assign(new Error("此站点暂不提供权益信息"), { status: 501 });
    return shapeSiteEntitlement(entry, await entry.identityProvider.entitlement(session.credentials));
  }

  async function authorizeSiteAccess(claims: OidcAccessTokenClaims): Promise<{ session: IdentitySession & { tenant: TenantId }; entitlement: SiteEntitlement }> {
    const entry = sites.sites.find(item => item.id === claims.tenant);
    if (!entry) throw Object.assign(new Error("登录站点未配置，请重新登录"), { status: 401 });
    if (!entry.identityProvider.entitlementWithProfile) {
      const session = await authenticateAccessSession(claims);
      return { session, entitlement: await entitlement(session) };
    }
    const stored = await siteServiceByIssuer(entry.origin).authenticateStoredSession(claims.sid, { verifyProfile: false });
    if (stored.userId !== claims.sub || resolveTenantByIssuer(stored.profile.issuer) !== claims.tenant) {
      throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
    }
    let live: { profile: IdentityProfile; entitlement: SiteEntitlement };
    try {
      live = await entry.identityProvider.entitlementWithProfile(stored.credentials);
    } catch (error) {
      if ((error as { status?: number })?.status === 401) await store.deleteSession(claims.sid);
      throw error;
    }
    if (live.profile.issuer !== stored.profile.issuer || live.profile.subject !== stored.profile.subject) {
      await store.deleteSession(claims.sid);
      throw Object.assign(new Error("登录身份不一致，请重新登录"), { status: 401 });
    }
    return { session: { ...stored, profile: live.profile, tenant: claims.tenant }, entitlement: shapeSiteEntitlement(entry, live.entitlement) };
  }

  async function resolveSiteApiKey(
    session: IdentitySession & { tenant?: TenantId },
    input: { modelId: string; group?: string },
  ): Promise<string> {
    const tenant = session.tenant ?? resolveTenantByIssuer(session.profile.issuer);
    const entry = sites.sites.find(item => item.id === tenant);
    if (entry?.identityProvider.resolveGroupApiKey && session.credentials.siteUserId !== undefined) {
      return entry.identityProvider.resolveGroupApiKey(session.credentials, input);
    }
    return session.credentials.apiKey ?? session.credentials.accessToken;
  }

  return {
    store,
    resolveTenantByIssuer,
    siteServiceByIssuer,
    authenticateSiteSession,
    authenticateAccessSession,
    entitlement,
    authorizeSiteAccess,
    resolveSiteApiKey,
  };
}

export type SessionAccess = ReturnType<typeof createSessionAccess>;
