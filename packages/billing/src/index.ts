import { z } from "zod";
import type { TenantId } from "@coda/identity/oidc";
import { buildBillingTokens, compileBillingExpr, evaluateBillingExpr, type CompiledBillingExpr } from "@coda/identity/billingExpr";

const maxPostgresBigInt = 9223372036854775807n;

// 账本列统一存最小整数单位 quota：1 积分 = 1 美元 = 1 人民币 = 500000 quota。
export const quotaPerPoint = 500_000n;
const legacyPointsPerUsdThreshold = 100000n;

export function formatQuotaToPoints(rawQuota: bigint | string | number): string {
  const quota = BigInt(rawQuota);
  const negative = quota < 0n;
  // quota / 500000 = quota * 2 / 1000000，恰好最多 6 位小数，不会丢精度。
  const scaled = (negative ? -quota : quota) * 2n;
  const intPart = scaled / 1_000_000n;
  const fracPart = (scaled % 1_000_000n).toString().padStart(6, "0").replace(/0+$/, "");
  const text = fracPart ? `${intPart}.${fracPart}` : intPart.toString();
  return negative && text !== "0" ? `-${text}` : text;
}

export function parsePointsToQuota(rawPoints: string | number | bigint): bigint | null {
  const match = /^(-?)(0|[1-9][0-9]*)(?:\.([0-9]{1,6}))?$/.exec(String(rawPoints).trim());
  if (!match) return null;
  const fraction = (match[3] ?? "").padEnd(6, "0");
  const scaled = (BigInt(match[2]!) * 1_000_000n + BigInt(fraction)) * quotaPerPoint;
  // 第 6 位小数为奇数时对应半个 quota，无法精确入账，按无效输入处理。
  if (scaled % 1_000_000n !== 0n) return null;
  const quota = scaled / 1_000_000n;
  return match[1] ? -quota : quota;
}

const specRateValueSchema = z
  .string()
  .refine(v => /^(?:0|[1-9]\d{0,18})$/.test(v), "按规格单价必须为规范非负整数")
  .refine(v => {
    try {
      const n = BigInt(v);
      return n >= 0n && n <= maxPostgresBigInt;
    } catch {
      return false;
    }
  }, "按规格单价超出有效范围");

export const specPricingSchema = z.strictObject({
  field: z.enum(["size", "quality", "resolution"]),
  rates: z
    .record(
      z.string().min(1, "规格键值不能为空").max(64, "规格键值过长").refine(value => value === value.trim(), "规格键值不能包含首尾空白"),
      specRateValueSchema,
    )
    .refine(r => {
      const keys = Object.keys(r);
      return keys.length >= 1 && keys.length <= 64;
    }, "按规格费率表必须包含 1 到 64 个档位"),
});

export type ModelPriceRecord = {
  modelId: string;
  label: string;
  mediaType: "text" | "image" | "video" | "audio" | "music";
  billingMode: "tokens" | "perCall" | "perSecond";
  inputPointsPer1m: string;
  outputPointsPer1m: string;
  pointsPerCall: string;
  pointsPerSecond: string;
  defaultMaxTokens: number;
  enabled: boolean;
  specs: Record<string, unknown>;
  pricingPointsPerUsd?: string | null;
  pricingGroup?: string | null;
  pricingGroupRatio?: number | null;
  pricingModelRatio?: number | null;
  pricingCompletionRatio?: number | null;
  pricingModelPrice?: number | null;
  pricingInputPer1mText?: string | null;
  pricingOutputPer1mText?: string | null;
  pricingPerCallText?: string | null;
  pricingBillingExpr?: string | null;
  pricingSyncStatus?: "manual" | "synced" | "stale" | "unsupported" | "missing";
  pricingSyncReason?: string | null;
  billingGroupId?: string | null;
  billingGroupLabel?: string | null;
  billingGroupRatio?: number | null;
  billingGroupReason?: string | null;
  sourceChannelId?: string | null;
  upstreamGroupId?: string | null;
  credentialRevision?: string | null;
  bindingRevision?: string | null;
};

