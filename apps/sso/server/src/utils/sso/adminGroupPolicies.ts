import { codaGroupModelId } from "@coda/billing";
import { declaredEndpointsOf, orderEndpointTypes, preferredEndpointFromProtocol } from "@coda/identity/endpoints";
import { parsePublicSitePricing, type PublicSitePricingSnapshot } from "@coda/identity/newApi";
import { readResponseTextLimited } from "@coda/identity/oidc";
import { endpointTypes, type EndpointType, type PreferredEndpoint, type RouteEntryMediaType, type SiteId, type SiteModelCatalog, type TenantId } from "@coda/identity/types";
import { resolveUpstreamCompatModel } from "@coda/providers/compat";
import { resolveGroupEndpointDeclaration } from "@coda/sso-data/endpointDeclaration";
import {
  isDefaultGroupModelPolicy,
  isDefaultGroupPolicy,
  parseRouteGroupModelPolicyRow,
  parseRouteGroupPolicyRow,
  readSiteRoutingBundle,
  readTenantPolicyBundle,
  resolveSiteDeclarationState,
  type RawRouteGroupModelPolicyRow,
  type RawRouteGroupPolicyRow,
  type RouteGroupModelPolicy,
  type RouteGroupPolicy,
} from "@coda/sso-data/groupPolicies";
import { inferRouteEntryMediaType } from "@coda/sso-data/routeEntries";
import { writeAudit } from "@/utils/sso/adminActor";
import { getCatalogGroupModelIds, normalizeFullCatalog, type BillingGroupSyncStatus } from "@/utils/sso/adminCatalog";
import type { AdminContext, AdminSaveInput } from "@/utils/sso/adminContext";
import { groupPolicySaveSchema, uuidSchema } from "@/utils/sso/adminSchemas";
import { createSafeOutboundFetch, type SsoDatabase } from "@/utils/sso/database";
import type { SsoSites } from "@coda/sso-data/sites";

export type EndpointDeclarationSource = "channel" | "pricing" | "observed" | "model";

export type GroupPolicyView = {
  hidden: boolean;
  endpointMode: "inherit" | "restrict" | "override";
  endpoints: EndpointType[];
  preferredEndpoint: PreferredEndpoint | null;
  modelFilterMode: "all" | "allow" | "deny";
  modelFilter: string[];
  note: string | null;
  revision: string;
  updatedAt: string | null;
  isDefault: boolean;
};

export type GroupModelPolicyView = {
  modelId: string;
  hidden: boolean;
  endpointMode: "inherit" | "restrict" | "override";
  endpoints: EndpointType[];
  preferredEndpoint: PreferredEndpoint | null;
  revision: string;
  updatedAt: string | null;
  isDefault: boolean;
};

export type GroupModelSummary = {
  entryId: string;
  modelId: string;
  label: string;
  mediaType: RouteEntryMediaType;
  isPrimary: boolean;
  declaredEndpoints: EndpointType[];
  declarationSource: EndpointDeclarationSource | "none";
  modelPreferredEndpoint: PreferredEndpoint | null;
  observedLastSeenAt?: string | null;
  modelPolicy: GroupModelPolicyView;
};

const endpointTypeSet: ReadonlySet<string> = new Set(endpointTypes);

export function toGroupPolicyView(policy: RouteGroupPolicy | undefined): GroupPolicyView {
  if (!policy) {
    return {
      hidden: false,
      endpointMode: "inherit",
      endpoints: [],
      preferredEndpoint: null,
      modelFilterMode: "all",
      modelFilter: [],
      note: null,
      revision: "0",
      updatedAt: null,
      isDefault: true,
    };
  }
  return {
    hidden: policy.hidden,
    endpointMode: policy.endpointMode,
    endpoints: policy.endpoints,
    preferredEndpoint: policy.preferredEndpoint,
    modelFilterMode: policy.modelFilterMode,
    modelFilter: policy.modelFilter,
    note: policy.note,
    revision: policy.revision,
    updatedAt: policy.updatedAt ? policy.updatedAt.toISOString() : null,
    isDefault: isDefaultGroupPolicy(policy),
  };
}

export function toGroupModelPolicyView(modelId: string, policy: RouteGroupModelPolicy | undefined): GroupModelPolicyView {
  if (!policy) {
    return {
      modelId,
      hidden: false,
      endpointMode: "inherit",
      endpoints: [],
      preferredEndpoint: null,
      revision: "0",
      updatedAt: null,
      isDefault: true,
    };
  }
  return {
    modelId: policy.modelId,
    hidden: policy.hidden,
    endpointMode: policy.endpointMode,
    endpoints: policy.endpoints,
    preferredEndpoint: policy.preferredEndpoint,
    revision: policy.revision,
    updatedAt: policy.updatedAt ? policy.updatedAt.toISOString() : null,
    isDefault: isDefaultGroupModelPolicy(policy),
  };
}

