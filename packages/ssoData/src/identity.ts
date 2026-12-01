import { createIdentityService } from "@coda/identity/service";
import { partnerSessionPrefix } from "@coda/identity/partnerSignature";
import type { OidcAccessTokenClaims } from "@coda/identity/oidc";
import { compileBillingExpr, resolveTaskUsagePricing, resolveTokenPricing } from "@coda/identity/billingExpr";
import { getDirectMusicCapabilities, type MusicModelCapabilities } from "@coda/music";
import { resolveUpstreamCompatModel } from "@coda/providers/compat";
import { declaredEndpointsOf, preferredEndpointFromProtocol } from "@coda/identity/endpoints";
import type {
  IdentityProfile,
  IdentitySession,
  SiteEntitlement,
  SiteEntitlementSource,
  SiteGroupHeaderName,
  SiteModelMetadata,
  SiteModelPricing,
  TenantId,
} from "@coda/identity/types";
import type { ModelCatalogEntry } from "@coda/providers/compat";
import { codaGroupModelId, formatQuotaToPoints, parseCodaModelRef, resolveCodaGroupRatio, scaleExactDecimalRate } from "@coda/billing";
import type { SsoDatabase } from "./database";
import type { SsoSites } from "./sites";
import { resolveGroupEndpointDeclaration } from "./endpointDeclaration";
import {
  applyGroupPolicies,
  readSiteRoutingBundle,
  readTenantPolicyBundle,
  resolveSiteDeclarationState,
  type SiteRoutingBundle,
} from "./groupPolicies";
import { inferRouteEntryMediaType, normalizeSiteRouteEntries, type RouteEntryFact } from "./routeEntries";
import { createSiteGroups } from "./siteGroups";

// 工作台展示价：与 AITREEZ 一致的 积分/百万 Token（= 美元价 × 积分换算比例），未乘分组倍率；实际扣费同样以计费表达式为准。
function scaleRates<T extends Record<string, number | undefined>>(rates: T, scale: number): T {
  return Object.fromEntries(Object.entries(rates).map(([key, value]) => [key, Number((value! * scale).toPrecision(12))])) as T;
}

