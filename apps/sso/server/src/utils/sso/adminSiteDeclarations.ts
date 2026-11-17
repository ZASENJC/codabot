import { defaultSiteGroupHeaders, endpointFamilyOf, orderEndpointTypes, parseSiteGroupHeaders } from "@coda/identity/endpoints";
import { endpointTypes, type EndpointType, type SiteGroupHeaderName, type SiteId, type TenantId } from "@coda/identity/types";
import { getDirectMusicCapabilities } from "@coda/music";
import { findVideoChannelAdapter, modelCatalogEntrySchema, resolveUpstreamCompatModel, type ModelCatalogEntry } from "@coda/providers/compat";
import { writeAudit } from "@/utils/sso/adminActor";
import type { AdminContext, AdminSaveInput } from "@/utils/sso/adminContext";
import {
  capabilitySpecs,
  modelIdSchema,
  siteModelSaveSchema,
  siteSettingsSaveSchema,
  siteTenantSchema,
  validateAndNormalizeSpecs,
} from "@/utils/sso/adminSchemas";
import type { SsoDatabase } from "@/utils/sso/database";
import type { SsoSites } from "@coda/sso-data/sites";

export type SiteAdminMediaType = "text" | "image" | "video" | "audio" | "music";

export type SiteSettingsView = {
  tenant: SiteId;
  groupHeaders: SiteGroupHeaderName[];
  declaredModelsOnly: boolean;
  revision: string;
  updatedAt: string | null;
};

const envelopeSpecKeys = new Set(["id", "label", "type", "protocol", "maxOutputTokens"]);
const endpointTypeSet: ReadonlySet<string> = new Set(endpointTypes);

function assertSiteTenant(rawTenant: TenantId | undefined): SiteId {
  const parsed = siteTenantSchema.safeParse(rawTenant ?? "siteA");
  if (!parsed.success) {
    throw Object.assign(new Error("仅支持站点租户（siteA / siteB）"), { status: 400 });
  }
  return parsed.data;
}

export function siteCatalogEntryToFormFields(modelId: string, entry: ModelCatalogEntry): {
  modelId: string;
  label: string;
  mediaType: SiteAdminMediaType;
  defaultMaxTokens: number | null;
  specs: Record<string, unknown>;
} {
  const mediaType: SiteAdminMediaType =
    entry.type === "audio" && entry.protocol === "newApiMusicAsync" ? "music" : entry.type;
  const defaultMaxTokens = entry.type === "text" && typeof entry.maxOutputTokens === "number"
    ? entry.maxOutputTokens
    : null;
  const rawRest = Object.fromEntries(
    Object.entries(entry).filter(([key]) => !envelopeSpecKeys.has(key)),
  );
  return {
    modelId,
    label: entry.label,
    mediaType,
    defaultMaxTokens,
    specs: capabilitySpecs(rawRest),
  };
}

export function buildSiteModelCatalogEntry(input: {
  modelId: string;
  label: string;
  mediaType: SiteAdminMediaType;
  defaultMaxTokens?: number | null;
  specs: Record<string, unknown>;
}): ModelCatalogEntry {
  const normalizedSpecs = validateAndNormalizeSpecs(input.mediaType, input.modelId, input.specs);
  if (input.mediaType !== "text" && input.defaultMaxTokens !== undefined && input.defaultMaxTokens !== null) {
    throw Object.assign(new Error("仅文本模型支持设置最大输出 Token"), { status: 400 });
  }
  const typeAndProtocol =
    input.mediaType === "text" ? { type: "text" as const, protocol: "openaiChatCompletions" as const }
    : input.mediaType === "image" ? { type: "image" as const, protocol: "openaiImages" as const }
    : input.mediaType === "video" ? { type: "video" as const, protocol: "newApiVideoAsync" as const }
    : input.mediaType === "audio" ? { type: "audio" as const, protocol: "openaiSpeech" as const }
    : { type: "audio" as const, protocol: "newApiMusicAsync" as const };
  const candidate = {
    id: input.modelId,
    label: input.label.trim(),
    ...typeAndProtocol,
    ...(input.mediaType === "text" && typeof input.defaultMaxTokens === "number"
      ? { maxOutputTokens: input.defaultMaxTokens }
      : {}),
    ...normalizedSpecs,
  };
  const parsed = modelCatalogEntrySchema.safeParse(candidate);
  if (!parsed.success) {
    throw Object.assign(new Error(parsed.error.issues[0]?.message || "站点模型能力声明格式无效"), { status: 400 });
  }
  return parsed.data;
}