// ACT: 站点公开 `/api/pricing` 只用于后台展示倍率、coda_usable_groups 与补充未观察模型，进程内缓存 30 秒；失败静默降级至 siteGroupModels，站点上限降级为 siteUsableGroups 观察记录。
const sitePricingCache = new Map<SiteId, { at: number; value: PublicSitePricingSnapshot | null }>();

export async function fetchSitePublicPricing(site: SsoSites["sites"][number], fresh = false): Promise<PublicSitePricingSnapshot | null> {
  const cached = sitePricingCache.get(site.id);
  if (!fresh && cached && Date.now() - cached.at < 30_000) return cached.value;
  let value: PublicSitePricingSnapshot | null = null;
  try {
    const safeFetch = createSafeOutboundFetch([site.origin], 8 * 1024 * 1024, { timeoutMs: 4000 });
    const response = await safeFetch(`${site.origin}/api/pricing`, {
      method: "GET",
      headers: { Accept: "application/json" },
      signal: AbortSignal.timeout(4000),
    });
    if (response.ok) {
      const text = await readResponseTextLimited(response, 8 * 1024 * 1024);
      value = parsePublicSitePricing(JSON.parse(text));
    }
  } catch {
    value = null;
  }
  sitePricingCache.set(site.id, { at: Date.now(), value });
  return value;
}

const sourcePriority: Readonly<Record<EndpointDeclarationSource, number>> = {
  channel: 4,
  observed: 3,
  model: 2,
  pricing: 1,
};

function summarizeUpstreamEndpoints(models: readonly GroupModelSummary[]) {
  const byEndpoint: Record<string, { count: number; source: EndpointDeclarationSource }> = {};
  const all = new Set<EndpointType>();
  for (const model of models) {
    if (model.declarationSource === "none") continue;
    for (const ep of model.declaredEndpoints) {
      all.add(ep);
      const prev = byEndpoint[ep];
      if (!prev) {
        byEndpoint[ep] = { count: 1, source: model.declarationSource };
      } else {
        prev.count += 1;
        if (sourcePriority[model.declarationSource] > sourcePriority[prev.source]) {
          prev.source = model.declarationSource;
        }
      }
    }
  }
  return { endpoints: orderEndpointTypes(all), byEndpoint };
}

function listGroupModelPoliciesView(map: ReadonlyMap<string, RouteGroupModelPolicy> | undefined): GroupModelPolicyView[] {
  if (!map?.size) return [];
  return [...map.values()]
    .sort((a, b) => a.modelId.localeCompare(b.modelId))
    .map(item => toGroupModelPolicyView(item.modelId, item));
}