function codaPricing(row: {
  billingMode: "tokens" | "perCall" | "perSecond";
  billingGroupRatio: number | null;
  originalGroupRatio?: number;
  pricingModelRatio: number | null;
  pricingModelPrice: number | null;
  pricingBillingExpr: string | null;
  pricingInputPer1mText?: string | null;
  pricingOutputPer1mText?: string | null;
  pricingPerCallText: string | null;
  pricingPointsPerUsd: string | null;
}): SiteModelPricing {
  const scale = Number(row.pricingPointsPerUsd ?? 1) || 1;
  const common = {
    currency: "积分",
    ...(row.billingGroupRatio !== null && row.billingGroupRatio !== undefined ? { groupRatio: Number(row.billingGroupRatio) } : {}),
    ...(row.originalGroupRatio !== undefined ? { originalGroupRatio: row.originalGroupRatio } : {}),
  };
  if (row.billingMode === "perCall" && row.pricingBillingExpr) {
    // 任务用量表达式（美元系数）按积分换算后展示各分辨率档的每秒、每次单价；解析失败时不展示价格。
    try {
      const usagePrices = resolveTaskUsagePricing(row.pricingBillingExpr).map(({ base, perSecond, perRequest, ...rest }) => ({
        ...rest,
        ...(base !== undefined ? { base: Number((base * scale).toPrecision(12)) } : {}),
        ...(perSecond !== undefined ? { perSecond: Number((perSecond * scale).toPrecision(12)) } : {}),
        ...(perRequest !== undefined ? { perRequest: Number((perRequest * scale).toPrecision(12)) } : {}),
      }));
      return { quotaType: 1, ...common, usagePrices };
    } catch {
      return { quotaType: 1, ...common };
    }
  }
  if (row.billingMode === "perCall") {
    // 精确基础价已包含积分换算，也覆盖 fixed 表达式，展示与预扣使用同一价格。
    return { quotaType: 1, ...common, callPrice: Number(row.pricingPerCallText) };
  }
  let tokenPrices: SiteModelPricing["tokenPrices"];
  try {
    if (row.pricingBillingExpr) {
      const { base, longContext, timeBased } = resolveTokenPricing(row.pricingBillingExpr);
      tokenPrices = { ...scaleRates(base, scale), ...(longContext ? { longContext: scaleRates(longContext, scale) } : {}), ...(timeBased ? { timeBased } : {}) };
    } else if (row.pricingInputPer1mText && row.pricingOutputPer1mText) {
      const input = Number(row.pricingInputPer1mText);
      const output = Number(row.pricingOutputPer1mText);
      if (Number.isFinite(input) && input > 0 && Number.isFinite(output) && output > 0) {
        tokenPrices = { input, output };
      }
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
  musicDirectSourceEnabled = false,
}: {
  database: SsoDatabase;
  sites: SsoSites;
  codaIssuer: string;
  musicDirectSourceEnabled?: boolean;
}) {
  const directSourceEnabled = musicDirectSourceEnabled === true;
  const store = database.createIdentityStore(sites.siteMap);
  const siteGroups = createSiteGroups(database);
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

  function shapeSiteEntitlement(
    raw: SiteEntitlement,
    declarations: {
      declaredMap: ReadonlyMap<string, ModelCatalogEntry>;
      disabledModels: ReadonlySet<string>;
      declaredModelsOnly: boolean;
    },
  ): SiteEntitlement {
    const { declaredMap, disabledModels, declaredModelsOnly } = declarations;
    const rawMetadata = raw.modelMetadata ?? {};
    const modelIds: string[] = [];
    const modelMetadata: Record<string, SiteModelMetadata> = {};
    // 分组条目（带 upstreamModelId）依附真实模型：真实模型不在权益或被站点声明过滤时一并去掉；能力声明照搬真实模型，不按分组名重新推断类型。
    const variantOf = (id: string) => {
      const upstreamModelId = rawMetadata[id]?.upstreamModelId;
      return upstreamModelId !== undefined && upstreamModelId !== id && rawMetadata[upstreamModelId]?.upstreamModelId === undefined ? upstreamModelId : undefined;
    };
    // 分组条目名称与真实模型相同，不加分组后缀；列表靠分组标题与倍率区分各条目。
    const specs = new Map<string, { id: string; label: string }>();
    for (const rawId of raw.modelIds) {
      const id = rawId.trim();
      if (!id || specs.has(id) || rawMetadata[id]?.upstreamModelId !== undefined) continue;
      if (disabledModels.has(id)) continue;
      const declared = declaredMap.get(id);
      if (declaredModelsOnly && !declared) continue;
      const existing = rawMetadata[id] ?? rawMetadata[rawId];
      const baseSpec = declared ?? resolveUpstreamCompatModel(id, existing);
      const declaredMusic = baseSpec.type === "audio" ? baseSpec.music as MusicModelCapabilities | undefined : undefined;
      const music = baseSpec.type === "audio" && baseSpec.protocol === "newApiMusicAsync"
        ? declaredMusic
          ? {
              ...declaredMusic,
              sources: {
                ...declaredMusic.sources,
                upload: directSourceEnabled && declaredMusic.sources.max > 0 && declaredMusic.sources.upload === true,
                work: false,
              },
            }
          : getDirectMusicCapabilities(id, undefined, { directSourceEnabled })
        : undefined;
      const spec = baseSpec.type === "audio" && baseSpec.protocol === "newApiMusicAsync"
        ? { ...baseSpec, ...(music ? { music } : { music: undefined }) }
        : baseSpec;
      specs.set(id, spec);
      modelMetadata[id] = {
        ...existing,
        modelSpec: spec,
      };
    }
    // 按原顺序输出，分组条目紧跟在真实模型之后。
    const listed = new Set<string>();
    for (const rawId of raw.modelIds) {
      const id = rawId.trim();
      if (!id || listed.has(id)) continue;
      const upstreamModelId = variantOf(id);
      const spec = specs.get(upstreamModelId ?? id);
      if (!spec) continue;
      if (upstreamModelId) {
        const variantSpec = "music" in spec && spec.music && typeof spec.music === "object"
          ? { ...spec, id, music: { ...(spec.music as MusicModelCapabilities), modelId: id } }
          : { ...spec, id };
        modelMetadata[id] = { ...rawMetadata[id], modelSpec: variantSpec };
      }
      listed.add(id);
      modelIds.push(id);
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
      const [walletRows, priceRows, userRows, codaPolicies] = await Promise.all([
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
                 mp."pricingCategory", mp."pricingModelRatio", mp."pricingModelPrice", mp."pricingBillingExpr",
                 mp."pricingInputPer1mText", mp."pricingOutputPer1mText", mp."pricingPerCallText",
                 mp."pricingPointsPerUsd"::text AS "pricingPointsPerUsd", mp."pricingSyncStatus",
                 (bg."id" = mp."billingGroupId") AS "isPrimaryGroup",
                 bg."id" AS "billingGroupId", bg."label" AS "billingGroupLabel", bg."ratio" AS "billingGroupRatio",
                 bg."discountBps" AS "billingGroupDiscountBps",
                 bg."sourceChannelId", bg."upstreamGroupId", bg."sealedApiKey",
                 bg."credentialRevision"::text AS "credentialRevision",
                 bg."bindingRevision"::text AS "bindingRevision",
                 bg."syncStatus" AS "groupSyncStatus",
                 cc."sourceRevision"::text AS "catalogRevision", cc."syncStatus" AS "catalogSyncStatus", cc."lastSuccessAt",
                 cme."supportedProtocols" AS "groupSupportedProtocols",
                 cme."supportedEndpoints" AS "groupSupportedEndpoints"
          FROM "modelPrices" mp
          JOIN "pricingSyncState" ps ON ps."id" = 1
          JOIN "channels" pc ON pc."id" = ps."sourceChannelId"
          JOIN "channelCatalogs" pcc ON pcc."channelId" = pc."id"
          JOIN "modelBillingGroups" mbg ON mbg."modelId" = mp."modelId"
          JOIN "billingGroups" bg ON bg."id" = mbg."billingGroupId"
          JOIN "channels" c ON c."id" = bg."sourceChannelId"
          JOIN "channelCatalogs" cc ON cc."channelId" = c."id"
          LEFT JOIN "channelModelEndpoints" cme ON cme."channelId" = c."id" AND cme."modelId" = mp."modelId"
          WHERE mp."enabled" = true
            AND mp."pricingSyncStatus" IN ('synced', 'stale')
            AND mp."pricingSourceChannelId" = ps."sourceChannelId"
            AND mp."pricingSyncedAt" IS NOT NULL
            AND mp."billingMode" IN ('tokens', 'perCall')
            AND mp."billingGroupReason" IS NULL
            AND pc."enabled" = true
            AND pcc."lastSuccessAt" IS NOT NULL
            AND pcc."syncStatus" IN ('synced', 'stale')
            AND ps."catalogSourceRevision" = pcc."sourceRevision"
            AND bg."ratio" > 0
            AND bg."ratio" <= 1000
            AND bg."upstreamGroupId" IS NOT NULL
            AND length(bg."upstreamGroupId") > 0
            AND bg."sealedApiKey" IS NOT NULL
            AND length(bg."sealedApiKey") > 0
            AND bg."syncStatus" IN ('synced', 'stale')
            AND bg."credentialRevision" IS NOT NULL
            AND bg."credentialRevision" = cc."sourceRevision"
            AND bg."bindingRevision" >= 1
            AND cc."lastSuccessAt" IS NOT NULL
            AND cc."syncStatus" IN ('synced', 'stale')
            AND c."enabled" = true
          ORDER BY mp."modelId" ASC, (bg."id" = mp."billingGroupId") DESC, bg."createdAt" ASC, bg."id" ASC
        ` as Promise<{
          modelId: string;
          label: string;
          mediaType: "text" | "image" | "video" | "audio" | "music";
          billingMode: "tokens" | "perCall" | "perSecond";
          defaultMaxTokens: number;
          specs: Record<string, unknown>;
          pricingCategory: string | null;
          pricingModelRatio: number | null;
          pricingModelPrice: number | null;
          pricingBillingExpr: string | null;
          pricingInputPer1mText: string | null;
          pricingOutputPer1mText: string | null;
          pricingPerCallText: string | null;
          pricingPointsPerUsd: string | null;
          pricingSyncStatus: string;
          isPrimaryGroup: boolean;
          billingGroupId: string;
          billingGroupLabel: string;
          billingGroupRatio: number | null;
          billingGroupDiscountBps: number | null;
          sourceChannelId: string;
          upstreamGroupId: string;
          sealedApiKey: string;
          credentialRevision: string;
          bindingRevision: string;
          groupSyncStatus: string;
          catalogRevision: string;
          catalogSyncStatus: string;
          lastSuccessAt: Date | null;
          groupSupportedProtocols: unknown;
          groupSupportedEndpoints: unknown;
        }[]>,
        database.sql`SELECT "status" FROM "users" WHERE "id" = ${session.userId}::uuid` as Promise<{ status: string }[]>,
        readTenantPolicyBundle(database.sql, "coda"),
      ]);
      const validGroupCache = new Map<string, boolean>();
      const routableRows = priceRows.filter(row => {
        // `<ID>@<UUID>` 一律按分组条目解析（计费与网关同一规则）：真实模型 ID 本身是这种形式的不列，避免请求歧义。
        if (parseCodaModelRef(row.modelId).billingGroupId) return false;
        const ratio = Number(row.billingGroupRatio);
        const effectiveRatioText = resolveCodaGroupRatio(ratio, Number(row.billingGroupDiscountBps)).ratioText;
        if (!row.pricingPointsPerUsd) return false;
        if (row.billingMode === "tokens") {
          if (!row.pricingBillingExpr || !scaleExactDecimalRate(row.pricingInputPer1mText, effectiveRatioText)
            || !scaleExactDecimalRate(row.pricingOutputPer1mText, effectiveRatioText)) return false;
          try { compileBillingExpr(row.pricingBillingExpr); }
          catch { return false; }
        } else if (row.pricingBillingExpr) {
          // 按次模式带表达式即任务用量计价，须能解析出有效单价。
          try { resolveTaskUsagePricing(row.pricingBillingExpr); }
          catch { return false; }
        } else if (!scaleExactDecimalRate(row.pricingPerCallText, effectiveRatioText)) {
          return false;
        }
        const groupKey = row.billingGroupId.toLowerCase();
        const cached = validGroupCache.get(groupKey);
        if (cached !== undefined) return cached;
        const bindingRevNum = Number(row.bindingRevision);
        if (
          !Number.isFinite(ratio) ||
          ratio <= 0 ||
          ratio > 1000 ||
          !row.sourceChannelId ||
          !row.upstreamGroupId?.trim() ||
          !row.sealedApiKey ||
          !row.credentialRevision ||
          !row.bindingRevision ||
          !Number.isSafeInteger(bindingRevNum) ||
          bindingRevNum < 1 ||
          row.credentialRevision !== row.catalogRevision ||
          !["synced", "stale"].includes(row.groupSyncStatus) ||
          !["synced", "stale"].includes(row.catalogSyncStatus) ||
          !row.lastSuccessAt
        ) {
          validGroupCache.set(groupKey, false);
          return false;
        }
        try {
          const aad = `billingGroup:${groupKey}:${row.sourceChannelId.toLowerCase()}:${row.upstreamGroupId}`;
          const apiKey = database.unseal<string>(row.sealedApiKey, aad);
          const ok = typeof apiKey === "string" && apiKey.trim().length > 0;
          validGroupCache.set(groupKey, ok);
          return ok;
        } catch {
          validGroupCache.set(groupKey, false);
          return false;
        }
      });
      const protocolByMediaType = {
        text: "openaiChatCompletions", image: "openaiImages", video: "newApiVideoAsync", audio: "openaiSpeech", music: "newApiMusicAsync",
      } as const;
      // 主分组条目沿用模型 ID，其他分组条目为 `<模型 ID>@<分组 UUID>` 并登记真实模型 ID；列表按分组名称聚合，名称同真实模型。
      const entryIdOf = (row: (typeof routableRows)[number]) =>
        row.isPrimaryGroup ? row.modelId : codaGroupModelId(row.modelId, row.billingGroupId);
      const facts: RouteEntryFact[] = routableRows.map(row => {
        const entryId = entryIdOf(row);
        const groupKey = row.billingGroupId.toLowerCase();
        const {
          specPricing: _specPricing,
          supportedProtocols: rawProtocols,
          supportedEndpoints: _rawEndpoints,
          preferredProtocol: rawPreferred,
          preferredEndpoint: _rawPreferredEndpoint,
          ...publicSpecs
        } = row.specs;
        // 端点声明优先取条目所属分组来源渠道的目录，缺失时回落到定价来源（§8.4），随后交给分组策略合成（§8.2）。
        const declaration = resolveGroupEndpointDeclaration(row.groupSupportedProtocols, row.groupSupportedEndpoints, rawProtocols);
        const declared = declaredEndpointsOf(declaration);
        const type = row.mediaType === "music" ? "audio" : row.mediaType;
        const protocol = protocolByMediaType[row.mediaType];
        const mediaType = inferRouteEntryMediaType(row.modelId, row.mediaType, protocol, declared);
        const modelPreferredEndpoint = row.mediaType === "text" ? preferredEndpointFromProtocol(rawPreferred) : undefined;
        // 类型与计费以后台配置为准；同类型的兼容目录只补未声明的能力，显式 specs 优先。
        const { id: _id, label: compatLabel, ...compat } = resolveUpstreamCompatModel(row.modelId);
        const defaults = row.mediaType === "text"
          ? { streaming: true, toolCalls: true }
          : compat.type === type && compat.protocol === protocol ? compat : {};
        const declaredMusic = publicSpecs.music as MusicModelCapabilities | undefined;
        // 实付倍率含分组折扣；打折时另带折扣前倍率，客户端在列表行内划线显示。
        const discounted = row.billingGroupRatio !== null && row.billingGroupRatio !== undefined
          ? resolveCodaGroupRatio(Number(row.billingGroupRatio), Number(row.billingGroupDiscountBps))
          : null;
        const music = row.mediaType === "music"
          ? declaredMusic
            ? {
                ...declaredMusic,
                sources: {
                  ...declaredMusic.sources,
                  upload: directSourceEnabled && declaredMusic.sources.max > 0 && declaredMusic.sources.upload === true,
                  work: false,
                },
              }
            : getDirectMusicCapabilities(row.modelId, undefined, { directSourceEnabled })
          : undefined;
        const pricing = codaPricing({ ...row, billingGroupRatio: discounted?.ratio ?? null, originalGroupRatio: discounted?.originalGroupRatio });
        const modelSpec = {
          ...defaults,
          ...publicSpecs,
          ...(row.mediaType === "text" ? { maxOutputTokens: row.defaultMaxTokens } : {}),
          ...(music ? { music: entryId !== row.modelId ? { ...music, modelId: entryId } : music } : {}),
          id: entryId,
          label: row.label === row.modelId && compatLabel ? compatLabel : row.label,
          type,
          protocol,
        };
        return {
          tenant: "coda" as const,
          entryId,
          upstreamModelId: row.modelId,
          groupKey,
          groupLabel: row.billingGroupLabel,
          isPrimary: row.isPrimaryGroup,
          ...(discounted ? { ratio: discounted.ratio } : {}),
          mediaType,
          ...(declared.length ? { declaredEndpoints: declared } : {}),
          ...(modelPreferredEndpoint ? { modelPreferredEndpoint } : {}),
          modelSpec,
          pricing,
          metadata: {
            // 客户端按 category 聚合列表；Coda 的展示分类与计费分组使用同一本地名称。
            category: row.billingGroupLabel,
            group: row.billingGroupLabel,
            groups: [row.billingGroupLabel],
            ...(entryId !== row.modelId ? { upstreamModelId: row.modelId } : {}),
            pricing,
            modelSpec,
          },
        };
      });
      const balance = walletRows[0]?.balance ?? "0";
      const active = userRows[0]?.status === "active";
      return applyGroupPolicies(
        {
          status: active ? "active" : "disabled",
          plan: { code: "codaPoints", name: "Coda Bot 积分账户" },
          modelIds: [],
          modelMetadata: {},
          quota: { unit: "积分", remaining: formatQuotaToPoints(balance), resetAt: null },
          manageUrl: `${sites.ssoOrigin}/sso/`,
          rechargeUrl: `${sites.ssoOrigin}/sso/wallet`,
        },
        facts,
        codaPolicies.groupPolicies,
        { modelPolicies: codaPolicies.groupModelPolicies },
      ).entitlement;
    }
    const entry = sites.sites.find(item => item.id === tenant);
    if (!entry) throw Object.assign(new Error("登录站点未配置，请重新登录"), { status: 401 });
    if (!entry.identityProvider.entitlement) throw Object.assign(new Error("此站点暂不提供权益信息"), { status: 501 });
    const [raw, bundle] = await Promise.all([
      entry.identityProvider.entitlement(session.credentials),
      readSiteRoutingBundle(database.sql, entry.id),
    ]);
    return siteEntitlementView(entry, raw, bundle).entitlement;
  }

  // 站点权益对外视图：先后台记录分组、模型与站点上限观察目录，再结合站点模型声明与两级分组策略合成。
  // 站点上限只进观察记录，在此剥离，不进入对外权益。
  function siteEntitlementView(entry: SsoSites["sites"][number], source: SiteEntitlementSource, bundle: SiteRoutingBundle) {
    const { codaUsableGroups, ...raw } = source;
    siteGroups.record(entry.id, raw, codaUsableGroups);
    const declarationState = resolveSiteDeclarationState(entry, bundle);
    const shaped = shapeSiteEntitlement(raw, declarationState);
    const applied = applyGroupPolicies(shaped, normalizeSiteRouteEntries(shaped, entry.id), bundle.groupPolicies, {
      modelPolicies: bundle.groupModelPolicies,
    });
    return {
      entitlement: applied.entitlement,
      policyRevisions: applied.policyRevisions,
      groupHeaders: declarationState.groupHeaders,
    };
  }

  async function authorizeSiteAccess(claims: OidcAccessTokenClaims): Promise<{
    session: IdentitySession & { tenant: TenantId };
    entitlement: SiteEntitlement;
    policyRevisions: Map<string, string>;
    groupHeaders: SiteGroupHeaderName[];
  }> {
    const entry = sites.sites.find(item => item.id === claims.tenant);
    if (!entry) throw Object.assign(new Error("登录站点未配置，请重新登录"), { status: 401 });
    if (!entry.identityProvider.entitlementWithProfile) {
      const session = await authenticateAccessSession(claims);
      if (!entry.identityProvider.entitlement) throw Object.assign(new Error("此站点暂不提供权益信息"), { status: 501 });
      const [raw, bundle] = await Promise.all([
        entry.identityProvider.entitlement(session.credentials),
        readSiteRoutingBundle(database.sql, entry.id),
      ]);
      const applied = siteEntitlementView(entry, raw, bundle);
      return {
        session,
        entitlement: applied.entitlement,
        policyRevisions: applied.policyRevisions,
        groupHeaders: applied.groupHeaders,
      };
    }
    const stored = await siteServiceByIssuer(entry.origin).authenticateStoredSession(claims.sid, { verifyProfile: false });
    if (stored.userId !== claims.sub || resolveTenantByIssuer(stored.profile.issuer) !== claims.tenant) {
      throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
    }
    let live: { profile: IdentityProfile; entitlement: SiteEntitlementSource };
    let bundle: SiteRoutingBundle;
    try {
      [live, bundle] = await Promise.all([
        entry.identityProvider.entitlementWithProfile(stored.credentials),
        readSiteRoutingBundle(database.sql, entry.id),
      ]);
    } catch (error) {
      if ((error as { status?: number })?.status === 401) await store.deleteSession(claims.sid);
      throw error;
    }
    if (live.profile.issuer !== stored.profile.issuer || live.profile.subject !== stored.profile.subject) {
      await store.deleteSession(claims.sid);
      throw Object.assign(new Error("登录身份不一致，请重新登录"), { status: 401 });
    }
    const applied = siteEntitlementView(entry, live.entitlement, bundle);
    return {
      session: { ...stored, profile: live.profile, tenant: claims.tenant },
      entitlement: applied.entitlement,
      policyRevisions: applied.policyRevisions,
      groupHeaders: applied.groupHeaders,
    };
  }

  async function resolveSiteApiKey(
    session: IdentitySession & { tenant?: TenantId },
    input: { modelId: string; group?: string },
  ): Promise<string> {
    // 伙伴会话（`pts_`）原样返回，由网关 siteAuth 按 S2S 签名 + `X-Partner-Session` 派发（不会作为 Bearer 发出）；
    // 也不走按分组查找或创建 `sk-` 的令牌桥。
    if (session.credentials.accessToken.startsWith(partnerSessionPrefix)) return session.credentials.accessToken;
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
