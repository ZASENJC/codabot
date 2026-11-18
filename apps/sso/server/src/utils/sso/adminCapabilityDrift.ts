// 上游能力变化检测：比对上游定价里可机读的能力声明与 Coda 当前生效的模型声明，供后台弹窗让管理员选择「直接同步」或「手动同步」。
// 目前上游只在视频模型的 `billing_usage_schema.resolution.enum` 公开分辨率；时长、参考素材数量等不公开，无法检测。
// 不自动改声明（规范要求能力登记不按同步结果自动匹配）：直接同步必须由管理员在后台确认，写入后台声明并记审计。
import { defaultSiteGroupHeaders } from "@coda/identity/endpoints";
import type { PublicSitePricingSnapshot } from "@coda/identity/newApi";
import type { SiteId, TenantId } from "@coda/identity/types";
import { modelCatalogEntrySchema, resolveUpstreamCompatModel, type ModelCatalogEntry } from "@coda/providers/compat";
import { resolveSiteDeclarationState, type UpstreamSiteSettings } from "@coda/sso-data/groupPolicies";
import { z } from "zod";
import { writeAudit } from "@/utils/sso/adminActor";
import type { AdminContext } from "@/utils/sso/adminContext";
import { fetchSitePublicPricing } from "@/utils/sso/adminGroupPolicies";
import { capabilitySpecs, validateAndNormalizeSpecs } from "@/utils/sso/adminSchemas";
import { buildSiteModelCatalogEntry, siteCatalogEntryToFormFields } from "@/utils/sso/adminSiteDeclarations";
import type { SsoDatabase } from "@/utils/sso/database";

type DurationResolutionMap = { duration: number[]; resolution: string[]; modes?: string[] }[];

export type CapabilityDrift = {
  // `<租户>:<模型 ID>`，同步请求与确认记录都用它。
  key: string;
  tenant: TenantId;
  modelId: string;
  label: string;
  field: "resolution";
  current: string[];
  upstream: string[];
  added: string[];
  removed: string[];
  // 当前声明来自后台能力规格还是代码登记（视频渠道适配器或兼容层）。
  declarationSource: "backend" | "code";
  canSync: boolean;
  syncBlockedReason: string | null;
};

type DriftCandidate = CapabilityDrift & { nextMap: DurationResolutionMap | null };

export const capabilityDriftSyncSchema = z.strictObject({
  action: z.literal("syncCapabilityDrift"),
  changes: z.array(z.strictObject({
    key: z.string().trim().min(3).max(300),
    current: z.array(z.string().max(32)).max(512),
    upstream: z.array(z.string().max(32)).min(1).max(32),
  })).min(1).max(256),
});

const sameSet = (a: readonly string[], b: readonly string[]) => a.length === b.length && a.every(item => b.includes(item));

function compareResolutions(
  base: Omit<CapabilityDrift, "current" | "added" | "removed" | "canSync" | "syncBlockedReason">,
  map: DurationResolutionMap | undefined,
): DriftCandidate | null {
  const entries = map ?? [];
  const current = [...new Set(entries.flatMap(entry => entry.resolution))];
  if (sameSet(current, base.upstream)) return null;
  const uniform = entries.every(entry => sameSet(entry.resolution, entries[0]!.resolution));
  // 只在能无歧义替换时允许直接同步：各生成方式共用同一组分辨率，且渠道本身接受分辨率参数。
  const blocked = !entries.length
    ? "当前声明没有时长与分辨率组合，需人工登记"
    : !current.length
      ? "该模型的渠道不接受分辨率参数，需人工核对上游插件"
      : !uniform
        ? "各生成方式的分辨率不同，无法统一替换，需人工处理"
        : null;
  return {
    ...base,
    current,
    added: base.upstream.filter(item => !current.includes(item)),
    removed: current.filter(item => !base.upstream.includes(item)),
    canSync: !blocked,
    syncBlockedReason: blocked,
    nextMap: blocked ? null : entries.map(entry => ({ ...entry, resolution: [...base.upstream] })),
  };
}

function compatVideoMap(modelId: string): DurationResolutionMap | undefined {
  const compat = resolveUpstreamCompatModel(modelId);
  return compat.type === "video" ? compat.durationResolutionMap : undefined;
}