export async function readSiteSettingsView(
  sql: SsoDatabase["sql"],
  site: SsoSites["sites"][number],
): Promise<SiteSettingsView> {
  const rows = await sql`
    SELECT "tenant", to_jsonb("groupHeaders") AS "groupHeaders", "declaredModelsOnly",
           "revision"::text AS "revision", "updatedAt"
    FROM "upstreamSiteSettings"
    WHERE "tenant" = ${site.id}
  ` as {
    tenant: SiteId;
    groupHeaders: unknown;
    declaredModelsOnly: boolean;
    revision: string;
    updatedAt: Date;
  }[];
  const row = rows[0];
  if (!row) {
    return {
      tenant: site.id,
      groupHeaders: [...defaultSiteGroupHeaders],
      declaredModelsOnly: site.models !== null,
      revision: "0",
      updatedAt: null,
    };
  }
  return {
    tenant: site.id,
    groupHeaders: parseSiteGroupHeaders(row.groupHeaders, []),
    declaredModelsOnly: row.declaredModelsOnly === true,
    revision: String(row.revision),
    updatedAt: row.updatedAt.toISOString(),
  };
}

function suggestCandidateForm(modelId: string, groups: readonly string[], observedEndpoints: readonly EndpointType[]) {
  const compat = resolveUpstreamCompatModel(modelId, { groups });
  const parsedCompat = modelCatalogEntrySchema.safeParse(compat);
  const baseFields = parsedCompat.success
    ? siteCatalogEntryToFormFields(modelId, parsedCompat.data)
    : {
        modelId,
        label: compat.label || modelId,
        mediaType: (compat.type === "audio" && compat.protocol === "newApiMusicAsync" ? "music" : compat.type) as SiteAdminMediaType,
        defaultMaxTokens: compat.type === "text" && typeof compat.maxOutputTokens === "number" ? compat.maxOutputTokens : null,
        specs: capabilitySpecs(
          Object.fromEntries(Object.entries(compat).filter(([key]) => !envelopeSpecKeys.has(key))),
        ),
      };
  let mediaType = baseFields.mediaType;
  if (mediaType === "text" && observedEndpoints.length > 0) {
    const families = new Set(observedEndpoints.map(ep => endpointFamilyOf[ep]));
    if (families.size === 1) {
      if (families.has("video")) mediaType = "video";
      else if (families.has("music")) mediaType = "music";
      else if (families.has("image")) mediaType = "image";
      else if (families.has("speech") || families.has("audioGeneration")) mediaType = "audio";
    }
  }
  let specs = baseFields.specs;
  if (mediaType !== baseFields.mediaType) {
    specs = {};
  }
  if (mediaType === "music" && !specs.music) {
    const directMusic = getDirectMusicCapabilities(modelId);
    if (directMusic) specs = { ...specs, music: directMusic };
  }
  try {
    specs = validateAndNormalizeSpecs(mediaType, modelId, specs);
  } catch {
    specs = {};
  }
  const registrationGap: "videoAdapter" | "musicCapability" | "genericSpecs" =
    mediaType === "video" && !findVideoChannelAdapter(modelId)
      ? "videoAdapter"
      : mediaType === "music" && !specs.music && !getDirectMusicCapabilities(modelId)
        ? "musicCapability"
        : "genericSpecs";
  return {
    label: baseFields.label || modelId,
    mediaType,
    defaultMaxTokens: mediaType === "text" ? baseFields.defaultMaxTokens : null,
    specs,
    registrationGap,
  };
}

