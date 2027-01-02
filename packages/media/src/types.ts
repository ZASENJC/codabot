import type { MediaInput } from "@coda/providers";
import type { MusicInput, MusicModelCapabilities } from "@coda/music";

export type MediaType = "image" | "video" | "audio";

function resolutionRank(value: string) {
  const trimmed = value.trim().toLowerCase();
  const kMatch = trimmed.match(/^(\d+(?:\.\d+)?)k$/);
  if (kMatch) {
    const k = Number.parseFloat(kMatch[1]!);
    if (k === 2) return 1440;
    if (k === 4) return 2160;
    if (k === 8) return 4320;
    return k * 540;
  }
  const pMatch = trimmed.match(/^(\d+(?:\.\d+)?)p$/);
  if (pMatch) return Number.parseFloat(pMatch[1]!);
  return Number.parseFloat(trimmed) || Infinity;
}

export function compareVideoResolutions(left: string, right: string) {
  return resolutionRank(left) - resolutionRank(right);
}

// 单位均为 货币/百万 Token，未乘分组倍率；数值由在线网关目录下发，客户端只做展示。
export interface MediaModelPriceRates {
  input: number;
  output: number;
  cacheRead?: number;
  cacheWrite?: number;
  cacheWrite1h?: number;
}

// 按任务用量计价的单价档（货币，未乘分组倍率）：固定费 + 每秒 + 每次；resolution 缺省为不区分分辨率或兜底档。
export interface MediaUsagePrice {
  tier: string;
  resolution?: string;
  base?: number;
  perSecond?: number;
  perRequest?: number;
}

export interface MediaModelPricing {
  quotaType: 0 | 1;
  tokenPrices?: MediaModelPriceRates & { longContext?: MediaModelPriceRates; timeBased?: boolean };
  // 按次单价（货币/次），未乘分组倍率。
  callPrice?: number;
  // 按时长、次数或分辨率计价（视频任务），存在时不带 callPrice。
  usagePrices?: MediaUsagePrice[];
  groupRatio?: number;
  // 打折前的分组倍率；存在时 groupRatio 为折后实付倍率。
  originalGroupRatio?: number;
  currency?: string;
}

const positive = (value: number | undefined): value is number => typeof value === "number" && Number.isFinite(value) && value > 0;

function hasUsagePrice(pricing: MediaModelPricing): boolean {
  return Boolean(pricing.usagePrices?.length) && pricing.usagePrices!.every(rate =>
    [rate.base, rate.perSecond, rate.perRequest].some(positive)
    && [rate.base, rate.perSecond, rate.perRequest].every(value => value === undefined || positive(value)));
}

export function hasMediaModelPrice(pricing?: MediaModelPricing): boolean {
  if (!pricing) return false;
  if (pricing.quotaType === 1 && pricing.usagePrices) return hasUsagePrice(pricing);
  if (pricing.quotaType === 1) return typeof pricing.callPrice === "number" && Number.isFinite(pricing.callPrice) && pricing.callPrice > 0;
  return typeof pricing.tokenPrices?.input === "number" && Number.isFinite(pricing.tokenPrices.input) && pricing.tokenPrices.input > 0;
}

function formatPriceNumber(value: number): string {
  return Number(value.toFixed(6)).toString();
}

function readGroupRatio(pricing: MediaModelPricing): number {
  return typeof pricing.groupRatio === "number" && Number.isFinite(pricing.groupRatio) && pricing.groupRatio > 0 ? pricing.groupRatio : 1;
}

// 把一档任务用量单价写成“0.1积分 + 0.3积分/秒”，price 负责乘分组倍率与带单位。
function formatUsageTerms(rate: MediaUsagePrice, price: (value: number) => string): string {
  return [
    ...(rate.base !== undefined ? [price(rate.base)] : []),
    ...(rate.perSecond !== undefined ? [`${price(rate.perSecond)}/秒`] : []),
    ...(rate.perRequest !== undefined ? [`${price(rate.perRequest)}/次`] : []),
  ].join(" + ");
}

// 按请求的时长与分辨率估算任务费用（未乘分组倍率）；按秒计价缺少时长或无法匹配分辨率档时返回 undefined。
function estimateUsageCost(rates: MediaUsagePrice[], request?: { duration?: number; resolution?: string }): number | undefined {
  const rate = rates.find(item => item.resolution !== undefined && item.resolution === request?.resolution)
    ?? (rates.some(item => item.resolution !== undefined) && !request?.resolution ? undefined : rates.find(item => item.resolution === undefined));
  if (!rate) return undefined;
  if (rate.perSecond !== undefined && !positive(request?.duration)) return undefined;
  return (rate.base ?? 0) + (rate.perSecond ?? 0) * Math.ceil(request?.duration ?? 0) + (rate.perRequest ?? 0);
}