export async function readAdminGroupPolicies(ctx: AdminContext, rawTenant?: TenantId) {
  const tenant: TenantId = rawTenant ?? "coda";
  const { sql, sites } = ctx;

  if (tenant === "coda") {
    const [groupRows, channelRows, policyBundle, modelRows] = await Promise.all([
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
      readTenantPolicyBundle(sql, "coda"),
      sql`
        SELECT mbg."billingGroupId", mp."modelId", mp."label", mp."mediaType", mp."enabled", mp."specs",
               (mbg."billingGroupId" = mp."billingGroupId") AS "isPrimary",
               cme."supportedProtocols" AS "groupSupportedProtocols",
               cme."supportedEndpoints" AS "groupSupportedEndpoints"
        FROM "modelBillingGroups" mbg
        JOIN "modelPrices" mp ON mp."modelId" = mbg."modelId"
        JOIN "billingGroups" bg ON bg."id" = mbg."billingGroupId"
        LEFT JOIN "channelModelEndpoints" cme ON cme."channelId" = bg."sourceChannelId" AND cme."modelId" = mp."modelId"
        WHERE mp."enabled" = true
        ORDER BY mp."modelId" ASC
      ` as Promise<{
        billingGroupId: string;
        modelId: string;
        label: string;
        mediaType: "text" | "image" | "video" | "audio" | "music";
        enabled: boolean;
        specs: Record<string, unknown>;
        isPrimary: boolean;
        groupSupportedProtocols: unknown;
        groupSupportedEndpoints: unknown;
      }[]>,
    ]);

    const { groupPolicies, groupModelPolicies } = policyBundle;
    const modelsByGroup = new Map<string, GroupModelSummary[]>();
    for (const m of modelRows) {
      const groupKey = m.billingGroupId.toLowerCase();
      const hasChannelDecl = (Array.isArray(m.groupSupportedEndpoints) && m.groupSupportedEndpoints.length > 0)
        || (Array.isArray(m.groupSupportedProtocols) && m.groupSupportedProtocols.length > 0);
      const declaration = resolveGroupEndpointDeclaration(
        m.groupSupportedProtocols,
        m.groupSupportedEndpoints,
        m.specs?.supportedProtocols,
      );
      const declared = declaredEndpointsOf(declaration);
      const declarationSource: EndpointDeclarationSource | "none" = !declared.length
        ? "none"
        : hasChannelDecl ? "channel" : "pricing";
      const entryId = m.isPrimary ? m.modelId : codaGroupModelId(m.modelId, groupKey);
      const mediaType = inferRouteEntryMediaType(m.modelId, m.mediaType, undefined, declared);
      const modelPreferredEndpoint = m.mediaType === "text"
        ? (preferredEndpointFromProtocol(m.specs?.preferredProtocol) ?? null)
        : null;
      const modelPolicy = toGroupModelPolicyView(m.modelId, groupModelPolicies.get(groupKey)?.get(m.modelId));
      const list = modelsByGroup.get(groupKey) ?? [];
      list.push({
        entryId,
        modelId: m.modelId,
        label: m.label,
        mediaType,
        isPrimary: m.isPrimary,
        declaredEndpoints: declared,
        declarationSource,
        modelPreferredEndpoint,
        modelPolicy,
      });
      modelsByGroup.set(groupKey, list);
    }

    const items = groupRows.map(row => {
      const groupKey = row.id.toLowerCase();
      const assignedCount = Number(row.assignedModelCount ?? 0);
      const normalizedCatalog = row.catalog ? normalizeFullCatalog(row.catalog) : null;
      const catalogModelIds = normalizedCatalog && row.upstreamGroupId
        ? getCatalogGroupModelIds(normalizedCatalog, row.upstreamGroupId)
        : [];
      const groupModelMap = groupModelPolicies.get(groupKey);
      let models = modelsByGroup.get(groupKey) ?? [];
      if (assignedCount === 0 && catalogModelIds.length && normalizedCatalog) {
        models = catalogModelIds.map(modelId => {
          const catMeta = normalizedCatalog.modelMetadata[modelId];
          const declared = declaredEndpointsOf(catMeta);
          const compat = resolveUpstreamCompatModel(modelId);
          return {
            entryId: codaGroupModelId(modelId, groupKey),
            modelId,
            label: compat.label || modelId,
            mediaType: inferRouteEntryMediaType(modelId, compat.type, compat.protocol, declared),
            isPrimary: false,
            declaredEndpoints: declared,
            declarationSource: declared.length ? ("channel" as const) : ("none" as const),
            modelPreferredEndpoint: null,
            modelPolicy: toGroupModelPolicyView(modelId, groupModelMap?.get(modelId)),
          };
        });
      }
      const modelPolicies = listGroupModelPoliciesView(groupModelMap);
      return {
        id: groupKey,
        tenant: "coda" as const,
        groupKey,
        label: row.label,
        ratio: row.ratio === null ? null : Number(row.ratio),
        discountBps: Number(row.discountBps),
        sourceChannelId: row.sourceChannelId ? row.sourceChannelId.toLowerCase() : null,
        channelName: row.channelName ?? null,
        upstreamGroupId: row.upstreamGroupId ?? null,
        modelCount: assignedCount > 0 ? assignedCount : catalogModelIds.length,
        syncStatus: row.syncStatus,
        syncError: row.syncError ?? null,
        createdAt: row.createdAt.toISOString(),
        updatedAt: row.updatedAt.toISOString(),
        policy: toGroupPolicyView(groupPolicies.get(groupKey)),
        modelPolicies,
        activeModelOverrideCount: modelPolicies.filter(item => item.hidden).length,
        upstreamEndpoints: summarizeUpstreamEndpoints(models),
        models,
      };
    });

    return {
      tenant: "coda" as const,
      items,
      channels: channelRows.map(row => ({ id: row.id.toLowerCase(), name: row.name, enabled: row.enabled })),
    };
  }

  const site = sites.sites.find(item => item.id === tenant);
  if (!site) throw Object.assign(new Error("不支持的站点租户"), { status: 400 });

  const [seenRows, observedModelRows, ceilingRows, routingBundle, pricing] = await Promise.all([
    sql`
      SELECT "groupId", "firstSeenAt", "lastSeenAt"
      FROM "siteGroups"
      WHERE "tenant" = ${tenant}
      ORDER BY "groupId" ASC
      LIMIT 1000
    ` as Promise<{ groupId: string; firstSeenAt: Date; lastSeenAt: Date }[]>,
    sql`
      SELECT "groupId", "modelId", to_jsonb("declaredEndpoints") AS "declaredEndpoints", "lastSeenAt"
      FROM "siteGroupModels"
      WHERE "tenant" = ${tenant}
      ORDER BY "groupId" ASC, "modelId" ASC
      LIMIT 20000
    ` as Promise<{ groupId: string; modelId: string; declaredEndpoints: unknown; lastSeenAt: Date }[]>,
    sql`
      SELECT to_jsonb("codaUsableGroups") AS "codaUsableGroups", "observedAt"
      FROM "siteUsableGroups"
      WHERE "tenant" = ${tenant}
    ` as Promise<{ codaUsableGroups: unknown; observedAt: Date }[]>,
    readSiteRoutingBundle(sql, site.id),
    fetchSitePublicPricing(site),
  ]);

  const declarationState = resolveSiteDeclarationState(site, routingBundle);
  const seenMap = new Map(seenRows.map(row => [row.groupId, row]));
  const observedByGroup = new Map<string, Map<string, { declaredEndpoints: EndpointType[]; lastSeenAt: Date }>>();
  for (const row of observedModelRows) {
    const eps = Array.isArray(row.declaredEndpoints)
      ? orderEndpointTypes(row.declaredEndpoints.filter((e): e is EndpointType => typeof e === "string" && endpointTypeSet.has(e)))
      : [];
    let inner = observedByGroup.get(row.groupId);
    if (!inner) {
      inner = new Map();
      observedByGroup.set(row.groupId, inner);
    }
    inner.set(row.modelId, { declaredEndpoints: eps, lastSeenAt: row.lastSeenAt });
  }

  // 公开价格不可用时，站点上限回退为站点登录态返回并记入 siteUsableGroups 的 coda_usable_groups（只作后台展示，不作授权或计费输入）。
  // 不用 siteGroups 推断：它记的是权益里出现过的分组，可能含站点上限之外的分组。没有可靠记录时为 unknown。
  const ceilingRow = pricing ? undefined : ceilingRows[0];
  const observedCeiling = ceilingRow && (ceilingRow.codaUsableGroups === null || Array.isArray(ceilingRow.codaUsableGroups))
    ? {
        codaUsableGroups: Array.isArray(ceilingRow.codaUsableGroups)
          ? ceilingRow.codaUsableGroups.filter((group): group is string => typeof group === "string")
          : null,
        observedAt: ceilingRow.observedAt.toISOString(),
      }
    : null;
  const ceilingGroups = pricing ? pricing.codaUsableGroups : observedCeiling?.codaUsableGroups ?? null;
  const usableSet = ceilingGroups ? new Set(ceilingGroups) : null;
  const pricingMap = new Map((pricing?.groups ?? []).map(group => [group.groupId, group]));
  const allKeys = new Set<string>([
    ...pricingMap.keys(),
    ...(observedCeiling?.codaUsableGroups ?? []),
    ...seenMap.keys(),
    ...observedByGroup.keys(),
    ...routingBundle.groupPolicies.keys(),
  ]);

  const sortedKeys = [...allKeys].sort((left, right) => {
    if (usableSet) {
      const leftAllowed = usableSet.has(left) ? 0 : 1;
      const rightAllowed = usableSet.has(right) ? 0 : 1;
      if (leftAllowed !== rightAllowed) return leftAllowed - rightAllowed;
    }
    return left.localeCompare(right);
  });

  const items = sortedKeys.map(groupKey => {
    const pricingGroup = pricingMap.get(groupKey);
    const seen = seenMap.get(groupKey);
    const obsMap = observedByGroup.get(groupKey);
    const groupModelMap = routingBundle.groupModelPolicies.get(groupKey);
    const policy = routingBundle.groupPolicies.get(groupKey);
    const siteCeiling: "allowed" | "blocked" | "unrestricted" | "unknown" = !pricing && !observedCeiling
      ? "unknown"
      : !usableSet
        ? "unrestricted"
        : usableSet.has(groupKey)
          ? "allowed"
          : "blocked";

    const mergedModelIds = [...new Set([
      ...(pricingGroup?.modelIds ?? []),
      ...(obsMap ? obsMap.keys() : []),
    ])].sort((a, b) => a.localeCompare(b));

    let latestObservedAt: Date | null = seen?.lastSeenAt ?? null;
    if (obsMap) {
      for (const obs of obsMap.values()) {
        if (!latestObservedAt || obs.lastSeenAt.getTime() > latestObservedAt.getTime()) {
          latestObservedAt = obs.lastSeenAt;
        }
      }
    }

    const models: GroupModelSummary[] = mergedModelIds
      .filter(modelId => {
        if (declarationState.disabledModels.has(modelId)) return false;
        if (declarationState.declaredModelsOnly && !declarationState.declaredMap.has(modelId)) return false;
        return true;
      })
      .map(modelId => {
        const obs = obsMap?.get(modelId);
        const pricingEndpoints = pricing?.modelEndpoints[modelId] ?? [];
        const declaredEndpoints = obs?.declaredEndpoints.length
          ? obs.declaredEndpoints
          : pricingEndpoints;
        const declarationSource: EndpointDeclarationSource | "none" = obs?.declaredEndpoints.length
          ? "observed"
          : pricingEndpoints.length
            ? "model"
            : "none";
        const declaredSpec = declarationState.declaredMap.get(modelId);
        const baseSpec = declaredSpec ?? resolveUpstreamCompatModel(modelId, { group: groupKey });
        return {
          entryId: `${modelId}@${encodeURIComponent(groupKey)}`,
          modelId,
          label: baseSpec.label || modelId,
          mediaType: inferRouteEntryMediaType(modelId, baseSpec.type, baseSpec.protocol, declaredEndpoints),
          isPrimary: false,
          declaredEndpoints,
          declarationSource,
          modelPreferredEndpoint: null,
          observedLastSeenAt: obs ? obs.lastSeenAt.toISOString() : null,
          modelPolicy: toGroupModelPolicyView(modelId, groupModelMap?.get(modelId)),
        };
      });

    const modelPolicies = listGroupModelPoliciesView(groupModelMap);
    return {
      id: `${tenant}:${groupKey}`,
      tenant,
      groupKey,
      ratio: pricingGroup?.ratio ?? null,
      subscriptionOnly: pricingGroup?.subscriptionOnly ?? false,
      siteCeiling,
      siteCeilingObservedAt: observedCeiling?.observedAt ?? null,
      modelCount: pricingGroup || (obsMap && obsMap.size > 0) ? models.length : null,
      firstSeenAt: seen ? seen.firstSeenAt.toISOString() : null,
      lastSeenAt: latestObservedAt ? latestObservedAt.toISOString() : null,
      policy: toGroupPolicyView(policy),
      modelPolicies,
      activeModelOverrideCount: modelPolicies.filter(item => item.hidden).length,
      upstreamEndpoints: summarizeUpstreamEndpoints(models),
      models,
    };
  });

  return {
    tenant,
    loginMode: site.loginMode,
    pricingAvailable: Boolean(pricing),
    codaUsableGroups: ceilingGroups,
    siteSettings: {
      tenant: site.id,
      groupHeaders: declarationState.groupHeaders,
      declaredModelsOnly: declarationState.declaredModelsOnly,
      revision: routingBundle.settings?.revision ?? "0",
      updatedAt: routingBundle.settings?.updatedAt ? routingBundle.settings.updatedAt.toISOString() : null,
    },
    items,
  };
}