// Coda 渠道：上游分辨率取自各模型定价来源渠道的目录（目录刷新时由 `/api/pricing` 带出）。
async function readCodaDrifts(sql: SsoDatabase["sql"], lock: boolean): Promise<DriftCandidate[]> {
  const rows = (lock
    ? await sql`
        SELECT mp."modelId", mp."label", mp."specs",
               cc."catalog"->'modelMetadata'->mp."modelId"->'pricing'->'usageResolutions' AS "upstream"
        FROM "modelPrices" mp
        LEFT JOIN "channelCatalogs" cc ON cc."channelId" = mp."pricingSourceChannelId"
        WHERE mp."mediaType" = 'video' AND mp."pricingSyncStatus" IN ('synced', 'stale')
        ORDER BY mp."modelId" ASC
        FOR UPDATE OF mp
      `
    : await sql`
        SELECT mp."modelId", mp."label", mp."specs",
               cc."catalog"->'modelMetadata'->mp."modelId"->'pricing'->'usageResolutions' AS "upstream"
        FROM "modelPrices" mp
        LEFT JOIN "channelCatalogs" cc ON cc."channelId" = mp."pricingSourceChannelId"
        WHERE mp."mediaType" = 'video' AND mp."pricingSyncStatus" IN ('synced', 'stale')
        ORDER BY mp."modelId" ASC
      `) as { modelId: string; label: string; specs: Record<string, unknown> | null; upstream: unknown }[];
  return rows.flatMap(row => {
    const upstream = Array.isArray(row.upstream) ? row.upstream.filter((item): item is string => typeof item === "string") : [];
    if (!upstream.length) return [];
    const declared = capabilitySpecs(row.specs).durationResolutionMap as DurationResolutionMap | undefined;
    const drift = compareResolutions({
      key: `coda:${row.modelId}`,
      tenant: "coda",
      modelId: row.modelId,
      label: row.label,
      field: "resolution",
      upstream,
      declarationSource: declared ? "backend" : "code",
    }, declared ?? compatVideoMap(row.modelId));
    return drift ? [drift] : [];
  });
}

type SiteDeclarationRow = { modelId: string; spec: unknown; enabled: boolean };

async function readSiteState(sql: SsoDatabase["sql"], site: AdminContext["sites"]["sites"][number]) {
  const [declarations, settingsRows] = await Promise.all([
    sql`SELECT "modelId", "spec", "enabled" FROM "siteModelDeclarations" WHERE "tenant" = ${site.id}` as Promise<SiteDeclarationRow[]>,
    sql`
      SELECT to_jsonb("groupHeaders") AS "groupHeaders", "declaredModelsOnly", "revision"::text AS "revision"
      FROM "upstreamSiteSettings" WHERE "tenant" = ${site.id}
    ` as Promise<{ groupHeaders: UpstreamSiteSettings["groupHeaders"]; declaredModelsOnly: boolean; revision: string }[]>,
  ]);
  const settings = settingsRows[0] ? { tenant: site.id, ...settingsRows[0] } : null;
  return { declarations, state: resolveSiteDeclarationState(site, { declarations, settings }) };
}

// 站点：上游分辨率取自站点公开 `/api/pricing`；只比对当前会向用户列出的模型（已启用声明，或开放模式下的未声明模型）。
function siteDrifts(
  siteId: SiteId,
  snapshot: PublicSitePricingSnapshot,
  state: ReturnType<typeof resolveSiteDeclarationState>,
): DriftCandidate[] {
  return Object.entries(snapshot.modelResolutions).flatMap(([modelId, upstream]) => {
    if (state.disabledModels.has(modelId)) return [];
    const declared = state.declaredMap.get(modelId);
    if (!declared && state.declaredModelsOnly) return [];
    const spec: ModelCatalogEntry | ReturnType<typeof resolveUpstreamCompatModel> = declared ?? resolveUpstreamCompatModel(modelId);
    if (spec.type !== "video") return [];
    const drift = compareResolutions({
      key: `${siteId}:${modelId}`,
      tenant: siteId,
      modelId,
      label: spec.label || modelId,
      field: "resolution",
      upstream,
      declarationSource: declared ? "backend" : "code",
    }, spec.durationResolutionMap);
    return drift ? [drift] : [];
  });
}

async function fetchSiteSnapshots(sites: AdminContext["sites"]["sites"], fresh = false) {
  return Promise.all(sites.map(async site => ({ site, snapshot: await fetchSitePublicPricing(site, fresh) })));
}

const stripInternal = ({ nextMap: _nextMap, ...drift }: DriftCandidate): CapabilityDrift => drift;

// 只读：后台打开、刷新与同步后读取。站点公开定价读取失败时跳过该站点（进程内缓存 30 秒），不影响其他来源。
export async function readCapabilityDrifts(ctx: AdminContext): Promise<CapabilityDrift[]> {
  const [coda, sites] = await Promise.all([readCodaDrifts(ctx.sql, false), fetchSiteSnapshots(ctx.sites.sites)]);
  const siteItems = await Promise.all(sites.map(async ({ site, snapshot }) => {
    if (!snapshot) return [];
    const { state } = await readSiteState(ctx.sql, site);
    return siteDrifts(site.id, snapshot, state);
  }));
  return [...coda, ...siteItems.flat()].map(stripInternal);
}

