import { declaredEndpointsOf, orderEndpointTypes } from "@coda/identity/endpoints";
import type { EndpointType, SiteEntitlement, SiteModelMetadata, TenantId } from "@coda/identity/types";
import type { SsoDatabase } from "./database";

// 管理员可设置分组策略与观察目录的站点租户。
export const siteGroupVisibilityTenants: readonly TenantId[] = ["siteA", "siteB"];

// 同一进程内同一分组与分组×模型的目录写入间隔：最多每小时刷新一次最近出现时间（端点声明变化时立即刷新）。
const recordIntervalMs = 60 * 60 * 1000;
const maxRecordedKeys = 4096;
const maxRecordedModelKeys = 32768;
const maxBatchModels = 4096;

export type ObservedSiteGroupModel = {
  groupId: string;
  modelId: string;
  declaredEndpoints: EndpointType[];
};

// 从站点原始权益中取出用户可用的分组 ID（不读取上游分组介绍）。
export function collectSiteGroups(raw: SiteEntitlement): string[] {
  const ids = new Set<string>();
  for (const meta of Object.values(raw.modelMetadata ?? {})) {
    for (const group of [meta.group, ...(meta.groups ?? [])]) {
      const id = group?.trim();
      if (id && id.length <= 256) ids.add(id);
    }
  }
  return [...ids];
}

// 从站点原始权益与分组级端点声明中提取 (groupId, modelId, declaredEndpoints) 供后台观察目录写入（§9.3）。
export function collectSiteGroupModels(raw: SiteEntitlement): ObservedSiteGroupModel[] {
  const metadataMap = raw.modelMetadata ?? {};
  const merged = new Map<string, ObservedSiteGroupModel>();

  // 第一遍处理主条目（含仅出现在 meta.groups 中、未生成独立变体的订阅分组等）。
  for (const [entryId, meta] of Object.entries(metadataMap)) {
    if (!meta || meta.upstreamModelId !== undefined) continue;
    const modelId = entryId.trim();
    if (!modelId || modelId.length > 256) continue;
    const fallbackEndpoints = orderEndpointTypes(declaredEndpointsOf(meta));
    for (const rawGroup of [meta.group, ...(meta.groups ?? [])]) {
      const groupId = rawGroup?.trim();
      if (!groupId || groupId.length > 256) continue;
      const fromGroupMap = meta.groupEndpoints?.[groupId];
      const declaredEndpoints = fromGroupMap ? orderEndpointTypes(fromGroupMap) : fallbackEndpoints;
      merged.set(`${groupId}\n${modelId}`, { groupId, modelId, declaredEndpoints });
    }
  }

  // 第二遍用独立 `@分组` 变体条目精确覆盖该分组的端点声明。
  for (const meta of Object.values(metadataMap)) {
    if (!meta?.upstreamModelId) continue;
    const modelId = meta.upstreamModelId.trim();
    const groupId = meta.group?.trim();
    if (!modelId || modelId.length > 256 || !groupId || groupId.length > 256) continue;
    const declaredEndpoints = orderEndpointTypes(declaredEndpointsOf(meta));
    merged.set(`${groupId}\n${modelId}`, { groupId, modelId, declaredEndpoints });
  }

  return [...merged.values()];
}

// 隐藏只做收窄：条目分组被隐藏的不列出（网关据此拒绝调用），其余条目的可用分组与倍率去掉被隐藏的分组。
// 条目 ID 的含义不随隐藏改变：主分组被隐藏时原模型 ID 那条直接不列，不改指向其他分组。
export function hideSiteGroups(entitlement: SiteEntitlement, hidden: ReadonlySet<string>): SiteEntitlement {
  if (!hidden.size) return entitlement;
  const metadata = entitlement.modelMetadata ?? {};
  const modelIds = entitlement.modelIds.filter(id => {
    const group = metadata[id]?.group;
    return !group || !hidden.has(group);
  });
  const modelMetadata: Record<string, SiteModelMetadata> = {};
  for (const id of modelIds) {
    const meta = metadata[id];
    if (!meta) continue;
    const groups = meta.groups?.filter(group => !hidden.has(group));
    const groupRatios = meta.groupRatios
      ? Object.fromEntries(Object.entries(meta.groupRatios).filter(([group]) => !hidden.has(group)))
      : undefined;
    modelMetadata[id] = {
      ...meta,
      ...(groups ? { groups } : {}),
      ...(groupRatios ? { groupRatios } : {}),
    };
  }
  return { ...entitlement, modelIds, modelMetadata };
}