// 端点只按分组配置：单模型策略只保存 hidden，端点字段一律写回继承，顺带清除库内旧的单模型端点覆盖。
function validateModelOverrideItem(raw: { modelId: string; hidden: boolean }) {
  return {
    modelId: raw.modelId.trim(),
    hidden: raw.hidden === true,
    endpointMode: "inherit" as const,
    endpoints: [] as EndpointType[],
    preferredEndpoint: null,
  };
}

function sameModelPolicyFields(
  a: Pick<RouteGroupModelPolicy, "hidden" | "endpointMode" | "endpoints" | "preferredEndpoint">,
  b: Pick<RouteGroupModelPolicy, "hidden" | "endpointMode" | "endpoints" | "preferredEndpoint">,
): boolean {
  return (
    a.hidden === b.hidden &&
    a.endpointMode === b.endpointMode &&
    a.preferredEndpoint === b.preferredEndpoint &&
    a.endpoints.length === b.endpoints.length &&
    a.endpoints.every((ep, idx) => ep === b.endpoints[idx])
  );
}

async function readGroupModelPolicyRows(
  tx: SsoDatabase["sql"],
  tenant: TenantId,
  groupKey: string,
  forUpdate: boolean,
): Promise<Map<string, RouteGroupModelPolicy>> {
  const rows = (forUpdate
    ? await tx`
        SELECT "tenant", "groupKey", "modelId", "hidden", "endpointMode",
               to_jsonb("endpoints") AS "endpoints",
               "preferredEndpoint", "revision"::text AS "revision", "updatedAt"
        FROM "routeGroupModelPolicies"
        WHERE "tenant" = ${tenant} AND "groupKey" = ${groupKey}
        ORDER BY "modelId" ASC
        FOR UPDATE
      `
    : await tx`
        SELECT "tenant", "groupKey", "modelId", "hidden", "endpointMode",
               to_jsonb("endpoints") AS "endpoints",
               "preferredEndpoint", "revision"::text AS "revision", "updatedAt"
        FROM "routeGroupModelPolicies"
        WHERE "tenant" = ${tenant} AND "groupKey" = ${groupKey}
        ORDER BY "modelId" ASC
      `) as RawRouteGroupModelPolicyRow[];
  const map = new Map<string, RouteGroupModelPolicy>();
  for (const row of rows) {
    const parsed = parseRouteGroupModelPolicyRow(row);
    map.set(parsed.modelId, parsed);
  }
  return map;
}

