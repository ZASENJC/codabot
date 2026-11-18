// 模型能力登记缺口：定价同步已收录、但能力声明还不是显式登记的模型（全部类型，见 docs/modelRegistration.md）。
// 只读，供后台打开与同步后提醒，不改模型状态。各类型的登记点与权益目录下发 modelSpec 的来源一致（packages/ssoData/src/identity.ts）：
// - 视频：必须在 `@coda/providers` 视频渠道登记表按精确 ID 登记适配器（请求格式与预扣前校验都依赖它）；
// - 音乐：`@coda/music` 的音乐档案或后台填写的音乐能力，二者都没有时客户端拿不到可用的音乐操作；
// - 文本、图片、语音：后台模型编辑里填写的能力字段（语音另认代码里声明了音色或采样率的模型），都没有时使用通用声明。
import { getDirectMusicCapabilities } from "@coda/music";
import { findVideoChannelAdapter, resolveUpstreamCompatModel } from "@coda/providers/compat";
import type { TenantId } from "@coda/identity/types";
import type { AdminContext } from "@/utils/sso/adminContext";
import type { SsoDatabase } from "@/utils/sso/database";
import { capabilitySpecs, describeTaskUsageExpr } from "@/utils/sso/adminSchemas";
import { readAdminSiteModels } from "@/utils/sso/adminSiteDeclarations";

type MediaType = "text" | "image" | "video" | "audio" | "music";

// videoAdapter、musicCapability 为必须登记；genericSpecs 为使用通用声明，需核对后填写能力字段或确认通用声明可用。
export type ModelRegistrationGap = "videoAdapter" | "musicCapability" | "genericSpecs";

export type PendingModel = {
  // 提醒确认记录的键：coda 为模型 ID（沿用旧记录），站点为 `<租户>:<模型 ID>`。
  key: string;
  tenant: TenantId;
  modelId: string;
  label: string;
  mediaType: MediaType;
  gap: ModelRegistrationGap;
  // 当前缺口与通用声明的具体内容，供核对。
  note: string;
  enabled: boolean;
  // 已启用且至少有一个可用计费分组：用户现在就能按当前声明调用。
  callable: boolean;
  // 上游任务用量表达式还原的各档美元单价；不是任务用量表达式时为 null，改看按次或 Token 单价。
  usageRates: ReturnType<typeof describeTaskUsageExpr>;
  perCallText: string | null;
  inputPer1mText: string | null;
  outputPer1mText: string | null;
};

type ModelRow = {
  modelId: string;
  label: string;
  mediaType: MediaType;
  enabled: boolean;
  billingGroupReason: string | null;
  defaultMaxTokens: number;
  specs: Record<string, unknown> | null;
  pricingBillingExpr: string | null;
  pricingPerCallText: string | null;
  pricingInputPer1mText: string | null;
  pricingOutputPer1mText: string | null;
  hasGroup: boolean;
};

// 只有能力键才算显式登记；vendor、endpointStyle 等路由字段不声明能力，下发时仍会回落到通用声明。
const capabilityKeys: Record<"text" | "image" | "audio", readonly string[]> = {
  text: ["contextWindow", "reasoningLevels", "streaming", "toolCalls"],
  image: ["imageSizes", "imageRatios", "qualities", "outputFormats", "maxReferences", "supportsMask", "modes"],
  audio: ["voices", "formats", "sampleRates"],
};

function registrationGap(row: ModelRow): { gap: ModelRegistrationGap; note: string } | null {
  const declared = capabilitySpecs(row.specs);
  const hasDeclared = row.mediaType === "text" || row.mediaType === "image" || row.mediaType === "audio"
    ? capabilityKeys[row.mediaType].some(key => declared[key] !== undefined)
    : false;
  if (row.mediaType === "video") {
    return findVideoChannelAdapter(row.modelId) ? null : { gap: "videoAdapter", note: "未登记视频渠道适配器，按通用视频参数提交" };
  }
  if (row.mediaType === "music") {
    return declared.music || getDirectMusicCapabilities(row.modelId)
      ? null
      : { gap: "musicCapability", note: "未登记音乐能力，客户端拿不到可用的音乐操作" };
  }
  if (hasDeclared) return null;
  const compat = resolveUpstreamCompatModel(row.modelId);
  if (row.mediaType === "image") {
    const sizes = compat.type === "image" ? compat.imageSizes ?? [] : [];
    return {
      gap: "genericSpecs",
      note: sizes.length ? `使用通用声明：尺寸 ${sizes.join("、")}` : "使用通用声明：未声明尺寸、比例与参考图数量",
    };
  }
  if (row.mediaType === "audio") {
    if (compat.type === "audio" && compat.protocol === "openaiSpeech" && (compat.voices?.length || compat.sampleRates?.length)) return null;
    return { gap: "genericSpecs", note: "使用通用声明：未声明音色、格式与采样率" };
  }
  return {
    gap: "genericSpecs",
    note: `使用通用声明：流式、工具调用，最大输出 ${row.defaultMaxTokens} Token，未声明上下文长度与思考档位`,
  };
}