export function createSiteGroups(database: SsoDatabase) {
  const recorded = new Map<string, number>();
  const recordedModels = new Map<string, { at: number; sig: string }>();

  // 每次读取权益都实时查库，隐藏设置保存后下一请求即生效；查询失败按服务故障处理，不放行被隐藏的分组。
  async function hiddenGroups(tenant: TenantId): Promise<Set<string>> {
    if (!siteGroupVisibilityTenants.includes(tenant)) return new Set();
    const rows = await database.sql`
      SELECT "groupId" FROM "siteGroups" WHERE "tenant" = ${tenant} AND "hidden" = true
    ` as { groupId: string }[];
    return new Set(rows.map(row => row.groupId));
  }

  // 后台的分组与分组×模型观察目录：只写新出现、端点声明变化或超过刷新间隔的记录。后台异步写入，失败只记日志，不影响本次权益。
  function record(tenant: TenantId, raw: SiteEntitlement) {
    if (!siteGroupVisibilityTenants.includes(tenant)) return;
    const now = Date.now();
    const pending = collectSiteGroups(raw).filter(groupId => {
      const known = recorded.get(`${tenant}\n${groupId}`);
      return !known || now - known >= recordIntervalMs;
    });
    if (pending.length) {
      if (recorded.size + pending.length > maxRecordedKeys) recorded.clear();
      for (const groupId of pending) recorded.set(`${tenant}\n${groupId}`, now);
      void database.sql`
        INSERT INTO "siteGroups" ("tenant", "groupId", "lastSeenAt")
        SELECT ${tenant}, item."groupId", now()
        FROM jsonb_to_recordset(${pending.map(groupId => ({ groupId }))}::jsonb) AS item("groupId" text)
        ON CONFLICT ("tenant", "groupId") DO UPDATE SET "lastSeenAt" = EXCLUDED."lastSeenAt"
      `.catch(error => {
        for (const groupId of pending) {
          if (recorded.get(`${tenant}\n${groupId}`) === now) recorded.delete(`${tenant}\n${groupId}`);
        }
        console.warn("站点分组目录写入失败", { tenant, count: pending.length, message: error instanceof Error ? error.message : String(error) });
      });
    }

    const pendingModels = collectSiteGroupModels(raw)
      .filter(entry => {
        const key = `${tenant}\n${entry.groupId}\n${entry.modelId}`;
        const sig = entry.declaredEndpoints.join(",");
        const known = recordedModels.get(key);
        return !known || known.sig !== sig || now - known.at >= recordIntervalMs;
      })
      .slice(0, maxBatchModels);
    if (pendingModels.length) {
      if (recordedModels.size + pendingModels.length > maxRecordedModelKeys) recordedModels.clear();
      for (const entry of pendingModels) {
        recordedModels.set(`${tenant}\n${entry.groupId}\n${entry.modelId}`, {
          at: now,
          sig: entry.declaredEndpoints.join(","),
        });
      }
      void database.sql`
        INSERT INTO "siteGroupModels" ("tenant", "groupId", "modelId", "declaredEndpoints", "lastSeenAt")
        SELECT
          ${tenant},
          item."groupId",
          item."modelId",
          ARRAY(SELECT jsonb_array_elements_text(COALESCE(item."declaredEndpoints", '[]'::jsonb))),
          now()
        FROM jsonb_to_recordset(${pendingModels}::jsonb) AS item(
          "groupId" text,
          "modelId" text,
          "declaredEndpoints" jsonb
        )
        ON CONFLICT ("tenant", "groupId", "modelId") DO UPDATE SET
          "declaredEndpoints" = EXCLUDED."declaredEndpoints",
          "lastSeenAt" = EXCLUDED."lastSeenAt"
      `.catch(error => {
        for (const entry of pendingModels) {
          const key = `${tenant}\n${entry.groupId}\n${entry.modelId}`;
          if (recordedModels.get(key)?.at === now) recordedModels.delete(key);
        }
        console.warn("站点分组模型观察目录写入失败", { tenant, count: pendingModels.length, message: error instanceof Error ? error.message : String(error) });
      });
    }
  }

  return { hiddenGroups, record };
}
