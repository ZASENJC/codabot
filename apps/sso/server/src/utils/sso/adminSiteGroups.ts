import { z } from "zod";
import type { TenantId } from "@coda/identity/types";
import { siteGroupVisibilityTenants } from "@coda/sso-data/siteGroups";
import type { SsoDatabase } from "@/utils/sso/database";
import type { AdminSaveInput } from "@/utils/sso/adminContext";
import { writeAudit } from "@/utils/sso/adminActor";

const siteGroupSaveSchema = z.strictObject({
  tenant: z.string().refine((value): value is TenantId => siteGroupVisibilityTenants.includes(value as TenantId), "该站点不支持分组显示设置"),
  groupId: z.string().min(1).max(256),
  hidden: z.boolean(),
});

type SiteGroupRow = {
  tenant: TenantId;
  groupId: string;
  hidden: boolean;
  firstSeenAt: Date;
  lastSeenAt: Date;
  updatedAt: Date;
};

function toItem(row: SiteGroupRow) {
  return {
    id: `${row.tenant}:${row.groupId}`,
    tenant: row.tenant,
    groupId: row.groupId,
    hidden: row.hidden,
    firstSeenAt: row.firstSeenAt.toISOString(),
    lastSeenAt: row.lastSeenAt.toISOString(),
    updatedAt: row.updatedAt.toISOString(),
  };
}

// 站点分组显示：目录由用户读取权益时自动收集，管理员只切换显示与隐藏，对该租户全体用户生效。
export async function readSiteGroups(sql: SsoDatabase["sql"], tenant?: TenantId) {
  if (tenant !== undefined && !siteGroupVisibilityTenants.includes(tenant)) {
    throw Object.assign(new Error("该站点不支持分组显示设置"), { status: 400 });
  }
  const rows = (tenant
    ? await sql`
        SELECT "tenant", "groupId", "hidden", "firstSeenAt", "lastSeenAt", "updatedAt"
        FROM "siteGroups"
        WHERE "tenant" = ${tenant}
        ORDER BY "groupId" ASC
        LIMIT 1000
      `
    : await sql`
        SELECT "tenant", "groupId", "hidden", "firstSeenAt", "lastSeenAt", "updatedAt"
        FROM "siteGroups"
        WHERE "tenant" IN (SELECT jsonb_array_elements_text(${siteGroupVisibilityTenants}::jsonb))
        ORDER BY "tenant" ASC, "groupId" ASC
        LIMIT 1000
      `) as SiteGroupRow[];
  return { tenants: siteGroupVisibilityTenants, items: rows.map(toItem) };
}

export async function saveSiteGroup(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
  const input = siteGroupSaveSchema.parse(rawInput);
  const existing = await tx`
    SELECT "hidden" FROM "siteGroups" WHERE "tenant" = ${input.tenant} AND "groupId" = ${input.groupId} FOR UPDATE
  ` as { hidden: boolean }[];
  if (!existing[0]) throw Object.assign(new Error("该分组尚未出现在站点用户的权益中"), { status: 404 });
  const rows = await tx`
    UPDATE "siteGroups" SET "hidden" = ${input.hidden}, "updatedAt" = now()
    WHERE "tenant" = ${input.tenant} AND "groupId" = ${input.groupId}
    RETURNING "tenant", "groupId", "hidden", "firstSeenAt", "lastSeenAt", "updatedAt"
  ` as SiteGroupRow[];
  await writeAudit(tx, {
    actorId,
    targetType: "siteGroup",
    targetId: `${input.tenant}:${input.groupId}`,
    beforeSummary: { hidden: existing[0].hidden },
    afterSummary: { hidden: input.hidden },
    ip,
  });
  return toItem(rows[0]!);
}
