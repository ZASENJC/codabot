import { codaGroupModelId } from "@coda/billing";
import { declaredEndpointsOf, orderEndpointTypes, preferredEndpointFromProtocol } from "@coda/identity/endpoints";
import { parsePublicSitePricing, type PublicSitePricingSnapshot } from "@coda/identity/newApi";
import { readResponseTextLimited } from "@coda/identity/oidc";
import type { EndpointType, PreferredEndpoint, RouteEntryMediaType, SiteId, SiteModelCatalog, TenantId } from "@coda/identity/types";
import { resolveUpstreamCompatModel } from "@coda/providers/compat";
import { resolveGroupEndpointDeclaration } from "@coda/sso-data/endpointDeclaration";
import {
  isDefaultGroupPolicy,
  parseRouteGroupPolicyRow,
  readTenantGroupPolicies,
  type RawRouteGroupPolicyRow,
  type RouteGroupPolicy,
} from "@coda/sso-data/groupPolicies";
import { inferRouteEntryMediaType } from "@coda/sso-data/routeEntries";
import { writeAudit } from "@/utils/sso/adminActor";
import { getCatalogGroupModelIds, normalizeFullCatalog, type BillingGroupSyncStatus } from "@/utils/sso/adminCatalog";
import type { AdminContext, AdminSaveInput } from "@/utils/sso/adminContext";
import { groupPolicySaveSchema, uuidSchema } from "@/utils/sso/adminSchemas";
import { createSafeOutboundFetch, type SsoDatabase } from "@/utils/sso/database";
import type { SsoSites } from "@coda/sso-data/sites";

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

export type GroupModelSummary = {
  entryId: string;
  modelId: string;
  label: string;
  mediaType: RouteEntryMediaType;
  isPrimary: boolean;
  declaredEndpoints: EndpointType[];
  declarationSource: "channel" | "pricing" | "model" | "none";
  modelPreferredEndpoint: PreferredEndpoint | null;
};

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

// ACT: 站点公开 `/api/pricing` 只用于后台展示倍率、coda_usable_groups 与策略预览，进程内缓存 30 秒；失败静默降级。
const sitePricingCache = new Map<SiteId, { at: number; value: PublicSitePricingSnapshot | null }>();

async function fetchSitePublicPricing(site: SsoSites["sites"][number]): Promise<PublicSitePricingSnapshot | null> {
  const cached = sitePricingCache.get(site.id);
  if (cached && Date.now() - cached.at < 30_000) return cached.value;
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

function summarizeUpstreamEndpoints<S extends "channel" | "pricing" | "model">(
  models: readonly (GroupModelSummary & { declarationSource: S | "none" })[],
) {
  const byEndpoint: Record<string, { count: number; source: S }> = {};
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
        if (model.declarationSource === "channel") prev.source = "channel" as S;
      }
    }
  }
  return { endpoints: orderEndpointTypes(all), byEndpoint };
}

