import {
  isPreferredEndpoint,
  orderEndpointTypes,
  synthesizeEntryEndpoints,
  type EndpointPolicyMode,
  type ModelFilterMode,
} from "@coda/identity/endpoints";
import { endpointTypes, type EndpointType, type OpenAiWireProtocol, type PreferredEndpoint, type SiteEntitlement, type SiteModelMetadata, type TenantId } from "@coda/identity/types";
import type { SsoDatabase } from "./database";
import type { RouteEntryFact } from "./routeEntries";

export type { EndpointPolicyMode, ModelFilterMode };

export interface RouteGroupPolicy {
  tenant: TenantId;
  groupKey: string;
  billingGroupId: string | null;
  hidden: boolean;
  endpointMode: EndpointPolicyMode;
  endpoints: EndpointType[];
  preferredEndpoint: PreferredEndpoint | null;
  modelFilterMode: ModelFilterMode;
  modelFilter: string[];
  note: string | null;
  revision: string;
  updatedAt?: Date;
}

export type RouteEntryExcludeReason =
  | "site_unusable"
  | "group_hidden"
  | "model_not_allowed"
  | "model_denied"
  | "endpoint_empty";

export type EvaluatedRouteEntry =
  | {
      listed: false;
      reason: RouteEntryExcludeReason;
      reasonText: string;
      policyRevision: string;
    }
  | {
      listed: true;
      policyRevision: string;
      effectiveEndpoints: EndpointType[];
      endpointConstrained: boolean;
      preferredEndpoint?: PreferredEndpoint;
      supportedProtocols?: OpenAiWireProtocol[];
      preferredProtocol?: OpenAiWireProtocol;
    };

const endpointTypeSet: ReadonlySet<string> = new Set(endpointTypes);

export type RawRouteGroupPolicyRow = {
  tenant: TenantId;
  groupKey: string;
  billingGroupId: string | null;
  hidden: boolean;
  endpointMode: string;
  endpoints: unknown;
  preferredEndpoint: string | null;
  modelFilterMode: string;
  modelFilter: unknown;
  note: string | null;
  revision: string | number | bigint;
  updatedAt?: Date;
};

export function parseRouteGroupPolicyRow(row: RawRouteGroupPolicyRow): RouteGroupPolicy {
  const endpointMode: EndpointPolicyMode = row.endpointMode === "restrict" || row.endpointMode === "override"
    ? row.endpointMode
    : "inherit";
  const rawEndpoints = Array.isArray(row.endpoints)
    ? row.endpoints.filter((item): item is EndpointType => typeof item === "string" && endpointTypeSet.has(item))
    : [];
  const modelFilterMode: ModelFilterMode = row.modelFilterMode === "allow" || row.modelFilterMode === "deny"
    ? row.modelFilterMode
    : "all";
  const modelFilter = Array.isArray(row.modelFilter)
    ? [...new Set(row.modelFilter.filter((item): item is string => typeof item === "string").map(item => item.trim()).filter(Boolean))]
    : [];
  const groupKey = row.tenant === "coda" ? row.groupKey.toLowerCase() : row.groupKey;
  return {
    tenant: row.tenant,
    groupKey,
    billingGroupId: row.billingGroupId ? row.billingGroupId.toLowerCase() : null,
    hidden: row.hidden === true,
    endpointMode,
    endpoints: orderEndpointTypes(rawEndpoints),
    preferredEndpoint: isPreferredEndpoint(row.preferredEndpoint) ? row.preferredEndpoint : null,
    modelFilterMode,
    modelFilter,
    note: typeof row.note === "string" && row.note ? row.note : null,
    revision: String(row.revision ?? "1"),
    ...(row.updatedAt ? { updatedAt: row.updatedAt } : {}),
  };
}

export function isDefaultGroupPolicy(policy: Pick<RouteGroupPolicy, "hidden" | "endpointMode" | "preferredEndpoint" | "modelFilterMode" | "note"> | undefined): boolean {
  if (!policy) return true;
  return (
    !policy.hidden &&
    policy.endpointMode === "inherit" &&
    policy.preferredEndpoint === null &&
    policy.modelFilterMode === "all" &&
    !policy.note
  );
}

export async function readTenantGroupPolicies(
  sql: SsoDatabase["sql"],
  tenant: TenantId,
): Promise<Map<string, RouteGroupPolicy>> {
  const rows = await sql`
    SELECT "tenant", "groupKey", "billingGroupId", "hidden", "endpointMode",
           to_jsonb("endpoints") AS "endpoints",
           "preferredEndpoint", "modelFilterMode",
           to_jsonb("modelFilter") AS "modelFilter",
           "note", "revision"::text AS "revision", "updatedAt"
    FROM "routeGroupPolicies"
    WHERE "tenant" = ${tenant}
  ` as RawRouteGroupPolicyRow[];
  const map = new Map<string, RouteGroupPolicy>();
  for (const row of rows) {
    const parsed = parseRouteGroupPolicyRow(row);
    map.set(parsed.groupKey, parsed);
  }
  return map;
}