export async function readAdminSiteModels(ctx: AdminContext, rawTenant?: TenantId) {
  const tenant = assertSiteTenant(rawTenant);
  const site = ctx.sites.sites.find(item => item.id === tenant);
  if (!site) throw Object.assign(new Error("不支持的站点租户"), { status: 400 });

  const [declRows, observedRows, siteSettings] = await Promise.all([
    ctx.sql`
      SELECT "modelId", "spec", "enabled", "updatedAt"
      FROM "siteModelDeclarations"
      WHERE "tenant" = ${tenant}
      ORDER BY "modelId" ASC
    ` as Promise<{
      modelId: string;
      spec: unknown;
      enabled: boolean;
      updatedAt: Date;
    }[]>,
    ctx.sql`
      SELECT "modelId",
             to_jsonb(array_agg("groupId" ORDER BY "groupId" ASC)) AS "groups",
             MAX("lastSeenAt") AS "lastSeenAt",
             jsonb_agg(to_jsonb("declaredEndpoints")) AS "endpointSets"
      FROM "siteGroupModels"
      WHERE "tenant" = ${tenant}
      GROUP BY "modelId"
      ORDER BY "modelId" ASC
      LIMIT 4096
    ` as Promise<{
      modelId: string;
      groups: unknown;
      lastSeenAt: Date;
      endpointSets: unknown;
    }[]>,
    readSiteSettingsView(ctx.sql, site),
  ]);

  const observedMap = new Map<string, {
    groups: string[];
    observedEndpoints: EndpointType[];
    lastSeenAt: string;
  }>();
  for (const row of observedRows) {
    const groups = Array.isArray(row.groups)
      ? row.groups.filter((g): g is string => typeof g === "string" && g.length > 0)
      : [];
    const foundEndpoints = new Set<EndpointType>();
    if (Array.isArray(row.endpointSets)) {
      for (const set of row.endpointSets) {
        if (!Array.isArray(set)) continue;
        for (const ep of set) {
          if (typeof ep === "string" && endpointTypeSet.has(ep)) foundEndpoints.add(ep as EndpointType);
        }
      }
    }
    observedMap.set(row.modelId, {
      groups,
      observedEndpoints: orderEndpointTypes(foundEndpoints),
      lastSeenAt: row.lastSeenAt.toISOString(),
    });
  }

  const declaredIds = new Set<string>();
  const items = declRows.flatMap(row => {
    if (!row.spec || typeof row.spec !== "object" || Array.isArray(row.spec)) return [];
    const parsed = modelCatalogEntrySchema.safeParse({ ...(row.spec as Record<string, unknown>), id: row.modelId });
    if (!parsed.success) return [];
    declaredIds.add(row.modelId);
    const fields = siteCatalogEntryToFormFields(row.modelId, parsed.data);
    const obs = observedMap.get(row.modelId);
    return [{
      id: `${tenant}:${row.modelId}`,
      tenant,
      ...fields,
      enabled: row.enabled === true,
      updatedAt: row.updatedAt.toISOString(),
      observedGroups: obs?.groups ?? [],
      observedEndpoints: obs?.observedEndpoints ?? [],
      lastSeenAt: obs?.lastSeenAt ?? null,
    }];
  });

  const candidates = [...observedMap.entries()]
    .filter(([modelId]) => !declaredIds.has(modelId) && modelIdSchema.safeParse(modelId).success)
    .map(([modelId, obs]) => {
      const suggested = suggestCandidateForm(modelId, obs.groups, obs.observedEndpoints);
      return {
        modelId,
        observedGroups: obs.groups,
        observedEndpoints: obs.observedEndpoints,
        lastSeenAt: obs.lastSeenAt,
        currentlyListed: !siteSettings.declaredModelsOnly,
        registrationGap: suggested.registrationGap,
        suggested: {
          label: suggested.label,
          mediaType: suggested.mediaType,
          defaultMaxTokens: suggested.defaultMaxTokens,
          specs: suggested.specs,
        },
      };
    });

  return {
    tenant,
    siteSettings,
    items,
    candidates,
  };
}

export async function readAdminSiteSettings(ctx: AdminContext, rawTenant?: TenantId) {
  const tenant = assertSiteTenant(rawTenant);
  const site = ctx.sites.sites.find(item => item.id === tenant);
  if (!site) throw Object.assign(new Error("不支持的站点租户"), { status: 400 });
  return {
    tenant,
    loginMode: site.loginMode,
    siteSettings: await readSiteSettingsView(ctx.sql, site),
  };
}