export async function saveGroupPolicy(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
  const input = groupPolicySaveSchema.parse(rawInput);
  const { tenant } = input;
  const groupKey = tenant === "coda" ? uuidSchema.parse(input.groupKey) : input.groupKey;
  const billingGroupId = tenant === "coda" ? groupKey : null;

  if (tenant === "coda") {
    const groupRows = await tx`
      SELECT "id" FROM "billingGroups" WHERE "id" = ${groupKey}::uuid FOR SHARE
    ` as { id: string }[];
    if (!groupRows[0]) {
      throw Object.assign(new Error("目标计费分组不存在或已被删除"), { status: 404 });
    }
  }

  const existingRows = await tx`
    SELECT "tenant", "groupKey", "billingGroupId", "hidden", "endpointMode",
           to_jsonb("endpoints") AS "endpoints",
           "preferredEndpoint", "modelFilterMode",
           to_jsonb("modelFilter") AS "modelFilter",
           "note", "revision"::text AS "revision", "updatedAt"
    FROM "routeGroupPolicies"
    WHERE "tenant" = ${tenant} AND "groupKey" = ${groupKey}
    FOR UPDATE
  ` as RawRouteGroupPolicyRow[];
  const existing = existingRows[0] ? parseRouteGroupPolicyRow(existingRows[0]) : undefined;
  const existingModels = existing ? await readGroupModelPolicyRows(tx, tenant, groupKey, true) : new Map<string, RouteGroupModelPolicy>();
  const currentRevision = existing ? existing.revision : "0";

  if (input.expectedRevision !== undefined && input.expectedRevision !== currentRevision) {
    throw Object.assign(new Error("该分组策略已被其他操作更新，请刷新后重试"), { status: 409 });
  }

  const activeModelSummary = (map: ReadonlyMap<string, RouteGroupModelPolicy>) =>
    [...map.values()]
      .filter(item => !isDefaultGroupModelPolicy(item))
      .sort((a, b) => a.modelId.localeCompare(b.modelId))
      .slice(0, 32)
      .map(item => ({
        modelId: item.modelId,
        hidden: item.hidden,
        endpointMode: item.endpointMode,
        endpoints: item.endpoints,
        preferredEndpoint: item.preferredEndpoint,
        revision: item.revision,
      }));

  const beforeActiveModels = activeModelSummary(existingModels);
  const beforeSummary = existing
    ? {
        hidden: existing.hidden,
        endpointMode: existing.endpointMode,
        endpoints: existing.endpoints,
        preferredEndpoint: existing.preferredEndpoint,
        modelFilterMode: existing.modelFilterMode,
        modelFilterCount: existing.modelFilter.length,
        modelOverrideCount: [...existingModels.values()].filter(item => !isDefaultGroupModelPolicy(item)).length,
        ...(beforeActiveModels.length ? { modelOverrides: beforeActiveModels } : {}),
        note: existing.note,
        revision: existing.revision,
      }
    : null;

  if (input.action === "reset") {
    let saved: RouteGroupPolicy | undefined;
    if (existing) {
      const updatedRows = await tx`
        UPDATE "routeGroupPolicies"
        SET "hidden" = false,
            "endpointMode" = 'inherit',
            "endpoints" = '{}'::text[],
            "preferredEndpoint" = NULL,
            "modelFilterMode" = 'all',
            "modelFilter" = '{}'::text[],
            "note" = NULL,
            "revision" = "revision" + 1,
            "updatedAt" = now()
        WHERE "tenant" = ${tenant} AND "groupKey" = ${groupKey}
        RETURNING "tenant", "groupKey", "billingGroupId", "hidden", "endpointMode",
                  to_jsonb("endpoints") AS "endpoints",
                  "preferredEndpoint", "modelFilterMode",
                  to_jsonb("modelFilter") AS "modelFilter",
                  "note", "revision"::text AS "revision", "updatedAt"
      ` as RawRouteGroupPolicyRow[];
      saved = parseRouteGroupPolicyRow(updatedRows[0]!);
      // 子表原地恢复默认并递增 revision，严禁 DELETE 以防版本号回退 ABA。
      await tx`
        UPDATE "routeGroupModelPolicies"
        SET "hidden" = false,
            "endpointMode" = 'inherit',
            "endpoints" = '{}'::text[],
            "preferredEndpoint" = NULL,
            "revision" = "revision" + 1,
            "updatedAt" = now()
        WHERE "tenant" = ${tenant}
          AND "groupKey" = ${groupKey}
          AND ("hidden" = true OR "endpointMode" <> 'inherit' OR "preferredEndpoint" IS NOT NULL)
      `;
    }
    if (tenant !== "coda") {
      await tx`
        UPDATE "siteGroups" SET "hidden" = false, "updatedAt" = now()
        WHERE "tenant" = ${tenant} AND "groupId" = ${groupKey}
      `;
    }
    const updatedModels = existing ? await readGroupModelPolicyRows(tx, tenant, groupKey, false) : new Map<string, RouteGroupModelPolicy>();
    await writeAudit(tx, {
      actorId,
      targetType: "routeGroupPolicy",
      targetId: `${tenant}:${groupKey}`,
      beforeSummary,
      afterSummary: { reset: true, revision: saved ? saved.revision : "0" },
      ip,
    });
    return {
      id: tenant === "coda" ? groupKey : `${tenant}:${groupKey}`,
      tenant,
      groupKey,
      policy: toGroupPolicyView(saved),
      modelPolicies: listGroupModelPoliciesView(updatedModels),
    };
  }

  if (input.action === "saveModel" || input.action === "resetModel") {
    const savedParentRows = await tx`
      INSERT INTO "routeGroupPolicies" ("tenant", "groupKey", "billingGroupId")
      VALUES (${tenant}, ${groupKey}, ${billingGroupId}::uuid)
      ON CONFLICT ("tenant", "groupKey") DO UPDATE
      SET "revision" = "routeGroupPolicies"."revision" + 1,
          "updatedAt" = now()
      RETURNING "tenant", "groupKey", "billingGroupId", "hidden", "endpointMode",
                to_jsonb("endpoints") AS "endpoints",
                "preferredEndpoint", "modelFilterMode",
                to_jsonb("modelFilter") AS "modelFilter",
                "note", "revision"::text AS "revision", "updatedAt"
    ` as RawRouteGroupPolicyRow[];
    const savedParent = parseRouteGroupPolicyRow(savedParentRows[0]!);
    if (input.action === "resetModel") {
      if (existingModels.has(input.modelId)) {
        await tx`
          UPDATE "routeGroupModelPolicies"
          SET "hidden" = false,
              "endpointMode" = 'inherit',
              "endpoints" = '{}'::text[],
              "preferredEndpoint" = NULL,
              "revision" = "revision" + 1,
              "updatedAt" = now()
          WHERE "tenant" = ${tenant} AND "groupKey" = ${groupKey} AND "modelId" = ${input.modelId}
        `;
      }
    } else {
      const normalized = validateModelOverrideItem(input);
      await tx`
        INSERT INTO "routeGroupModelPolicies" (
          "tenant", "groupKey", "modelId", "hidden", "endpointMode", "endpoints", "preferredEndpoint"
        ) VALUES (
          ${tenant},
          ${groupKey},
          ${normalized.modelId},
          ${normalized.hidden},
          ${normalized.endpointMode},
          ARRAY(SELECT jsonb_array_elements_text(${normalized.endpoints}::jsonb)),
          ${normalized.preferredEndpoint}
        )
        ON CONFLICT ("tenant", "groupKey", "modelId") DO UPDATE
        SET "hidden" = EXCLUDED."hidden",
            "endpointMode" = EXCLUDED."endpointMode",
            "endpoints" = EXCLUDED."endpoints",
            "preferredEndpoint" = EXCLUDED."preferredEndpoint",
            "revision" = "routeGroupModelPolicies"."revision" + 1,
            "updatedAt" = now()
      `;
    }
    const updatedModels = await readGroupModelPolicyRows(tx, tenant, groupKey, false);
    const afterActiveModels = activeModelSummary(updatedModels);
    await writeAudit(tx, {
      actorId,
      targetType: "routeGroupPolicy",
      targetId: `${tenant}:${groupKey}`,
      beforeSummary,
      afterSummary: {
        action: input.action,
        modelId: input.modelId,
        modelOverrideCount: [...updatedModels.values()].filter(item => !isDefaultGroupModelPolicy(item)).length,
        ...(afterActiveModels.length ? { modelOverrides: afterActiveModels } : {}),
        revision: savedParent.revision,
      },
      ip,
    });
    return {
      id: tenant === "coda" ? groupKey : `${tenant}:${groupKey}`,
      tenant,
      groupKey,
      policy: toGroupPolicyView(savedParent),
      modelPolicies: listGroupModelPoliciesView(updatedModels),
    };
  }

  const endpoints = input.endpointMode === "inherit" ? [] : orderEndpointTypes(input.endpoints);
  if (input.endpointMode !== "inherit" && !endpoints.length) {
    throw Object.assign(new Error("自定义端点时至少需要勾选一个端点类型"), { status: 400 });
  }
  const preferredEndpoint = input.preferredEndpoint ?? null;
  if (input.endpointMode !== "inherit" && preferredEndpoint && !endpoints.includes(preferredEndpoint)) {
    throw Object.assign(new Error("首选端点必须包含在当前勾选的端点集合内"), { status: 400 });
  }
  const modelFilter = input.modelFilterMode === "all"
    ? []
    : [...new Set(input.modelFilter.map(item => item.trim()).filter(Boolean))];
  const note = input.note?.trim() ? input.note.trim() : null;

  const desiredOverrides = new Map<string, ReturnType<typeof validateModelOverrideItem>>();
  if (input.modelOverrides !== undefined) {
    const seenIds = new Set<string>();
    for (const rawItem of input.modelOverrides) {
      const normalized = validateModelOverrideItem(rawItem);
      if (seenIds.has(normalized.modelId)) {
        throw Object.assign(new Error(`分组模型覆盖中存在重复的模型 ID「${normalized.modelId}」`), { status: 400 });
      }
      seenIds.add(normalized.modelId);
      if (!isDefaultGroupModelPolicy(normalized)) {
        desiredOverrides.set(normalized.modelId, normalized);
      }
    }
  }

  const savedRows = await tx`
    INSERT INTO "routeGroupPolicies" (
      "tenant", "groupKey", "billingGroupId", "hidden", "endpointMode", "endpoints",
      "preferredEndpoint", "modelFilterMode", "modelFilter", "note"
    ) VALUES (
      ${tenant},
      ${groupKey},
      ${billingGroupId}::uuid,
      ${input.hidden},
      ${input.endpointMode},
      ARRAY(SELECT jsonb_array_elements_text(${endpoints}::jsonb)),
      ${preferredEndpoint},
      ${input.modelFilterMode},
      ARRAY(SELECT jsonb_array_elements_text(${modelFilter}::jsonb)),
      ${note}
    )
    ON CONFLICT ("tenant", "groupKey") DO UPDATE
    SET "hidden" = EXCLUDED."hidden",
        "endpointMode" = EXCLUDED."endpointMode",
        "endpoints" = EXCLUDED."endpoints",
        "preferredEndpoint" = EXCLUDED."preferredEndpoint",
        "modelFilterMode" = EXCLUDED."modelFilterMode",
        "modelFilter" = EXCLUDED."modelFilter",
        "note" = EXCLUDED."note",
        "revision" = "routeGroupPolicies"."revision" + 1,
        "updatedAt" = now()
    RETURNING "tenant", "groupKey", "billingGroupId", "hidden", "endpointMode",
              to_jsonb("endpoints") AS "endpoints",
              "preferredEndpoint", "modelFilterMode",
              to_jsonb("modelFilter") AS "modelFilter",
              "note", "revision"::text AS "revision", "updatedAt"
  ` as RawRouteGroupPolicyRow[];
  const saved = parseRouteGroupPolicyRow(savedRows[0]!);

  if (input.modelOverrides !== undefined) {
    for (const [modelId, desired] of desiredOverrides) {
      const prev = existingModels.get(modelId);
      if (prev && sameModelPolicyFields(prev, desired)) continue;
      await tx`
        INSERT INTO "routeGroupModelPolicies" (
          "tenant", "groupKey", "modelId", "hidden", "endpointMode", "endpoints", "preferredEndpoint"
        ) VALUES (
          ${tenant},
          ${groupKey},
          ${modelId},
          ${desired.hidden},
          ${desired.endpointMode},
          ARRAY(SELECT jsonb_array_elements_text(${desired.endpoints}::jsonb)),
          ${desired.preferredEndpoint}
        )
        ON CONFLICT ("tenant", "groupKey", "modelId") DO UPDATE
        SET "hidden" = EXCLUDED."hidden",
            "endpointMode" = EXCLUDED."endpointMode",
            "endpoints" = EXCLUDED."endpoints",
            "preferredEndpoint" = EXCLUDED."preferredEndpoint",
            "revision" = "routeGroupModelPolicies"."revision" + 1,
            "updatedAt" = now()
      `;
    }
    for (const [modelId, prev] of existingModels) {
      if (desiredOverrides.has(modelId) || isDefaultGroupModelPolicy(prev)) continue;
      await tx`
        UPDATE "routeGroupModelPolicies"
        SET "hidden" = false,
            "endpointMode" = 'inherit',
            "endpoints" = '{}'::text[],
            "preferredEndpoint" = NULL,
            "revision" = "revision" + 1,
            "updatedAt" = now()
        WHERE "tenant" = ${tenant} AND "groupKey" = ${groupKey} AND "modelId" = ${modelId}
      `;
    }
  }

  if (tenant !== "coda") {
    // 过渡期双写 siteGroups.hidden（设计文档 §9.1、§13）。
    await tx`
      UPDATE "siteGroups" SET "hidden" = ${input.hidden}, "updatedAt" = now()
      WHERE "tenant" = ${tenant} AND "groupId" = ${groupKey}
    `;
  }

  const finalModels = input.modelOverrides !== undefined
    ? await readGroupModelPolicyRows(tx, tenant, groupKey, false)
    : existingModels;
  const afterActiveModels = activeModelSummary(finalModels);

  await writeAudit(tx, {
    actorId,
    targetType: "routeGroupPolicy",
    targetId: `${tenant}:${groupKey}`,
    beforeSummary,
    afterSummary: {
      hidden: saved.hidden,
      endpointMode: saved.endpointMode,
      endpoints: saved.endpoints,
      preferredEndpoint: saved.preferredEndpoint,
      modelFilterMode: saved.modelFilterMode,
      modelFilterCount: saved.modelFilter.length,
      modelOverrideCount: [...finalModels.values()].filter(item => !isDefaultGroupModelPolicy(item)).length,
      ...(afterActiveModels.length ? { modelOverrides: afterActiveModels } : {}),
      note: saved.note,
      revision: saved.revision,
    },
    ip,
  });

  return {
    id: tenant === "coda" ? groupKey : `${tenant}:${groupKey}`,
    tenant,
    groupKey,
    policy: toGroupPolicyView(saved),
    modelPolicies: listGroupModelPoliciesView(finalModels),
  };
}
