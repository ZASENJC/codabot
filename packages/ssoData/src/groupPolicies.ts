import {
  defaultSiteGroupHeaders,
  isPreferredEndpoint,
  orderEndpointTypes,
  parseSiteGroupHeaders,
  synthesizeEntryEndpoints,
  type EndpointPolicyMode,
  type ModelFilterMode,
} from "@coda/identity/endpoints";
import {
  endpointTypes,
  type EndpointType,
  type OpenAiWireProtocol,
  type PreferredEndpoint,
  type SiteEntitlement,
  type SiteGroupHeaderName,
  type SiteId,
  type SiteModelMetadata,
  type TenantId,
} from "@coda/identity/types";
import { modelCatalogEntrySchema, type ModelCatalogEntry } from "@coda/providers/compat";
import { getDirectMusicCapabilities } from "@coda/music";
import type { SsoDatabase } from "./database";
import type { RouteEntryFact } from "./routeEntries";
import type { SsoSites } from "./sites";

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

export interface RouteGroupModelPolicy {
  tenant: TenantId;
  groupKey: string;
  modelId: string;
  hidden: boolean;
  endpointMode: EndpointPolicyMode;
  endpoints: EndpointType[];
  preferredEndpoint: PreferredEndpoint | null;
  revision: string;
  updatedAt?: Date;
}

export interface UpstreamSiteSettings {
  tenant: SiteId;
  groupHeaders: SiteGroupHeaderName[];
  declaredModelsOnly: boolean;
  revision: string;
  updatedAt?: Date;
}

export interface SiteModelDeclarationRecord {
  tenant: SiteId;
  modelId: string;
  spec: ModelCatalogEntry;
  enabled: boolean;
  updatedAt?: Date;
}

export type RouteEntryExcludeReason =
  | "site_unusable"
  | "group_hidden"
  | "model_not_allowed"
  | "model_denied"
  | "model_hidden"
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
  updatedAt?: Date | string;
};

export type RawRouteGroupModelPolicyRow = {
  tenant: TenantId;
  groupKey: string;
  modelId: string;
  hidden: boolean;
  endpointMode: string;
  endpoints: unknown;
  preferredEndpoint: string | null;
  revision: string | number | bigint;
  updatedAt?: Date | string;
};

function toOptionalDate(value: Date | string | undefined): Date | undefined {
  if (!value) return undefined;
  if (value instanceof Date) return value;
  const parsed = new Date(value);
  return Number.isNaN(parsed.getTime()) ? undefined : parsed;
}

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
  const updatedAt = toOptionalDate(row.updatedAt);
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
    ...(updatedAt ? { updatedAt } : {}),
  };
}