export async function saveSiteModel(
  ctx: AdminContext,
  tx: SsoDatabase["sql"],
  { actorId, rawInput, ip }: AdminSaveInput,
) {
  const input = siteModelSaveSchema.parse(rawInput);
  const site = ctx.sites.sites.find(item => item.id === input.tenant);
  if (!site) throw Object.assign(new Error("不支持的站点租户"), { status: 400 });

  // 确保 upstreamSiteSettings 已落库，防止删除最后一条声明后意外回退到环境变量种子。
  await tx`
    INSERT INTO "upstreamSiteSettings" ("tenant", "groupHeaders", "declaredModelsOnly", "revision")
    VALUES (
      ${site.id},
      ARRAY(SELECT jsonb_array_elements_text(${defaultSiteGroupHeaders}::jsonb)),
      ${site.models !== null},
      1
    )
    ON CONFLICT ("tenant") DO NOTHING
  `;

  const existingRows = await tx`
    SELECT "modelId", "spec", "enabled", "updatedAt"
    FROM "siteModelDeclarations"
    WHERE "tenant" = ${input.tenant} AND "modelId" = ${input.modelId}
    FOR UPDATE
  ` as { modelId: string; spec: unknown; enabled: boolean; updatedAt: Date }[];
  const existing = existingRows[0];
  if (input.expectedUpdatedAt === null) {
    if (existing) throw Object.assign(new Error("该模型声明已存在，请刷新后改用编辑"), { status: 409 });
  } else if (!existing || existing.updatedAt.toISOString() !== new Date(input.expectedUpdatedAt).toISOString()) {
    throw Object.assign(new Error("该站点模型声明已被其他操作更新或删除，请刷新后重试"), { status: 409 });
  }
  const prevParsed = existing && existing.spec && typeof existing.spec === "object" && !Array.isArray(existing.spec)
    ? modelCatalogEntrySchema.safeParse({ ...(existing.spec as Record<string, unknown>), id: existing.modelId })
    : undefined;
  const beforeSummary = existing && prevParsed?.success
    ? {
        tenant: input.tenant,
        ...siteCatalogEntryToFormFields(existing.modelId, prevParsed.data),
        enabled: existing.enabled === true,
      }
    : existing
      ? { tenant: input.tenant, modelId: existing.modelId, enabled: existing.enabled === true }
      : null;

  if (input.action === "delete") {
    if (!existing) {
      throw Object.assign(new Error("该站点模型声明不存在或已被删除"), { status: 404 });
    }
    await tx`
      DELETE FROM "siteModelDeclarations"
      WHERE "tenant" = ${input.tenant} AND "modelId" = ${input.modelId}
    `;
    await writeAudit(tx, {
      actorId,
      targetType: "siteModelDeclaration",
      targetId: `${input.tenant}:${input.modelId}`,
      beforeSummary,
      afterSummary: null,
      ip,
    });
    return {
      id: `${input.tenant}:${input.modelId}`,
      tenant: input.tenant,
      modelId: input.modelId,
      deleted: true,
    };
  }

  const spec = buildSiteModelCatalogEntry({
    modelId: input.modelId,
    label: input.label,
    mediaType: input.mediaType,
    defaultMaxTokens: input.defaultMaxTokens,
    specs: input.specs,
  });
  if (input.enabled && input.mediaType === "music" && !("music" in spec && spec.music) && !getDirectMusicCapabilities(input.modelId)) {
    throw Object.assign(new Error("启用音乐模型前，必须在能力规格 music 或代码音乐档案中按精确模型 ID 登记能力"), { status: 400 });
  }
  const savedRows = await tx`
    INSERT INTO "siteModelDeclarations" ("tenant", "modelId", "spec", "enabled", "updatedAt")
    VALUES (${input.tenant}, ${input.modelId}, ${spec}::jsonb, ${input.enabled}, now())
    ON CONFLICT ("tenant", "modelId") DO UPDATE
    SET "spec" = EXCLUDED."spec",
        "enabled" = EXCLUDED."enabled",
        "updatedAt" = now()
    RETURNING "modelId", "spec", "enabled", "updatedAt"
  ` as { modelId: string; spec: ModelCatalogEntry; enabled: boolean; updatedAt: Date }[];
  const saved = savedRows[0]!;
  const fields = siteCatalogEntryToFormFields(saved.modelId, spec);
  await writeAudit(tx, {
    actorId,
    targetType: "siteModelDeclaration",
    targetId: `${input.tenant}:${input.modelId}`,
    beforeSummary,
    afterSummary: {
      tenant: input.tenant,
      ...fields,
      enabled: saved.enabled === true,
    },
    ip,
  });
  return {
    id: `${input.tenant}:${saved.modelId}`,
    tenant: input.tenant,
    ...fields,
    enabled: saved.enabled === true,
    updatedAt: saved.updatedAt.toISOString(),
  };
}