// 展示乘分组倍率后的实付单价，Token 模型统一按每 1M Token，写作“5积分/1M”。
// mergeLongContext：长上下文另计价时不再单列一组，而是在对应价格行带上 badge（如“长 2x”，为长上下文单价相对标准单价的倍数）；
// 标准价里没有的长上下文项仍单列。hideGroupRatio：倍率已在别处显示（如模型列表行内）时不再附一行“分组倍率”。
export function buildModelPricingRows(pricing?: MediaModelPricing, options: { mergeLongContext?: boolean; hideGroupRatio?: boolean } = {}): { label: string; value: string; badge?: string }[] {
  if (!pricing || !hasMediaModelPrice(pricing)) return [];
  const currency = pricing.currency?.trim() || "积分";
  const groupRatio = readGroupRatio(pricing);
  // 中文单位（积分）紧跟数字，英文币种（USD）留一个空格。
  const unit = /^[\x00-\x7f]+$/.test(currency) ? ` ${currency}` : currency;
  const price = (value: number) => `${formatPriceNumber(value * groupRatio)}${unit}`;
  const rows: { label: string; value: string; badge?: string }[] = [];
  if (pricing.quotaType === 1 && pricing.usagePrices) {
    for (const rate of pricing.usagePrices) {
      rows.push({ label: rate.tier === "base" ? "视频价格" : `${rate.tier} 价格`, value: formatUsageTerms(rate, price) });
    }
  } else if (pricing.quotaType === 1) {
    rows.push({ label: "单次价格", value: `${price(pricing.callPrice!)}/次` });
  } else {
    const rates = pricing.tokenPrices!;
    const fields = [["input", "输入价格"], ["output", "输出价格"], ["cacheRead", "缓存读取"], ["cacheWrite", "缓存写入"], ["cacheWrite1h", "缓存写入(1h)"]] as const;
    const long = rates.longContext;
    const push = (prefix: string, source: MediaModelPriceRates, merge?: MediaModelPriceRates) => {
      for (const [key, label] of fields) {
        const value = source[key];
        if (value === undefined) continue;
        const longValue = merge?.[key];
        const ratio = longValue !== undefined && value > 0 ? Number((longValue / value).toFixed(2)) : undefined;
        rows.push({ label: `${prefix}${label}`, value: `${price(value)}/1M`, ...(ratio && ratio !== 1 ? { badge: `长 ${ratio}x` } : {}) });
      }
    };
    if (long && options.mergeLongContext) {
      push("", rates, long);
      for (const [key, label] of fields) {
        if (rates[key] === undefined && long[key] !== undefined) rows.push({ label: `长上下文${label}`, value: `${price(long[key])}/1M` });
      }
    } else {
      push("", rates);
      if (long) push("长上下文", long);
    }
    if (rates.timeBased) rows.push({ label: "时段计价", value: "高峰时段另有加价，按实际请求时间结算" });
  }
  if (pricing.groupRatio !== undefined && !options.hideGroupRatio) rows.push({ label: "分组倍率", value: `${formatPriceNumber(pricing.groupRatio)}x（已计入上述价格）` });
  return rows;
}

// request 只用于按时长、分辨率计价的视频任务：带上所选时长与分辨率时给出本次预计费用。
export function estimateMediaPrice(pricing?: MediaModelPricing, request?: { duration?: number; resolution?: string }): { price: string; tips: string } | null {
  if (!hasMediaModelPrice(pricing) || !pricing) return null;
  const groupRatio = readGroupRatio(pricing);
  const currency = pricing.currency?.trim() || "积分";
  const groupTip = pricing.groupRatio !== undefined ? ` · 分组倍率 ${formatPriceNumber(pricing.groupRatio)}x` : "";
  if (pricing.quotaType === 1 && pricing.usagePrices) {
    const unit = /^[\x00-\x7f]+$/.test(currency) ? ` ${currency}` : currency;
    const rates = pricing.usagePrices.map(rate => `${rate.tier === "base" ? "" : `${rate.tier} `}${formatUsageTerms(rate, value => `${formatPriceNumber(value)}${unit}`)}`).join("；");
    const cost = estimateUsageCost(pricing.usagePrices, request);
    return {
      price: cost !== undefined ? `${formatPriceNumber(cost * groupRatio)} ${currency}` : "按时长与分辨率计价",
      tips: `基础价 ${rates}${groupTip}，按所选时长与分辨率扣费，实际费用以结算为准。`,
    };
  }
  if (pricing.quotaType === 1) {
    const unitPrice = pricing.callPrice!;
    return {
      price: `${formatPriceNumber(unitPrice * groupRatio)} ${currency}`,
      tips: `单次价格 ${formatPriceNumber(unitPrice)} ${currency}${groupTip}，实际费用以结算为准。`,
    };
  }
  const rates = pricing.tokenPrices!;
  return {
    price: `输入 ${formatPriceNumber(rates.input * groupRatio)} / 输出 ${formatPriceNumber(rates.output * groupRatio)} ${currency} / 1M Token`,
    tips: `按量计费，每 1M Token 基础价 输入 ${formatPriceNumber(rates.input)} / 输出 ${formatPriceNumber(rates.output)} ${currency}${groupTip}，实际费用以结算为准。`,
  };
}

