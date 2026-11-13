// 未登记渠道适配器的视频模型：定价同步已收录、但 `@coda/providers` 视频渠道登记表里没有精确 ID 的模型。
// 视频模型按精确 ID 逐个登记（流程见 docs/videoChannelRegistration.md），这里只读出待登记清单供后台提醒，不改模型状态。
import { findVideoChannelAdapter } from "@coda/providers/compat";
import type { SsoDatabase } from "@/utils/sso/database";
import { describeTaskUsageExpr } from "@/utils/sso/adminSchemas";

export type PendingVideoModel = {
  modelId: string;
  label: string;
  enabled: boolean;
  // 已启用且至少有一个可用计费分组：用户现在就能按通用视频参数提交。
  callable: boolean;
  // 上游任务用量表达式还原的各档美元单价；不是任务用量表达式时为 null，改看 perCallText。
  usageRates: ReturnType<typeof describeTaskUsageExpr>;
  perCallText: string | null;
};

export async function readPendingVideoModels(sql: SsoDatabase["sql"]): Promise<PendingVideoModel[]> {
  const rows = await sql`
    SELECT mp."modelId", mp."label", mp."enabled", mp."billingGroupReason",
           mp."pricingBillingExpr", mp."pricingPerCallText",
           EXISTS (SELECT 1 FROM "modelBillingGroups" mbg WHERE mbg."modelId" = mp."modelId") AS "hasGroup"
    FROM "modelPrices" mp
    WHERE mp."mediaType" = 'video'
      AND mp."pricingSyncStatus" IN ('synced', 'stale')
    ORDER BY mp."modelId" ASC
  ` as {
    modelId: string;
    label: string;
    enabled: boolean;
    billingGroupReason: string | null;
    pricingBillingExpr: string | null;
    pricingPerCallText: string | null;
    hasGroup: boolean;
  }[];
  return rows
    .filter(row => !findVideoChannelAdapter(row.modelId))
    .map(row => ({
      modelId: row.modelId,
      label: row.label,
      enabled: row.enabled,
      callable: row.enabled && row.hasGroup && !row.billingGroupReason,
      usageRates: describeTaskUsageExpr(row.pricingBillingExpr),
      perCallText: row.pricingPerCallText,
    }));
}
