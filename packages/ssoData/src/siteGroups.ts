import type { SiteEntitlement, SiteModelMetadata, TenantId } from "@coda/identity/types";
import type { SsoDatabase } from "./database";

// 管理员可设置分组显示的站点租户。ACT: 目前只开放 siteB（XPeach）；要开放 siteA 时加进这里，并在后台加租户切换。
export const siteGroupVisibilityTenants: readonly TenantId[] = ["siteB"];

// 同一进程内同一分组的目录写入间隔：最多每小时刷新一次最近出现时间。
const recordIntervalMs = 60 * 60 * 1000;
const maxRecordedKeys = 4096;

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

  // 每次读取权益都实时查库，隐藏设置保存后下一请求即生效；查询失败按服务故障处理，不放行被隐藏的分组。
  async function hiddenGroups(tenant: TenantId): Promise<Set<string>> {
    if (!siteGroupVisibilityTenants.includes(tenant)) return new Set();
    const rows = await database.sql`
      SELECT "groupId" FROM "siteGroups" WHERE "tenant" = ${tenant} AND "hidden" = true
    ` as { groupId: string }[];
    return new Set(rows.map(row => row.groupId));
  }

  // 后台的分组目录：只写新出现或超过刷新间隔的分组。写入在后台进行，失败只记日志，不影响本次权益。
  function record(tenant: TenantId, raw: SiteEntitlement) {
    if (!siteGroupVisibilityTenants.includes(tenant)) return;
    const now = Date.now();
    const pending = collectSiteGroups(raw).filter(groupId => {
      const known = recorded.get(`${tenant}\n${groupId}`);
      return !known || now - known >= recordIntervalMs;
    });
    if (!pending.length) return;
    if (recorded.size + pending.length > maxRecordedKeys) recorded.clear();
    for (const groupId of pending) recorded.set(`${tenant}\n${groupId}`, now);
    void database.sql`
      INSERT INTO "siteGroups" ("tenant", "groupId", "lastSeenAt")
      SELECT ${tenant}, item."groupId", now()
      FROM jsonb_to_recordset(${pending.map(groupId => ({ groupId }))}::jsonb) AS item("groupId" text)
      ON CONFLICT ("tenant", "groupId") DO UPDATE SET "lastSeenAt" = EXCLUDED."lastSeenAt"
    `.catch(error => {
      for (const groupId of pending) recorded.delete(`${tenant}\n${groupId}`);
      console.warn("站点分组目录写入失败", { tenant, count: pending.length, message: error instanceof Error ? error.message : String(error) });
    });
  }

  return { hiddenGroups, record };
}