export interface MediaModel {
  supportsPrice?: boolean;
  providerLabel: string;
  modelId: string;
  label: string;
  type: MediaType;
  protocol?: "openaiImages" | "newApiVideoAsync" | "openaiSpeech" | "newApiMusicAsync";
  mode?: unknown;
  imageSizes?: string[];
  imageRatios?: string[];
  qualities?: string[];
  outputFormats?: string[];
  maxReferences?: number;
  supportsMask?: boolean;
  formats?: string[];
  sampleRates?: number[];
  durationResolutionMap?: { duration: number[]; resolution: string[]; modes?: string[] }[];
  ratio?: string[];
  strictDurations?: boolean;
  strictResolutions?: boolean;
  strictRatios?: boolean;
  adaptiveRequiresInput?: boolean;
  videoEndpoint?: "video-generation";
  audio?: boolean | "optional";
  voices?: { title: string; voice: string }[];
  music?: MusicModelCapabilities;
  category?: string;
  categoryOrder?: number;
  group?: string;
  groups?: string[];
  vendor?: string;
  endpointStyle?: "auto" | "unified" | "official";
  pricing?: MediaModelPricing;
  customProviderId?: string;
  isPrimary?: boolean;
  upstreamModelId?: string;
  // 关联站点账号的模型带这几项，仅用于展示站点与账号。调用仍以完整 modelId 核对。
  sourceId?: string;
  sourceTenant?: string;
  sourceLabel?: string;
  sourceAccount?: string;
  sourceModelLabel?: string;
}

// path 是所属存储适配器内的资源标识，核心不解析本机绝对路径。
export interface MediaReference {
  path: string;
  mimeType: string;
}

export interface MediaGenerationRequest {
  modelId: string;
  prompt: string;
  outputDirectory?: string;
  images?: MediaReference[];
  mask?: MediaReference;
  videos?: MediaReference[];
  audios?: MediaReference[];
  firstFrame?: MediaReference;
  lastFrame?: MediaReference;
  n?: number;
  ratio?: string;
  size?: string;
  quality?: string;
  outputFormat?: string;
  resolution?: string;
  duration?: number;
  generateAudio?: boolean;
  voice?: string;
  speed?: number;
  volume?: number;
  pitch?: number;
  language?: string;
  format?: string;
  sampleRate?: number;
  mode?: "singleImage" | "startEndRequired" | "endFrameOptional" | "startFrameOptional" | "text"
    | (`${"image" | "video" | "audio"}Reference:${number}`)[];
}

export interface GeneratedMedia {
  path: string;
  mimeType: string;
  mediaType: MediaType;
}

export type MusicGenerationRequest = { kind: "music"; input: MusicInput; requestId: string; outputDirectory?: string };
export type GeneratedMusicAsset = GeneratedMedia & { music?: { songId?: string; title?: string; lyrics?: string; tags?: string; duration?: number; upstreamTaskId?: string; clip?: number; stemName?: string } };
export type MusicTaskPayload = { kind: "media"; assets: GeneratedMusicAsset[] } | { kind: "text"; operation: "lyrics" | "boost_style"; versions: { title?: string; text: string }[] };

export interface MediaContext {
  listModels(): Promise<MediaModel[]>;
  getStatus?(requestId: string, signal?: AbortSignal): Promise<unknown>;
  generateImage(request: MediaGenerationRequest, signal?: AbortSignal, requestId?: string): Promise<GeneratedMedia[]>;
  generateVideo(request: MediaGenerationRequest, signal?: AbortSignal, requestId?: string): Promise<GeneratedMedia[]>;
  generateAudio(request: MediaGenerationRequest, signal?: AbortSignal, requestId?: string): Promise<GeneratedMedia[]>;
  music?: {
    submit(request: MusicGenerationRequest, signal?: AbortSignal): Promise<{ taskId: string }>;
    status(taskId: string, signal?: AbortSignal): Promise<{ taskId: string; state?: string; result?: { code: number; data: MusicTaskPayload | null; message: string } }>;
    recover(taskId: string, signal?: AbortSignal): Promise<{ taskId: string }>;
    stop(taskId: string, signal?: AbortSignal): Promise<void>;
  };
}

export interface MediaOutput {
  save(asset: { bytes: Uint8Array; mimeType: string; mediaType: MediaType; extension: string; artifactId?: string }, signal?: AbortSignal): Promise<GeneratedMedia>;
  // 仅回滚本次输出，不删除原有素材。
  rollback(): Promise<void>;
}

export interface MediaStorage {
  read(reference: MediaReference, mediaType: MediaType, signal?: AbortSignal): Promise<MediaInput>;
  createOutput(target: string, signal?: AbortSignal): Promise<MediaOutput>;
}