export async function readAdminGroupPolicies(ctx: AdminContext, rawTenant?: TenantId) {
  const tenant: TenantId = rawTenant ?? "coda";
  const { sql, sites } = ctx;

  if (tenant === "coda") {
    const [groupRows, channelRows, policies, modelRows] = await Promise.all([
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
      readTenantGroupPolicies(sql, "coda"),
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

    const modelsByGroup = new Map<string, (GroupModelSummary & { declarationSource: "channel" | "pricing" | "none" })[]>();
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
      const declarationSource: "channel" | "pricing" | "none" = !declared.length
        ? "none"
        : hasChannelDecl ? "channel" : "pricing";
      const entryId = m.isPrimary ? m.modelId : codaGroupModelId(m.modelId, groupKey);
      const mediaType = inferRouteEntryMediaType(m.modelId, m.mediaType, undefined, declared);
      const modelPreferredEndpoint = m.mediaType === "text"
        ? (preferredEndpointFromProtocol(m.specs?.preferredProtocol) ?? null)
        : null;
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
          };
        });
      }
      const policy = policies.get(groupKey);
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
        policy: toGroupPolicyView(policy),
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

  const [seenRows, policies, pricing] = await Promise.all([
    sql`
      SELECT "groupId", "firstSeenAt", "lastSeenAt"
      FROM "siteGroups"
      WHERE "tenant" = ${tenant}
      ORDER BY "groupId" ASC
      LIMIT 1000
    ` as Promise<{ groupId: string; firstSeenAt: Date; lastSeenAt: Date }[]>,
    readTenantGroupPolicies(sql, tenant),
    fetchSitePublicPricing(site),
  ]);

  const seenMap = new Map(seenRows.map(row => [row.groupId, row]));
  const pricingMap = new Map((pricing?.groups ?? []).map(group => [group.groupId, group]));
  const usableSet = pricing?.codaUsableGroups ? new Set(pricing.codaUsableGroups) : null;
  const allKeys = new Set<string>([
    ...pricingMap.keys(),
    ...seenMap.keys(),
    ...policies.keys(),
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
    const policy = policies.get(groupKey);
    const siteCeiling: "allowed" | "blocked" | "unrestricted" | "unknown" = !pricing
      ? "unknown"
      : !usableSet
        ? "unrestricted"
        : usableSet.has(groupKey)
          ? "allowed"
          : "blocked";
    const models: (GroupModelSummary & { declarationSource: "model" | "none" })[] = (pricingGroup?.modelIds ?? []).map(modelId => {
      const declared = pricing?.modelEndpoints[modelId] ?? [];
      const compat = resolveUpstreamCompatModel(modelId, { group: groupKey });
      return {
        entryId: `${modelId}@${encodeURIComponent(groupKey)}`,
        modelId,
        label: compat.label || modelId,
        mediaType: inferRouteEntryMediaType(modelId, compat.type, compat.protocol, declared),
        isPrimary: false,
        declaredEndpoints: declared,
        declarationSource: declared.length ? ("model" as const) : ("none" as const),
        modelPreferredEndpoint: null,
      };
    });
    return {
      id: `${tenant}:${groupKey}`,
      tenant,
      groupKey,
      ratio: pricingGroup?.ratio ?? null,
      subscriptionOnly: pricingGroup?.subscriptionOnly ?? false,
      siteCeiling,
      modelCount: pricingGroup ? pricingGroup.modelIds.length : null,
      firstSeenAt: seen ? seen.firstSeenAt.toISOString() : null,
      lastSeenAt: seen ? seen.lastSeenAt.toISOString() : null,
      policy: toGroupPolicyView(policy),
      upstreamEndpoints: summarizeUpstreamEndpoints(models),
      models,
    };
  });

  return {
    tenant,
    pricingAvailable: Boolean(pricing),
    codaUsableGroups: pricing?.codaUsableGroups ?? null,
    items,
  };
}

export async function saveGroupPolicy(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
  const input = groupPolicySaveSchema.parse(rawInput);
  const { tenant } = input;
  const groupKey = tenant === "coda" ? uuidSchema.parse(input.groupKey) : input.groupKey;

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
  const currentRevision = existing ? existing.revision : "0";

  if (input.expectedRevision !== undefined && input.expectedRevision !== currentRevision) {
    throw Object.assign(new Error("该分组策略已被其他操作更新，请刷新后重试"), { status: 409 });
  }

  const beforeSummary = existing
    ? {
        hidden: existing.hidden,
        endpointMode: existing.endpointMode,
        endpoints: existing.endpoints,
        preferredEndpoint: existing.preferredEndpoint,
        modelFilterMode: existing.modelFilterMode,
        modelFilterCount: existing.modelFilter.length,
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
    }
    if (tenant !== "coda") {
      await tx`
        UPDATE "siteGroups" SET "hidden" = false, "updatedAt" = now()
        WHERE "tenant" = ${tenant} AND "groupId" = ${groupKey}
      `;
    }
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
    };
  }

  const endpoints = input.endpointMode === "inherit" ? [] : orderEndpointTypes(input.endpoints);
  if (input.endpointMode !== "inherit" && !endpoints.length) {
    throw Object.assign(new Error("收窄或覆盖模式下至少需要勾选一个端点类型"), { status: 400 });
  }
  const preferredEndpoint = input.preferredEndpoint ?? null;
  if (input.endpointMode !== "inherit" && preferredEndpoint && !endpoints.includes(preferredEndpoint)) {
    throw Object.assign(new Error("首选端点必须包含在当前勾选的端点集合内"), { status: 400 });
  }
  const modelFilter = input.modelFilterMode === "all"
    ? []
    : [...new Set(input.modelFilter.map(item => item.trim()).filter(Boolean))];
  const note = input.note?.trim() ? input.note.trim() : null;
  const billingGroupId = tenant === "coda" ? groupKey : null;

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

  if (tenant !== "coda") {
    // 过渡期双写 siteGroups.hidden（设计文档 §9.1、§13）。
    await tx`
      UPDATE "siteGroups" SET "hidden" = ${input.hidden}, "updatedAt" = now()
      WHERE "tenant" = ${tenant} AND "groupId" = ${groupKey}
    `;
  }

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
  };
}