// 设计文档 §8.2：按站点上限 → 分组可见性 → 分组模型筛选 → 端点约束 → 首选端点依次合成单个条目。
export function evaluateRouteEntry(
  fact: Pick<RouteEntryFact, "upstreamModelId" | "groupKey" | "mediaType" | "declaredEndpoints" | "modelPreferredEndpoint">,
  policy: RouteGroupPolicy | undefined,
  options?: { usableGroups?: ReadonlySet<string> | null },
): EvaluatedRouteEntry {
  const policyRevision = policy ? String(policy.revision) : "0";
  if (options?.usableGroups && fact.groupKey && !options.usableGroups.has(fact.groupKey)) {
    return { listed: false, reason: "site_unusable", reasonText: "不在站点开放分组上限内", policyRevision };
  }
  if (policy?.hidden === true) {
    return { listed: false, reason: "group_hidden", reasonText: "分组已设为隐藏", policyRevision };
  }
  if (policy?.modelFilterMode === "allow") {
    const allowed = new Set(policy.modelFilter);
    if (!allowed.has(fact.upstreamModelId)) {
      return { listed: false, reason: "model_not_allowed", reasonText: "不在分组允许模型名单内", policyRevision };
    }
  } else if (policy?.modelFilterMode === "deny") {
    const denied = new Set(policy.modelFilter);
    if (denied.has(fact.upstreamModelId)) {
      return { listed: false, reason: "model_denied", reasonText: "在分组排除模型名单内", policyRevision };
    }
  }
  const synthesized = synthesizeEntryEndpoints({
    mediaType: fact.mediaType,
    declaredEndpoints: fact.declaredEndpoints,
    endpointMode: policy?.endpointMode ?? "inherit",
    policyEndpoints: policy?.endpoints,
    preferredEndpoint: policy?.preferredEndpoint ?? null,
    modelPreferredEndpoint: fact.modelPreferredEndpoint ?? null,
  });
  if (!synthesized.listed) {
    return { listed: false, reason: "endpoint_empty", reasonText: "端点约束无交集", policyRevision };
  }
  return {
    listed: true,
    policyRevision,
    effectiveEndpoints: synthesized.effectiveEndpoints,
    endpointConstrained: synthesized.endpointConstrained,
    ...(synthesized.preferredEndpoint ? { preferredEndpoint: synthesized.preferredEndpoint } : {}),
    ...(synthesized.supportedProtocols?.length ? { supportedProtocols: synthesized.supportedProtocols } : {}),
    ...(synthesized.preferredProtocol ? { preferredProtocol: synthesized.preferredProtocol } : {}),
  };
}

export function applyGroupPolicies(
  base: SiteEntitlement,
  facts: readonly RouteEntryFact[],
  policies: ReadonlyMap<string, RouteGroupPolicy>,
  options?: { usableGroups?: ReadonlySet<string> | null },
): { entitlement: SiteEntitlement; policyRevisions: Map<string, string> } {
  const hiddenGroups = new Set<string>();
  for (const [groupKey, policy] of policies) {
    if (policy.hidden) hiddenGroups.add(groupKey);
  }
  const excludedGroupsByModel = new Map<string, Set<string>>();
  const accepted: { fact: RouteEntryFact; evaluated: Extract<EvaluatedRouteEntry, { listed: true }> }[] = [];
  for (const fact of facts) {
    const policy = fact.groupKey ? policies.get(fact.groupKey) : undefined;
    const evaluated = evaluateRouteEntry(fact, policy, options);
    if (!evaluated.listed) {
      if (fact.groupKey) {
        let excluded = excludedGroupsByModel.get(fact.upstreamModelId);
        if (!excluded) {
          excluded = new Set();
          excludedGroupsByModel.set(fact.upstreamModelId, excluded);
        }
        excluded.add(fact.groupKey);
      }
      continue;
    }
    accepted.push({ fact, evaluated });
  }

  const modelIds: string[] = [];
  const modelMetadata: Record<string, SiteModelMetadata> = {};
  const policyRevisions = new Map<string, string>();
  for (const { fact, evaluated } of accepted) {
    modelIds.push(fact.entryId);
    policyRevisions.set(fact.entryId, evaluated.policyRevision);
    const modelExcluded = excludedGroupsByModel.get(fact.upstreamModelId);
    const isGroupExcluded = (group: string) => hiddenGroups.has(group) || Boolean(modelExcluded?.has(group));
    const {
      supportedEndpoints: _prevEndpoints,
      supportedProtocols: _prevProtocols,
      preferredEndpoint: _prevPreferredEndpoint,
      preferredProtocol: _prevPreferredProtocol,
      endpointConstrained: _prevConstrained,
      entryMediaType: _prevMediaType,
      groups: rawGroups,
      groupRatios: rawGroupRatios,
      ...restMeta
    } = fact.metadata;
    const groups = fact.tenant === "coda"
      ? rawGroups
      : rawGroups?.filter(group => !isGroupExcluded(group));
    const groupRatios = fact.tenant === "coda"
      ? rawGroupRatios
      : rawGroupRatios
        ? Object.fromEntries(Object.entries(rawGroupRatios).filter(([group]) => !isGroupExcluded(group)))
        : undefined;
    modelMetadata[fact.entryId] = {
      ...restMeta,
      ...(groups ? { groups } : {}),
      ...(groupRatios ? { groupRatios } : {}),
      ...(evaluated.effectiveEndpoints.length ? { supportedEndpoints: evaluated.effectiveEndpoints } : {}),
      ...(evaluated.supportedProtocols?.length ? { supportedProtocols: evaluated.supportedProtocols } : {}),
      ...(evaluated.preferredEndpoint ? { preferredEndpoint: evaluated.preferredEndpoint } : {}),
      ...(evaluated.preferredProtocol ? { preferredProtocol: evaluated.preferredProtocol } : {}),
      ...(evaluated.endpointConstrained ? { endpointConstrained: true } : {}),
      entryMediaType: fact.mediaType,
    };
  }
  return {
    entitlement: { ...base, modelIds, modelMetadata },
    policyRevisions,
  };
}
