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
        SELECT sg."tenant", sg."groupId", COALESCE(rgp."hidden", sg."hidden") AS "hidden",
               sg."firstSeenAt", sg."lastSeenAt", GREATEST(sg."updatedAt", COALESCE(rgp."updatedAt", sg."updatedAt")) AS "updatedAt"
        FROM "siteGroups" sg
        LEFT JOIN "routeGroupPolicies" rgp ON rgp."tenant" = sg."tenant" AND rgp."groupKey" = sg."groupId"
        WHERE sg."tenant" = ${tenant}
        ORDER BY sg."groupId" ASC
        LIMIT 1000
      `
    : await sql`
        SELECT sg."tenant", sg."groupId", COALESCE(rgp."hidden", sg."hidden") AS "hidden",
               sg."firstSeenAt", sg."lastSeenAt", GREATEST(sg."updatedAt", COALESCE(rgp."updatedAt", sg."updatedAt")) AS "updatedAt"
        FROM "siteGroups" sg
        LEFT JOIN "routeGroupPolicies" rgp ON rgp."tenant" = sg."tenant" AND rgp."groupKey" = sg."groupId"
        WHERE sg."tenant" IN (SELECT jsonb_array_elements_text(${siteGroupVisibilityTenants}::jsonb))
        ORDER BY sg."tenant" ASC, sg."groupId" ASC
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
  const existingPolicies = await tx`
    SELECT "hidden" FROM "routeGroupPolicies" WHERE "tenant" = ${input.tenant} AND "groupKey" = ${input.groupId} FOR UPDATE
  ` as { hidden: boolean }[];
  const beforeHidden = existingPolicies[0]?.hidden ?? existing[0].hidden;
  await tx`
    INSERT INTO "routeGroupPolicies" ("tenant", "groupKey", "hidden")
    VALUES (${input.tenant}, ${input.groupId}, ${input.hidden})
    ON CONFLICT ("tenant", "groupKey") DO UPDATE
    SET "hidden" = EXCLUDED."hidden",
        "revision" = "routeGroupPolicies"."revision" + 1,
        "updatedAt" = now()
  `;
  const rows = await tx`
    UPDATE "siteGroups" SET "hidden" = ${input.hidden}, "updatedAt" = now()
    WHERE "tenant" = ${input.tenant} AND "groupId" = ${input.groupId}
    RETURNING "tenant", "groupId", "hidden", "firstSeenAt", "lastSeenAt", "updatedAt"
  ` as SiteGroupRow[];
  await writeAudit(tx, {
    actorId,
    targetType: "siteGroup",
    targetId: `${input.tenant}:${input.groupId}`,
    beforeSummary: { hidden: beforeHidden },
    afterSummary: { hidden: input.hidden },
    ip,
  });
  return toItem(rows[0]!);
}