export function parseRouteGroupModelPolicyRow(row: RawRouteGroupModelPolicyRow): RouteGroupModelPolicy {
  const endpointMode: EndpointPolicyMode = row.endpointMode === "restrict" || row.endpointMode === "override"
    ? row.endpointMode
    : "inherit";
  const rawEndpoints = Array.isArray(row.endpoints)
    ? row.endpoints.filter((item): item is EndpointType => typeof item === "string" && endpointTypeSet.has(item))
    : [];
  const groupKey = row.tenant === "coda" ? row.groupKey.toLowerCase() : row.groupKey;
  const updatedAt = toOptionalDate(row.updatedAt);
  return {
    tenant: row.tenant,
    groupKey,
    modelId: row.modelId.trim(),
    hidden: row.hidden === true,
    endpointMode,
    endpoints: orderEndpointTypes(rawEndpoints),
    preferredEndpoint: isPreferredEndpoint(row.preferredEndpoint) ? row.preferredEndpoint : null,
    revision: String(row.revision ?? "1"),
    ...(updatedAt ? { updatedAt } : {}),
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

export function isDefaultGroupModelPolicy(
  policy: Pick<RouteGroupModelPolicy, "hidden" | "endpointMode" | "preferredEndpoint"> | undefined,
): boolean {
  if (!policy) return true;
  return !policy.hidden && policy.endpointMode === "inherit" && policy.preferredEndpoint === null;
}

// 策略修订号统一编码为 `<分组修订>:<分组模型修订>`；兼容阶段 6 单段数字快照（视同 `<分组修订>:0`）。
export function formatPolicyRevision(
  groupRevision: string | number | bigint | null | undefined,
  modelRevision?: string | number | bigint | null | undefined,
): string {
  const g = groupRevision !== null && groupRevision !== undefined && String(groupRevision).trim() !== ""
    ? String(groupRevision).trim()
    : "0";
  const m = modelRevision !== null && modelRevision !== undefined && String(modelRevision).trim() !== ""
    ? String(modelRevision).trim()
    : "0";
  return `${g}:${m}`;
}

export function normalizePolicyRevision(revision: string | null | undefined): string {
  const raw = revision?.trim() ?? "";
  if (!raw) return "0:0";
  return raw.includes(":") ? raw : `${raw}:0`;
}

export function isSamePolicyRevision(
  currentRevision: string,
  snapshotRevision: string | null | undefined,
): boolean {
  if (snapshotRevision === undefined || snapshotRevision === null) return true;
  return normalizePolicyRevision(currentRevision) === normalizePolicyRevision(String(snapshotRevision));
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

function buildGroupModelPolicyMap(rows: readonly RawRouteGroupModelPolicyRow[]): Map<string, Map<string, RouteGroupModelPolicy>> {
  const byGroup = new Map<string, Map<string, RouteGroupModelPolicy>>();
  for (const row of rows) {
    const parsed = parseRouteGroupModelPolicyRow(row);
    let inner = byGroup.get(parsed.groupKey);
    if (!inner) {
      inner = new Map();
      byGroup.set(parsed.groupKey, inner);
    }
    inner.set(parsed.modelId, parsed);
  }
  return byGroup;
}

// 单条 SQL 读齐租户的分组策略与分组×模型覆盖（保持每请求查库次数不变）。
export async function readTenantPolicyBundle(
  sql: SsoDatabase["sql"],
  tenant: TenantId,
): Promise<{
  groupPolicies: Map<string, RouteGroupPolicy>;
  groupModelPolicies: Map<string, Map<string, RouteGroupModelPolicy>>;
}> {
  const rows = await sql`
    SELECT
      COALESCE((
        SELECT jsonb_agg(jsonb_build_object(
          'tenant', rgp."tenant",
          'groupKey', rgp."groupKey",
          'billingGroupId', rgp."billingGroupId",
          'hidden', rgp."hidden",
          'endpointMode', rgp."endpointMode",
          'endpoints', to_jsonb(rgp."endpoints"),
          'preferredEndpoint', rgp."preferredEndpoint",
          'modelFilterMode', rgp."modelFilterMode",
          'modelFilter', to_jsonb(rgp."modelFilter"),
          'note', rgp."note",
          'revision', rgp."revision"::text,
          'updatedAt', rgp."updatedAt"
        ))
        FROM "routeGroupPolicies" rgp
        WHERE rgp."tenant" = ${tenant}
      ), '[]'::jsonb) AS "groupPolicies",
      COALESCE((
        SELECT jsonb_agg(jsonb_build_object(
          'tenant', rgmp."tenant",
          'groupKey', rgmp."groupKey",
          'modelId', rgmp."modelId",
          'hidden', rgmp."hidden",
          'endpointMode', rgmp."endpointMode",
          'endpoints', to_jsonb(rgmp."endpoints"),
          'preferredEndpoint', rgmp."preferredEndpoint",
          'revision', rgmp."revision"::text,
          'updatedAt', rgmp."updatedAt"
        ))
        FROM "routeGroupModelPolicies" rgmp
        WHERE rgmp."tenant" = ${tenant}
      ), '[]'::jsonb) AS "groupModelPolicies"
  ` as {
    groupPolicies: RawRouteGroupPolicyRow[];
    groupModelPolicies: RawRouteGroupModelPolicyRow[];
  }[];
  const bundle = rows[0];
  const groupPolicies = new Map<string, RouteGroupPolicy>();
  for (const row of bundle?.groupPolicies ?? []) {
    const parsed = parseRouteGroupPolicyRow(row);
    groupPolicies.set(parsed.groupKey, parsed);
  }
  return {
    groupPolicies,
    groupModelPolicies: buildGroupModelPolicyMap(bundle?.groupModelPolicies ?? []),
  };
}

export type SiteRoutingBundle = {
  groupPolicies: Map<string, RouteGroupPolicy>;
  groupModelPolicies: Map<string, Map<string, RouteGroupModelPolicy>>;
  declarations: { modelId: string; spec: unknown; enabled: boolean }[];
  settings: UpstreamSiteSettings | null;
};

// 站点租户单次合并读取：分组策略、分组×模型覆盖、模型能力声明与站点运行参数同一 MVCC 快照返回。
export async function readSiteRoutingBundle(
  sql: SsoDatabase["sql"],
  tenant: SiteId,
): Promise<SiteRoutingBundle> {
  const rows = await sql`
    SELECT
      COALESCE((
        SELECT jsonb_agg(jsonb_build_object(
          'tenant', rgp."tenant",
          'groupKey', rgp."groupKey",
          'billingGroupId', rgp."billingGroupId",
          'hidden', rgp."hidden",
          'endpointMode', rgp."endpointMode",
          'endpoints', to_jsonb(rgp."endpoints"),
          'preferredEndpoint', rgp."preferredEndpoint",
          'modelFilterMode', rgp."modelFilterMode",
          'modelFilter', to_jsonb(rgp."modelFilter"),
          'note', rgp."note",
          'revision', rgp."revision"::text,
          'updatedAt', rgp."updatedAt"
        ))
        FROM "routeGroupPolicies" rgp
        WHERE rgp."tenant" = ${tenant}
      ), '[]'::jsonb) AS "groupPolicies",
      COALESCE((
        SELECT jsonb_agg(jsonb_build_object(
          'tenant', rgmp."tenant",
          'groupKey', rgmp."groupKey",
          'modelId', rgmp."modelId",
          'hidden', rgmp."hidden",
          'endpointMode', rgmp."endpointMode",
          'endpoints', to_jsonb(rgmp."endpoints"),
          'preferredEndpoint', rgmp."preferredEndpoint",
          'revision', rgmp."revision"::text,
          'updatedAt', rgmp."updatedAt"
        ))
        FROM "routeGroupModelPolicies" rgmp
        WHERE rgmp."tenant" = ${tenant}
      ), '[]'::jsonb) AS "groupModelPolicies",
      COALESCE((
        SELECT jsonb_agg(jsonb_build_object(
          'modelId', smd."modelId",
          'spec', smd."spec",
          'enabled', smd."enabled"
        ))
        FROM "siteModelDeclarations" smd
        WHERE smd."tenant" = ${tenant}
      ), '[]'::jsonb) AS "declarations",
      (
        SELECT jsonb_build_object(
          'tenant', uss."tenant",
          'groupHeaders', to_jsonb(uss."groupHeaders"),
          'declaredModelsOnly', uss."declaredModelsOnly",
          'revision', uss."revision"::text,
          'updatedAt', uss."updatedAt"
        )
        FROM "upstreamSiteSettings" uss
        WHERE uss."tenant" = ${tenant}
      ) AS "settings"
  ` as {
    groupPolicies: RawRouteGroupPolicyRow[];
    groupModelPolicies: RawRouteGroupModelPolicyRow[];
    declarations: { modelId: string; spec: unknown; enabled: boolean }[];
    settings: {
      tenant: SiteId;
      groupHeaders: unknown;
      declaredModelsOnly: boolean;
      revision: string;
      updatedAt?: string;
    } | null;
  }[];
  const bundle = rows[0];
  const groupPolicies = new Map<string, RouteGroupPolicy>();
  for (const row of bundle?.groupPolicies ?? []) {
    const parsed = parseRouteGroupPolicyRow(row);
    groupPolicies.set(parsed.groupKey, parsed);
  }
  const rawSettings = bundle?.settings;
  const settings: UpstreamSiteSettings | null = rawSettings
    ? {
        tenant,
        groupHeaders: parseSiteGroupHeaders(rawSettings.groupHeaders),
        declaredModelsOnly: rawSettings.declaredModelsOnly === true,
        revision: String(rawSettings.revision ?? "1"),
        ...(toOptionalDate(rawSettings.updatedAt) ? { updatedAt: toOptionalDate(rawSettings.updatedAt) } : {}),
      }
    : null;
  return {
    groupPolicies,
    groupModelPolicies: buildGroupModelPolicyMap(bundle?.groupModelPolicies ?? []),
    declarations: Array.isArray(bundle?.declarations) ? bundle.declarations : [],
    settings,
  };
}

export function resolveSiteDeclarationState(
  entry: SsoSites["sites"][number],
  bundle: Pick<SiteRoutingBundle, "declarations" | "settings">,
): {
  declaredMap: Map<string, ModelCatalogEntry>;
  disabledModels: Set<string>;
  declaredModelsOnly: boolean;
  groupHeaders: SiteGroupHeaderName[];
} {
  const groupHeaders = bundle.settings ? bundle.settings.groupHeaders : [...defaultSiteGroupHeaders];
  // 库内已初始化（upstreamSiteSettings 已有行或已有声明记录）时完全以数据库为准，环境变量仅作未初始化时的内存兜底。
  if (bundle.settings !== null || bundle.declarations.length > 0) {
    const declaredMap = new Map<string, ModelCatalogEntry>();
    const disabledModels = new Set<string>();
    for (const item of bundle.declarations) {
      if (item.enabled === false) {
        disabledModels.add(item.modelId);
        continue;
      }
      if (!item.spec || typeof item.spec !== "object" || Array.isArray(item.spec)) continue;
      const parsed = modelCatalogEntrySchema.safeParse({ ...(item.spec as Record<string, unknown>), id: item.modelId });
      if (parsed.success) declaredMap.set(item.modelId, parsed.data);
    }
    return {
      declaredMap,
      disabledModels,
      declaredModelsOnly: bundle.settings?.declaredModelsOnly === true,
      groupHeaders,
    };
  }
  if (entry.models !== null) {
    return {
      declaredMap: new Map(entry.models.map(model => [model.id, model])),
      disabledModels: new Set(),
      declaredModelsOnly: true,
      groupHeaders,
    };
  }
  return {
    declaredMap: new Map(),
    disabledModels: new Set(),
    declaredModelsOnly: false,
    groupHeaders,
  };
}

// SSO 首次启动时将环境变量 CODA_SITE_*_MODELS 幂等种入 siteModelDeclarations 与 upstreamSiteSettings（§9.4、§12 阶段 7）。
// 以 upstreamSiteSettings 是否已有对应租户行作为永久种子完成标记，后续管理员清空或修改不会被重启覆盖。
export async function seedUpstreamSiteDeclarations(sql: SsoDatabase["sql"], sites: SsoSites): Promise<void> {
  await sql.begin(async tx => {
    await tx`SELECT pg_advisory_xact_lock(70645894)`;
    for (const site of sites.sites) {
      const existing = await tx`
        SELECT 1 FROM "upstreamSiteSettings" WHERE "tenant" = ${site.id} LIMIT 1
      ` as unknown[];
      if (existing.length > 0) continue;
      const declaredModelsOnly = site.models !== null;
      await tx`
        INSERT INTO "upstreamSiteSettings" ("tenant", "groupHeaders", "declaredModelsOnly", "revision")
        VALUES (
          ${site.id},
          ARRAY(SELECT jsonb_array_elements_text(${defaultSiteGroupHeaders}::jsonb)),
          ${declaredModelsOnly},
          1
        )
        ON CONFLICT ("tenant") DO NOTHING
      `;
      if (site.models?.length) {
        for (const model of site.models) {
          if (model.type === "audio" && model.protocol === "newApiMusicAsync" && !("music" in model && model.music) && !getDirectMusicCapabilities(model.id)) {
            throw new Error(`音乐模型 ${model.id} 缺少 music 能力声明或代码音乐档案`);
          }
          await tx`
            INSERT INTO "siteModelDeclarations" ("tenant", "modelId", "spec", "enabled")
            VALUES (${site.id}, ${model.id}, ${model}::jsonb, true)
            ON CONFLICT ("tenant", "modelId") DO NOTHING
          `;
        }
      }
    }
  });
}

// 设计文档 §8.2：按站点上限 → 分组可见性 → 分组模型筛选 → 分组×模型覆盖 → 两级端点约束 → 首选端点依次合成单个条目。
export function evaluateRouteEntry(
  fact: Pick<RouteEntryFact, "upstreamModelId" | "groupKey" | "mediaType" | "declaredEndpoints" | "modelPreferredEndpoint">,
  policy: RouteGroupPolicy | undefined,
  options?: {
    usableGroups?: ReadonlySet<string> | null;
    modelPolicy?: RouteGroupModelPolicy;
  },
): EvaluatedRouteEntry {
  const modelPolicy = options?.modelPolicy;
  const policyRevision = formatPolicyRevision(policy?.revision, modelPolicy?.revision);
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
  if (modelPolicy?.hidden === true) {
    return { listed: false, reason: "model_hidden", reasonText: "分组下已隐藏该模型", policyRevision };
  }
  const synthesized = synthesizeEntryEndpoints({
    mediaType: fact.mediaType,
    declaredEndpoints: fact.declaredEndpoints,
    endpointMode: policy?.endpointMode ?? "inherit",
    policyEndpoints: policy?.endpoints,
    preferredEndpoint: policy?.preferredEndpoint ?? null,
    ...(modelPolicy
      ? {
          groupModelEndpointMode: modelPolicy.endpointMode,
          groupModelEndpoints: modelPolicy.endpoints,
          groupModelPreferredEndpoint: modelPolicy.preferredEndpoint,
        }
      : {}),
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
  options?: {
    usableGroups?: ReadonlySet<string> | null;
    modelPolicies?: ReadonlyMap<string, ReadonlyMap<string, RouteGroupModelPolicy>>;
  },
): { entitlement: SiteEntitlement; policyRevisions: Map<string, string> } {
  const hiddenGroups = new Set<string>();
  for (const [groupKey, policy] of policies) {
    if (policy.hidden) hiddenGroups.add(groupKey);
  }
  const excludedGroupsByModel = new Map<string, Set<string>>();
  const accepted: { fact: RouteEntryFact; evaluated: Extract<EvaluatedRouteEntry, { listed: true }> }[] = [];
  for (const fact of facts) {
    const policy = fact.groupKey ? policies.get(fact.groupKey) : undefined;
    const modelPolicy = fact.groupKey ? options?.modelPolicies?.get(fact.groupKey)?.get(fact.upstreamModelId) : undefined;
    const evaluated = evaluateRouteEntry(fact, policy, {
      usableGroups: options?.usableGroups,
      modelPolicy,
    });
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

  const isModelFilteredOutOfGroup = (group: string, upstreamModelId: string) => {
    const grpPolicy = policies.get(group);
    if (grpPolicy?.hidden) return true;
    if (grpPolicy?.modelFilterMode === "allow" && !grpPolicy.modelFilter.includes(upstreamModelId)) return true;
    if (grpPolicy?.modelFilterMode === "deny" && grpPolicy.modelFilter.includes(upstreamModelId)) return true;
    if (options?.modelPolicies?.get(group)?.get(upstreamModelId)?.hidden === true) return true;
    return false;
  };

  const modelIds: string[] = [];
  const modelMetadata: Record<string, SiteModelMetadata> = {};
  const policyRevisions = new Map<string, string>();
  for (const { fact, evaluated } of accepted) {
    modelIds.push(fact.entryId);
    policyRevisions.set(fact.entryId, evaluated.policyRevision);
    const modelExcluded = excludedGroupsByModel.get(fact.upstreamModelId);
    const isGroupExcluded = (group: string) =>
      hiddenGroups.has(group) || Boolean(modelExcluded?.has(group)) || isModelFilteredOutOfGroup(group, fact.upstreamModelId);
    const {
      supportedEndpoints: _prevEndpoints,
      supportedProtocols: _prevProtocols,
      preferredEndpoint: _prevPreferredEndpoint,
      preferredProtocol: _prevPreferredProtocol,
      endpointConstrained: _prevConstrained,
      entryMediaType: _prevMediaType,
      groupEndpoints: _prevGroupEndpoints,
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