// Coda 分组条目：同一模型可归属多个本地分组，主分组（最早创建的那个）沿用模型 ID，其余分组列为 `<模型 ID>@<分组 UUID>`。
// 用分组 UUID 而非名称，分组改名不影响已保存的模型选择；客户端只当不透明 ID 使用，由 SSO 计费与网关解析。
const codaGroupModelRefPattern = /^(.+)@([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$/i;

export function codaGroupModelId(modelId: string, billingGroupId: string): string {
  return `${modelId}@${billingGroupId.toLowerCase()}`;
}

export function parseCodaModelRef(ref: string): { modelId: string; billingGroupId: string | null } {
  const match = codaGroupModelRefPattern.exec(ref);
  return match ? { modelId: match[1]!, billingGroupId: match[2]!.toLowerCase() } : { modelId: ref, billingGroupId: null };
}

export type PriceRoutingSnapshot = {
  billingGroupId: string;
  sourceChannelId: string;
  upstreamGroupId: string;
  credentialRevision: string;
  bindingRevision: string;
  baseUrl?: string;
  downloadOrigins?: string[];
  sealedApiKey?: string;
};

export type ExactPricingSnapshot = {
  // 新快照的 Exact 费率文本单位为积分；缺省字段的历史快照沿用原有兼容规则。
  rateUnit?: "points";
  pointsPerUsd: string;
  group: string;
  groupRatio: number;
  modelRatio?: number;
  completionRatio?: number;
  modelPrice?: number;
  // 每百万 Token 积分（已含分组倍率与积分换算），仅用于展示与无表达式的历史行；有 billingExpr 时以表达式结算。
  inputPointsPer1mExact?: string;
  outputPointsPer1mExact?: string;
  // 旧快照（每千 Token）：仅为兼容升级前已预扣的在途请求。
  inputPointsPer1kExact?: string;
  outputPointsPer1kExact?: string;
  pointsPerCallExact?: string;
  // AITREEZ 计费表达式（美元/百万 Token 系数）与预扣时刻，结算沿用同一时刻判定时段规则。
  billingExpr?: string;
  evaluatedAtMs?: number;
  // 折扣审计字段（基点，如 8000 表示八折；groupRatio 已乘全部折扣）：分组折扣、限时活动折扣与折扣前的本地分组倍率。
  groupDiscountBps?: number;
  promoDiscountBps?: number;
  originalGroupRatio?: number;
};

export type PriceSnapshot = {
  modelId: string;
  mediaType: ModelPriceRecord["mediaType"];
  billingMode: ModelPriceRecord["billingMode"];
  inputPointsPer1k?: string;
  outputPointsPer1k?: string;
  inputPointsPer1m?: string;
  outputPointsPer1m?: string;
  pointsPerCall: string;
  pointsPerSecond: string;
  defaultMaxTokens: number;
  requestedDurationSeconds?: number;
  requestedCount?: number;
  specification?: {
    field: "size" | "quality" | "resolution";
    value: string;
  };
  // 仅审计：网关从实际转发给上游的请求体提取的分辨率与输入素材类型，不参与计价分支。
  requested?: RequestedMedia;
  exactPricing?: ExactPricingSnapshot;
  routing?: PriceRoutingSnapshot;
};

export type RequestedMedia = { resolution?: string; inputMedia: ("image" | "video" | "audio")[] };

export type UnknownUsageDecision = "release" | "charge";

export type UsageTelemetryPricing = {
  quotaType: 0 | 1;
  input?: number;
  output?: number;
  cacheRead?: number;
  cacheWrite?: number;
  callPrice?: number;
  billingExpr?: string;
  unsupportedReason?: string;
};

export type UsageTelemetry = {
  stream?: boolean;
  requestPath?: string;
  reasoningEffort?: string;
  firstTokenMs?: number;
  durationMs?: number;
  upstreamOrigin?: string;
  upstreamModelId?: string;
  subscriptionOnly?: boolean;
  evaluatedAtMs?: number;
  cacheCreation1hTokens?: number;
  groupId?: string;
  billingGroupLabel?: string;
  groupRatio?: number;
  pricing?: UsageTelemetryPricing;
};

export type UsageRecord = {
  id: string;
  userId: string;
  tenant: TenantId;
  requestId: string;
  requestHash: string;
  modelId: string;
  mediaType: string;
  channelId: string | null;
  inputTokens: number;
  outputTokens: number;
  cachedTokens: number;
  cacheCreationTokens: number;
  pointsCharged: string;
  platformSubsidyPoints: string;
  state: "running" | "succeeded" | "failed" | "cancelled" | "unknown";
  sealedTask: string | null;
  sealedReceipt: string | null;
  nextCheckAt: Date | null;
  reconcileReason: string | null;
  telemetry?: UsageTelemetry | null;
  createdAt: Date;
  updatedAt: Date;
  reconcileVersion?: string;
};

export type PublicUsageView = {
  id: string;
  requestId: string;
  modelId: string;
  mediaType: string;
  state: UsageRecord["state"];
  pointsCharged: string;
  platformSubsidyPoints: string;
  createdAt: Date;
  updatedAt: Date;
  reconcileReason: string | null;
  receipt: unknown;
};

const maxSafeTokens = 2_147_483_647;

export function isValidTokenCount(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0 && value <= maxSafeTokens;
}

export function isValidDurationSeconds(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value > 0 && value <= 3600;
}

export function isValidCallCount(value: unknown, max = 100): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 1 && value <= max;
}

function safePositiveInt(value: number | undefined, fallback: number, max = 10_000_000): number {
  if (typeof value !== "number" || !Number.isFinite(value) || value <= 0) return fallback;
  return Math.min(Math.ceil(value), max);
}

function ceilDiv1000(tokens: number): bigint {
  if (typeof tokens !== "number" || !Number.isFinite(tokens) || tokens <= 0) return 0n;
  const safe = Math.min(Math.ceil(tokens), maxSafeTokens);
  return BigInt(Math.ceil(safe / 1000));
}

export function parseExactDecimalRate(raw: string | undefined): { num: bigint; scale: number } | null {
  if (typeof raw !== "string") return null;
  const trimmed = raw.trim();
  const match = /^([0-9]+)(?:\.([0-9]+))?$/.exec(trimmed);
  if (!match) return null;
  const intPart = match[1]!;
  const fracPart = match[2] ?? "";
  if (fracPart.length > 48) return null;
  const digits = (intPart + fracPart).replace(/^0+/, "");
  if (!digits) return null;
  const num = BigInt(digits);
  return num > 0n ? { num, scale: fracPart.length } : null;
}

export function parseDecimalRatio(raw: number | string | undefined): { num: bigint; scale: number } | null {
  if (typeof raw === "number") {
    if (!Number.isFinite(raw) || raw <= 0) return null;
  } else if (typeof raw !== "string") {
    return null;
  }
  const trimmed = String(raw).trim().toLowerCase();
  const match = /^([0-9]+)(?:\.([0-9]+))?(?:e([+-]?[0-9]+))?$/.exec(trimmed);
  if (!match) return null;
  const intPart = match[1]!;
  const fracPart = match[2] ?? "";
  const exp = match[3] ? Number(match[3]) : 0;
  if (!Number.isSafeInteger(exp) || Math.abs(exp) > 100) return null;
  const digits = (intPart + fracPart).replace(/^0+/, "");
  if (!digits) return null;
  let num = BigInt(digits);
  let scale = fracPart.length - exp;
  if (scale < 0) {
    num *= 10n ** BigInt(-scale);
    scale = 0;
  }
  return num > 0n && scale <= 48 ? { num, scale } : null;
}

export function formatExactDecimalRate(num: bigint, scale: number): string | null {
  if (num <= 0n || scale < 0 || scale > 48) return null;
  let currentNum = num;
  let currentScale = scale;
  while (currentScale > 0 && currentNum % 10n === 0n) {
    currentNum /= 10n;
    currentScale -= 1;
  }
  const digits = currentNum.toString();
  if (currentScale === 0) return digits;
  if (digits.length <= currentScale) {
    return `0.${"0".repeat(currentScale - digits.length)}${digits}`;
  }
  const splitIdx = digits.length - currentScale;
  return `${digits.slice(0, splitIdx)}.${digits.slice(splitIdx)}`;
}

// 基础价格（已乘 pointsPerUsd、不含组倍率）精确乘一次本地分组 ratio，输出十进制积分费率文本与向上取整的 quota 整数字符串。
export function scaleExactDecimalRate(
  rawRate: string | null | undefined,
  ratio: number | string | undefined,
): { text: string; quota: string } | null {
  const base = parseExactDecimalRate(rawRate ?? undefined);
  const mult = parseDecimalRatio(ratio);
  if (!base || !mult) return null;
  const num = base.num * mult.num;
  const scale = base.scale + mult.scale;
  const text = formatExactDecimalRate(num, scale);
  if (!text) return null;
  const den = 10n ** BigInt(scale);
  const quotaVal = (num * quotaPerPoint + den - 1n) / den;
  if (quotaVal <= 0n || quotaVal > maxPostgresBigInt) return null;
  return { text, quota: quotaVal.toString() };
}

export type SnapshotUsage = {
  inputTokens?: number;
  outputTokens?: number;
  cachedTokens?: number;
  cacheCreationTokens?: number;
  cacheCreation1hTokens?: number;
  durationSeconds?: number;
  count?: number;
};

const compiledExprCache = new Map<string, CompiledBillingExpr>();
function compileCachedExpr(source: string): CompiledBillingExpr {
  let compiled = compiledExprCache.get(source);
  if (!compiled) {
    compiled = compileBillingExpr(source);
    if (compiledExprCache.size > 512) compiledExprCache.clear();
    compiledExprCache.set(source, compiled);
  }
  return compiled;
}

export const safeTokenCount = (value: number | undefined) =>
  typeof value === "number" && Number.isFinite(value) && value > 0 ? Math.min(Math.ceil(value), maxSafeTokens) : 0;

// 与上游结算同一公式：quota = round(表达式 ÷ 1e6 × 500000 × 分组倍率)（半值远离零），再 × 积分换算比例（默认 1 积分 = 1 美元）。
function calculateExprQuota(exact: ExactPricingSnapshot, expr: string, params: SnapshotUsage): bigint {
  const promptTokens = safeTokenCount(params.inputTokens);
  const completionTokens = safeTokenCount(params.outputTokens);
  if (promptTokens === 0 && completionTokens === 0) return 0n;
  const compiled = compileCachedExpr(expr);
  const tokens = buildBillingTokens({
    promptTokens,
    completionTokens,
    cachedTokens: safeTokenCount(params.cachedTokens),
    cacheCreationTokens: safeTokenCount(params.cacheCreationTokens),
    cacheCreation1hTokens: safeTokenCount(params.cacheCreation1hTokens),
  }, compiled.vars);
  const { cost } = evaluateBillingExpr(compiled, tokens, { at: new Date(exact.evaluatedAtMs ?? Date.now()) });
  const upstreamQuota = Math.round(cost / 1_000_000 * 500_000 * exact.groupRatio);
  if (!Number.isSafeInteger(upstreamQuota) || upstreamQuota < 0) {
    throw Object.assign(new Error("计费表达式结果超出有效范围"), { status: 502, code: "invalid_billing_result" });
  }
  // 上游对非零费率的有用量请求至少扣 1 quota。
  const rounded = BigInt(upstreamQuota === 0 && cost > 0 && exact.groupRatio > 0 ? 1 : upstreamQuota);
  return rounded * BigInt(exact.pointsPerUsd || "1");
}

export function calculatePointsFromSnapshot(snapshot: PriceSnapshot, params: SnapshotUsage): bigint {
  const exactPricing = snapshot.exactPricing;
  // 只有未标记单位的历史快照才沿用旧阈值判断，当前高汇率快照不再被误判为 quota。
  const legacyPoints = exactPricing?.rateUnit !== "points"
    && BigInt(exactPricing?.pointsPerUsd ?? "1") >= legacyPointsPerUsdThreshold;
  if (snapshot.billingMode === "tokens") {
    if (exactPricing?.billingExpr) return calculateExprQuota(exactPricing, exactPricing.billingExpr, params);
    // 无表达式的行只有基础输入、输出两个单价：新快照每百万 Token，旧在途快照每千 Token。
    const perMillion = Boolean(exactPricing?.inputPointsPer1mExact && exactPricing.outputPointsPer1mExact);
    const exactIn = parseExactDecimalRate(perMillion ? exactPricing?.inputPointsPer1mExact : exactPricing?.inputPointsPer1kExact);
    const exactOut = parseExactDecimalRate(perMillion ? exactPricing?.outputPointsPer1mExact : exactPricing?.outputPointsPer1kExact);
    if (exactIn && exactOut) {
      const safeInTokens = BigInt(safeTokenCount(params.inputTokens));
      const safeOutTokens = BigInt(safeTokenCount(params.outputTokens));
      if (safeInTokens === 0n && safeOutTokens === 0n) return 0n;
      const maxScale = Math.max(exactIn.scale, exactOut.scale);
      const scaledInRate = exactIn.num * 10n ** BigInt(maxScale - exactIn.scale);
      const scaledOutRate = exactOut.num * 10n ** BigInt(maxScale - exactOut.scale);
      // 每百万 Token 积分 × 500000 quota/积分 ÷ 1e6 = 每 Token × 0.5 quota；旧每千 Token 快照每 Token × 500 quota，仅对最终总 quota 向上取整。
      // 未标记单位的更早快照（pointsPerUsd >= 100000）费率已直接是 quota 单位，不再重复换算。
      const unitFactor = perMillion || legacyPoints ? 1n : quotaPerPoint / 1000n;
      const denominator = 10n ** BigInt(legacyPoints ? maxScale + 3 : maxScale) * (perMillion ? 2n : 1n);
      const totalNumerator = (safeInTokens * scaledInRate + safeOutTokens * scaledOutRate) * unitFactor;
      return (totalNumerator + denominator - 1n) / denominator;
    }

    if (snapshot.inputPointsPer1m !== undefined || snapshot.outputPointsPer1m !== undefined) {
      const total = BigInt(safeTokenCount(params.inputTokens)) * BigInt(snapshot.inputPointsPer1m || "0")
        + BigInt(safeTokenCount(params.outputTokens)) * BigInt(snapshot.outputPointsPer1m || "0");
      return (total + 999_999n) / 1_000_000n;
    }
    const inRate = BigInt(snapshot.inputPointsPer1k || "0");
    const outRate = BigInt(snapshot.outputPointsPer1k || "0");
    const inUnits = ceilDiv1000(params.inputTokens ?? 0);
    const outUnits = ceilDiv1000(params.outputTokens ?? 0);
    const total = inUnits * inRate + outUnits * outRate;
    if (total === 0n && (inRate > 0n || outRate > 0n) && ((params.inputTokens ?? 0) > 0 || (params.outputTokens ?? 0) > 0)) {
      return 1n;
    }
    return total;
  }
  if (snapshot.billingMode === "perSecond") {
    const rate = BigInt(snapshot.pointsPerSecond || "0");
    const effectiveSecs = params.durationSeconds ?? snapshot.requestedDurationSeconds;
    if (!isValidDurationSeconds(effectiveSecs)) {
      throw Object.assign(new Error("缺少有效的按秒计费时长参数"), { status: 400, code: "invalid_duration" });
    }
    const secs = BigInt(Math.ceil(effectiveSecs));
    return secs * rate;
  }
  const effectiveCount = params.count ?? snapshot.requestedCount;
  const count = BigInt(safePositiveInt(effectiveCount, 1, 100));
  if (!snapshot.specification) {
    const exactCall = parseExactDecimalRate(snapshot.exactPricing?.pointsPerCallExact);
    if (exactCall) {
      const denominator = 10n ** BigInt(exactCall.scale);
      const totalNumerator = count * exactCall.num * (legacyPoints ? 1n : quotaPerPoint);
      // 与上游一致按 quota 四舍五入（半值进位）。
      return (2n * totalNumerator + denominator) / (2n * denominator);
    }
  }
  const rate = BigInt(snapshot.pointsPerCall || "0");
  return count * rate;
}

export type CodaPromoRule = {
  enabled: boolean;
  startsAt: Date | string;
  endsAt: Date | string;
  codaEnabled: boolean;
  codaModelIds: string[];
  codaDiscountBps: number;
};

// 折扣基点有效且确实打折（1–9999）；10000 即原价，按无折扣处理。
function isDiscountBps(bps: number | null | undefined): bps is number {
  return typeof bps === "number" && Number.isInteger(bps) && bps > 0 && bps < 10000;
}

function activePromoDiscountBps(modelId: string, promo: CodaPromoRule | null | undefined, at: Date): number | undefined {
  if (!promo || !promo.enabled || !promo.codaEnabled || !isDiscountBps(promo.codaDiscountBps)) return undefined;
  if (!Array.isArray(promo.codaModelIds) || !promo.codaModelIds.includes(modelId)) return undefined;
  const startMs = promo.startsAt instanceof Date ? promo.startsAt.getTime() : new Date(promo.startsAt).getTime();
  const endMs = promo.endsAt instanceof Date ? promo.endsAt.getTime() : new Date(promo.endsAt).getTime();
  const atMs = at.getTime();
  if (!Number.isFinite(startMs) || !Number.isFinite(endMs) || atMs < startMs || atMs >= endMs) return undefined;
  return promo.codaDiscountBps;
}

// Coda 实付分组倍率：本地分组折扣与限时活动折扣依次相乘（折上折），展示与预扣共用同一 BigInt 十进制算法，避免 0.2 * 0.8 产生浮点尾差。
export function resolveCodaGroupRatio(
  baseRatio: number,
  groupDiscountBps: number | null | undefined,
  modelId: string,
  promo: CodaPromoRule | null | undefined,
  at = new Date(),
): { ratio: number; ratioText: string; groupDiscountBps?: number; promoDiscountBps?: number; originalGroupRatio?: number } {
  const base = parseDecimalRatio(baseRatio);
  const fallbackText = base ? (formatExactDecimalRate(base.num, base.scale) ?? String(baseRatio)) : String(baseRatio);
  const groupBps = isDiscountBps(groupDiscountBps) ? groupDiscountBps : undefined;
  const promoBps = activePromoDiscountBps(modelId, promo, at);
  if (!base || (groupBps === undefined && promoBps === undefined)) {
    return { ratio: baseRatio, ratioText: fallbackText };
  }
  let num = base.num;
  let scale = base.scale;
  for (const bps of [groupBps, promoBps]) {
    if (bps === undefined) continue;
    num *= BigInt(bps);
    scale += 4;
  }
  const ratioText = formatExactDecimalRate(num, scale);
  const ratio = ratioText ? Number(ratioText) : NaN;
  if (!ratioText || !Number.isFinite(ratio) || ratio <= 0 || ratio > 1000) {
    return { ratio: baseRatio, ratioText: fallbackText };
  }
  return {
    ratio,
    ratioText,
    ...(groupBps !== undefined ? { groupDiscountBps: groupBps } : {}),
    ...(promoBps !== undefined ? { promoDiscountBps: promoBps } : {}),
    originalGroupRatio: baseRatio,
  };
}

export function isDeepseekModelId(rawModelId: string): boolean {
  const base = rawModelId.split("@")[0]?.trim() ?? "";
  return /^(?:[\w.-]+\/)?deepseek(?:[-._/0-9a-z]|$)/i.test(base);
}

// 站点指定分组 DeepSeek 消费估算与返利换算（floor(估算实付 quota × rebateBps ÷ 10000)）。
export function estimateSiteDeepseekRebate(
  usage: Pick<
    UsageRecord,
    "modelId" | "mediaType" | "state" | "inputTokens" | "outputTokens" | "cachedTokens" | "cacheCreationTokens" | "createdAt" | "telemetry"
  >,
  expectedGroupId: string,
  rebateBps: number,
):
  | { ok: true; upstreamModelId: string; groupId: string; estimatedSiteQuota: bigint; rebateQuota: bigint }
  | { ok: false; skipReason: string } {
  if (usage.state !== "succeeded") return { ok: false, skipReason: "not_succeeded" };
  if (usage.mediaType !== "text") return { ok: false, skipReason: "not_text" };
  const targetGroup = expectedGroupId.trim();
  if (!targetGroup) return { ok: false, skipReason: "group_not_configured" };
  const telemetry = usage.telemetry ?? undefined;
  const actualGroup = typeof telemetry?.groupId === "string" ? telemetry.groupId.trim() : "";
  if (!actualGroup || actualGroup !== targetGroup) return { ok: false, skipReason: "group_mismatch" };
  const rawUpstreamId = typeof telemetry?.upstreamModelId === "string" && telemetry.upstreamModelId.trim()
    ? telemetry.upstreamModelId.trim()
    : (usage.modelId.split("@")[0]?.trim() ?? "");
  if (!rawUpstreamId || !isDeepseekModelId(rawUpstreamId)) return { ok: false, skipReason: "not_deepseek_model" };
  if (telemetry?.subscriptionOnly === true) return { ok: false, skipReason: "subscription_group" };
  const groupRatio = telemetry?.groupRatio;
  if (typeof groupRatio !== "number" || !Number.isFinite(groupRatio) || groupRatio <= 0 || groupRatio > 1000) {
    return { ok: false, skipReason: "missing_group_ratio" };
  }
  const pricing = telemetry?.pricing;
  if (!pricing || pricing.unsupportedReason) return { ok: false, skipReason: "unsupported_pricing" };
  const promptTokens = safeTokenCount(usage.inputTokens);
  const completionTokens = safeTokenCount(usage.outputTokens);
  if (promptTokens === 0 && completionTokens === 0) return { ok: false, skipReason: "missing_token_usage" };
  const evaluatedAtMs = typeof telemetry?.evaluatedAtMs === "number" && Number.isFinite(telemetry.evaluatedAtMs)
    ? telemetry.evaluatedAtMs
    : new Date(usage.createdAt).getTime();

  let estimatedSiteQuota = 0n;
  if (pricing.billingExpr) {
    try {
      estimatedSiteQuota = calculateExprQuota(
        {
          rateUnit: "points",
          pointsPerUsd: "1",
          group: actualGroup,
          groupRatio,
          billingExpr: pricing.billingExpr,
          evaluatedAtMs,
        },
        pricing.billingExpr,
        {
          inputTokens: promptTokens,
          outputTokens: completionTokens,
          cachedTokens: usage.cachedTokens,
          cacheCreationTokens: usage.cacheCreationTokens,
          cacheCreation1hTokens: telemetry?.cacheCreation1hTokens,
        },
      );
    } catch {
      return { ok: false, skipReason: "invalid_billing_expr" };
    }
  } else if (
    typeof pricing.input === "number" && Number.isFinite(pricing.input) && pricing.input > 0 &&
    typeof pricing.output === "number" && Number.isFinite(pricing.output) && pricing.output > 0
  ) {
    const scaledIn = scaleExactDecimalRate(String(pricing.input), groupRatio);
    const scaledOut = scaleExactDecimalRate(String(pricing.output), groupRatio);
    if (!scaledIn || !scaledOut) return { ok: false, skipReason: "invalid_token_rates" };
    estimatedSiteQuota = calculatePointsFromSnapshot(
      {
        modelId: rawUpstreamId,
        mediaType: "text",
        billingMode: "tokens",
        inputPointsPer1m: scaledIn.quota,
        outputPointsPer1m: scaledOut.quota,
        pointsPerCall: "0",
        pointsPerSecond: "0",
        defaultMaxTokens: 4096,
        exactPricing: {
          rateUnit: "points",
          pointsPerUsd: "1",
          group: actualGroup,
          groupRatio,
          inputPointsPer1mExact: scaledIn.text,
          outputPointsPer1mExact: scaledOut.text,
        },
      },
      { inputTokens: promptTokens, outputTokens: completionTokens },
    );
  } else {
    return { ok: false, skipReason: "missing_token_rates" };
  }

  if (estimatedSiteQuota <= 0n || estimatedSiteQuota > maxPostgresBigInt) {
    return { ok: false, skipReason: "zero_site_charge" };
  }
  if (!Number.isInteger(rebateBps) || rebateBps <= 0 || rebateBps > 10000) {
    return { ok: false, skipReason: "invalid_rebate_bps" };
  }
  const rebateQuota = (estimatedSiteQuota * BigInt(rebateBps)) / 10000n;
  if (rebateQuota <= 0n) return { ok: false, skipReason: "zero_rebate_after_floor" };
  return { ok: true, upstreamModelId: rawUpstreamId, groupId: actualGroup, estimatedSiteQuota, rebateQuota };
}


// 结算入参：同步请求结束、异步任务查询与人工处置共用。
export type SettleRequestInput = {
  userId: string;
  requestId: string;
  state: "succeeded" | "failed" | "cancelled" | "unknown";
  inputTokens?: number;
  outputTokens?: number;
  cachedTokens?: number;
  cacheCreationTokens?: number;
  cacheCreation1hTokens?: number;
  durationSeconds?: number;
  count?: number;
  channelId?: string | null;
  sealedTask?: string | null;
  receipt?: unknown;
  reconcileReason?: string | null;
  nextCheckAt?: Date | null;
  reconcileVersion?: string;
  forceChargeHeld?: boolean;
  requireDecision?: "release" | "charge";
  telemetry?: UsageTelemetry;
  onLockedBefore?: (snapshot: { state: string; reconcileReason: string | null; heldPoints: string }) => void;
};
