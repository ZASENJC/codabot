import type { SiteEntitlement, SiteModelMetadata, TenantId } from "@coda/identity/types";
import type { SsoDatabase } from "./database";

// 管理员可设置分组显示的站点租户。ACT: 目前只开放 siteB（XPeach）；要开放 siteA 时加进这里，并在后台加租户切换。
export const siteGroupVisibilityTenants: readonly TenantId[] = ["siteB"];

// 同一进程内同一分组的目录写入间隔：名称不变时最多每小时刷新一次最近出现时间。
const recordIntervalMs = 60 * 60 * 1000;
const maxRecordedKeys = 4096;

export type SiteGroupEntry = { groupId: string; label: string };

// 从站点原始权益中取出用户可用的分组：有条目的分组带站点分组名，只出现在可用分组列表里的用分组 ID 作名称。
export function collectSiteGroups(raw: SiteEntitlement): SiteGroupEntry[] {
  const labels = new Map<string, string>();
  for (const meta of Object.values(raw.modelMetadata ?? {})) {
    for (const group of [meta.group, ...(meta.groups ?? [])]) {
      const id = group?.trim();
      if (!id || id.length > 256) continue;
      const label = id === meta.group?.trim() ? meta.groupLabel?.trim() : undefined;
      if (label || !labels.has(id)) labels.set(id, (label || labels.get(id) || id).slice(0, 512));
    }
  }
  return [...labels].map(([groupId, label]) => ({ groupId, label }));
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
  const recorded = new Map<string, { label: string; at: number }>();

  // 每次读取权益都实时查库，隐藏设置保存后下一请求即生效；查询失败按服务故障处理，不放行被隐藏的分组。
  async function hiddenGroups(tenant: TenantId): Promise<Set<string>> {
    if (!siteGroupVisibilityTenants.includes(tenant)) return new Set();
    const rows = await database.sql`
      SELECT "groupId" FROM "siteGroups" WHERE "tenant" = ${tenant} AND "hidden" = true
    ` as { groupId: string }[];
    return new Set(rows.map(row => row.groupId));
  }

  // 后台的分组目录：只写新出现、改名或超过刷新间隔的分组。写入在后台进行，失败只记日志，不影响本次权益。
  function record(tenant: TenantId, raw: SiteEntitlement) {
    if (!siteGroupVisibilityTenants.includes(tenant)) return;
    const now = Date.now();
    const pending = collectSiteGroups(raw).filter(group => {
      const known = recorded.get(`${tenant}\n${group.groupId}`);
      return !known || known.label !== group.label || now - known.at >= recordIntervalMs;
    });
    if (!pending.length) return;
    if (recorded.size + pending.length > maxRecordedKeys) recorded.clear();
    for (const group of pending) recorded.set(`${tenant}\n${group.groupId}`, { label: group.label, at: now });
    void database.sql`
      INSERT INTO "siteGroups" ("tenant", "groupId", "label", "lastSeenAt")
      SELECT ${tenant}, item."groupId", item."label", now()
      FROM jsonb_to_recordset(${pending}::jsonb) AS item("groupId" text, "label" text)
      ON CONFLICT ("tenant", "groupId") DO UPDATE SET "label" = EXCLUDED."label", "lastSeenAt" = EXCLUDED."lastSeenAt"
    `.catch(error => {
      for (const group of pending) recorded.delete(`${tenant}\n${group.groupId}`);
      console.warn("站点分组目录写入失败", { tenant, count: pending.length, message: error instanceof Error ? error.message : String(error) });
    });
  }

  return { hiddenGroups, record };
}