export async function saveSiteSettings(
  ctx: AdminContext,
  tx: SsoDatabase["sql"],
  { actorId, rawInput, ip }: AdminSaveInput,
) {
  const input = siteSettingsSaveSchema.parse(rawInput);
  const site = ctx.sites.sites.find(item => item.id === input.tenant);
  if (!site) throw Object.assign(new Error("不支持的站点租户"), { status: 400 });

  const groupHeaders = parseSiteGroupHeaders(input.groupHeaders, []);
  if (site.loginMode === "partner" && groupHeaders.length === 0) {
    throw Object.assign(new Error("合作站点协议（partner 登录模式）至少需要保留一个分组请求头"), { status: 400 });
  }

  const existingRows = await tx`
    SELECT "tenant", to_jsonb("groupHeaders") AS "groupHeaders", "declaredModelsOnly",
           "revision"::text AS "revision", "updatedAt"
    FROM "upstreamSiteSettings"
    WHERE "tenant" = ${input.tenant}
    FOR UPDATE
  ` as {
    tenant: SiteId;
    groupHeaders: unknown;
    declaredModelsOnly: boolean;
    revision: string;
    updatedAt: Date;
  }[];
  const existing = existingRows[0];
  const currentRevision = existing ? String(existing.revision) : "0";
  if (input.expectedRevision !== undefined && input.expectedRevision !== currentRevision) {
    throw Object.assign(new Error("该站点运行参数已被其他操作更新，请刷新后重试"), { status: 409 });
  }

  const beforeSummary = existing
    ? {
        groupHeaders: parseSiteGroupHeaders(existing.groupHeaders, []),
        declaredModelsOnly: existing.declaredModelsOnly === true,
        revision: String(existing.revision),
      }
    : null;

  const savedRows = await tx`
    INSERT INTO "upstreamSiteSettings" ("tenant", "groupHeaders", "declaredModelsOnly", "revision", "updatedAt")
    VALUES (
      ${input.tenant},
      ARRAY(SELECT jsonb_array_elements_text(${groupHeaders}::jsonb)),
      ${input.declaredModelsOnly},
      1,
      now()
    )
    ON CONFLICT ("tenant") DO UPDATE
    SET "groupHeaders" = EXCLUDED."groupHeaders",
        "declaredModelsOnly" = EXCLUDED."declaredModelsOnly",
        "revision" = "upstreamSiteSettings"."revision" + 1,
        "updatedAt" = now()
    RETURNING "tenant", to_jsonb("groupHeaders") AS "groupHeaders", "declaredModelsOnly",
              "revision"::text AS "revision", "updatedAt"
  ` as {
    tenant: SiteId;
    groupHeaders: unknown;
    declaredModelsOnly: boolean;
    revision: string;
    updatedAt: Date;
  }[];
  const saved = savedRows[0]!;
  await writeAudit(tx, {
    actorId,
    targetType: "upstreamSiteSettings",
    targetId: input.tenant,
    beforeSummary,
    afterSummary: {
      groupHeaders,
      declaredModelsOnly: saved.declaredModelsOnly === true,
      revision: String(saved.revision),
    },
    ip,
  });

  return {
    id: input.tenant,
    tenant: input.tenant,
    siteSettings: {
      tenant: input.tenant,
      groupHeaders,
      declaredModelsOnly: saved.declaredModelsOnly === true,
      revision: String(saved.revision),
      updatedAt: saved.updatedAt.toISOString(),
    },
  };
}