export async function readPendingModels(sql: SsoDatabase["sql"]): Promise<PendingModel[]> {
  const rows = await sql`
    SELECT mp."modelId", mp."label", mp."mediaType", mp."enabled", mp."billingGroupReason", mp."defaultMaxTokens", mp."specs",
           mp."pricingBillingExpr", mp."pricingPerCallText", mp."pricingInputPer1mText", mp."pricingOutputPer1mText",
           EXISTS (SELECT 1 FROM "modelBillingGroups" mbg WHERE mbg."modelId" = mp."modelId") AS "hasGroup"
    FROM "modelPrices" mp
    WHERE mp."pricingSyncStatus" IN ('synced', 'stale')
    ORDER BY mp."mediaType" ASC, mp."modelId" ASC
  ` as ModelRow[];
  return rows.flatMap(row => {
    const gap = registrationGap(row);
    if (!gap) return [];
    return [{
      key: row.modelId,
      tenant: "coda" as const,
      modelId: row.modelId,
      label: row.label,
      mediaType: row.mediaType,
      ...gap,
      enabled: row.enabled,
      callable: row.enabled && row.hasGroup && !row.billingGroupReason,
      usageRates: describeTaskUsageExpr(row.pricingBillingExpr),
      perCallText: row.pricingPerCallText,
      inputPer1mText: row.pricingInputPer1mText,
      outputPer1mText: row.pricingOutputPer1mText,
    }];
  });
}

// 站点租户（AITREEZ、🍑Code）只提醒必须登记的视频与音乐：分组模型来自 siteGroupModels 观察目录，与后台「模型与能力」站点页签同一判定。
// 文本、图片、语音的通用声明核对留在站点页签，不进弹窗。账单由站点负责，这里不带价格。
export async function readSitePendingModels(ctx: AdminContext): Promise<PendingModel[]> {
  const perSite = await Promise.all(ctx.sites.sites.map(async site => {
    const { items, candidates } = await readAdminSiteModels(ctx, site.id);
    const pending: PendingModel[] = [];
    const push = (modelId: string, label: string, mediaType: "video" | "music", enabled: boolean, callable: boolean, state: string) => {
      const gap: ModelRegistrationGap = mediaType === "video" ? "videoAdapter" : "musicCapability";
      const missing = gap === "videoAdapter" ? "未登记视频渠道适配器，按通用视频参数提交" : "未登记音乐能力，客户端拿不到可用的音乐操作";
      pending.push({
        key: `${site.id}:${modelId}`,
        tenant: site.id,
        modelId,
        label,
        mediaType,
        gap,
        note: `${state}：${missing}`,
        enabled,
        callable,
        usageRates: null,
        perCallText: null,
        inputPer1mText: null,
        outputPer1mText: null,
      });
    };
    for (const item of items) {
      if (!item.enabled) continue;
      if (item.mediaType === "video" && !findVideoChannelAdapter(item.modelId)) {
        push(item.modelId, item.label, "video", true, item.observedGroups.length > 0, "后台已声明");
      } else if (item.mediaType === "music" && !item.specs.music && !getDirectMusicCapabilities(item.modelId)) {
        push(item.modelId, item.label, "music", true, item.observedGroups.length > 0, "后台已声明");
      }
    }
    for (const candidate of candidates) {
      if (candidate.registrationGap === "genericSpecs") continue;
      push(
        candidate.modelId,
        candidate.suggested.label,
        candidate.registrationGap === "videoAdapter" ? "video" : "music",
        true,
        candidate.currentlyListed,
        "未声明",
      );
    }
    return pending;
  }));
  return perSite.flat();
}