// 外部读取在事务外完成；事务内按当前数据库重新比对，只同步仍有差异且可无歧义替换的模型。
export async function prepareCapabilityDriftSync(ctx: AdminContext, input: z.infer<typeof capabilityDriftSyncSchema>) {
  const selectedSites = ctx.sites.sites.filter(site => input.changes.some(change => change.key.startsWith(site.id + ":")));
  const sites = await fetchSiteSnapshots(selectedSites, true);
  return async (tx: SsoDatabase["sql"], actorId: string, ip: string) => {
    const wanted = new Map(input.changes.map(change => [change.key, change]));
    const synced: string[] = [];
    const skipped: { key: string; reason: string }[] = [];

    function approved(drift: DriftCandidate) {
      const expected = wanted.get(drift.key);
      if (!expected) return false;
      wanted.delete(drift.key);
      if (sameSet(drift.current, expected.current) && sameSet(drift.upstream, expected.upstream)) return true;
      skipped.push({ key: drift.key, reason: "能力声明已变化，请刷新后重新确认" });
      return false;
    }

    const codaDrifts = input.changes.some(change => change.key.startsWith("coda:")) ? await readCodaDrifts(tx, true) : [];
    for (const drift of codaDrifts) {
      if (!approved(drift)) continue;
      if (!drift.nextMap) {
        skipped.push({ key: drift.key, reason: drift.syncBlockedReason ?? "无法直接同步" });
        continue;
      }
      const rows = await tx`SELECT "specs" FROM "modelPrices" WHERE "modelId" = ${drift.modelId}` as { specs: Record<string, unknown> | null }[];
      const before = capabilitySpecs(rows[0]?.specs);
      let normalized: Record<string, unknown>;
      try {
        normalized = validateAndNormalizeSpecs("video", drift.modelId, { ...before, durationResolutionMap: drift.nextMap });
      } catch (error) {
        // 单个模型校验失败只跳过这一条，与站点分支一致，不回滚整批。
        skipped.push({ key: drift.key, reason: error instanceof Error ? error.message : "后台声明校验未通过" });
        continue;
      }
      await tx`
        UPDATE "modelPrices"
        SET "specs" = COALESCE("specs", '{}'::jsonb) || ${{ durationResolutionMap: normalized.durationResolutionMap }}::jsonb,
            "updatedAt" = now()
        WHERE "modelId" = ${drift.modelId}
      `;
      await writeAudit(tx, {
        actorId,
        targetType: "modelPrice",
        targetId: drift.modelId,
        beforeSummary: { capabilitySync: "resolution", resolutions: drift.current, source: drift.declarationSource },
        afterSummary: { capabilitySync: "resolution", resolutions: drift.upstream, durationResolutionMap: normalized.durationResolutionMap },
        ip,
      });
      synced.push(drift.key);
    }

    for (const { site, snapshot } of sites) {
      const siteKeys = [...wanted.keys()].filter(key => key.startsWith(`${site.id}:`));
      if (!siteKeys.length) continue;
      if (!snapshot) {
        for (const key of siteKeys) {
          wanted.delete(key);
          skipped.push({ key, reason: "站点定价暂时读取失败，请稍后重试" });
        }
        continue;
      }
      await tx`
        INSERT INTO "upstreamSiteSettings" ("tenant", "groupHeaders", "declaredModelsOnly", "revision")
        VALUES (${site.id}, ARRAY(SELECT jsonb_array_elements_text(${defaultSiteGroupHeaders}::jsonb)), ${site.models !== null}, 1)
        ON CONFLICT ("tenant") DO NOTHING
      `;
      const { declarations, state } = await readSiteState(tx, site);
      for (const drift of siteDrifts(site.id, snapshot, state)) {
        if (!approved(drift)) continue;
        if (!drift.nextMap) {
          skipped.push({ key: drift.key, reason: drift.syncBlockedReason ?? "无法直接同步" });
          continue;
        }
        const existing = declarations.find(row => row.modelId === drift.modelId);
        const baseEntry = state.declaredMap.get(drift.modelId) ?? modelCatalogEntrySchema.safeParse(resolveUpstreamCompatModel(drift.modelId)).data;
        if (!baseEntry) {
          skipped.push({ key: drift.key, reason: "代码声明无法转换为后台声明，需人工登记" });
          continue;
        }
        let spec: ModelCatalogEntry;
        try {
          const fields = siteCatalogEntryToFormFields(drift.modelId, baseEntry);
          spec = buildSiteModelCatalogEntry({ ...fields, specs: { ...fields.specs, durationResolutionMap: drift.nextMap } });
        } catch (error) {
          skipped.push({ key: drift.key, reason: error instanceof Error ? error.message : "后台声明校验未通过" });
          continue;
        }
        await tx`
          INSERT INTO "siteModelDeclarations" ("tenant", "modelId", "spec", "enabled", "updatedAt")
          VALUES (${site.id}, ${drift.modelId}, ${spec}::jsonb, true, now())
          ON CONFLICT ("tenant", "modelId") DO UPDATE SET "spec" = EXCLUDED."spec", "updatedAt" = now()
        `;
        await writeAudit(tx, {
          actorId,
          targetType: "siteModelDeclaration",
          targetId: drift.key,
          beforeSummary: existing
            ? { capabilitySync: "resolution", resolutions: drift.current, source: "backend" }
            : { capabilitySync: "resolution", resolutions: drift.current, source: "code" },
          afterSummary: { capabilitySync: "resolution", resolutions: drift.upstream, durationResolutionMap: drift.nextMap },
          ip,
        });
        synced.push(drift.key);
      }
    }

    for (const key of wanted.keys()) skipped.push({ key, reason: "当前已与上游一致或模型不在比对范围内" });
    return { synced, skipped };
  };
}
