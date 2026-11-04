import type { MediaInput } from "@coda/providers";
import type { MusicInput, MusicModelCapabilities } from "@coda/music";

export type MediaType = "image" | "video" | "audio";

// 单位均为 货币/百万 Token（与 AITREEZ 定价页一致），未乘分组倍率；tiered_expr 模型取自 billing_expr 系数，不是 model_ratio。
export interface MediaModelPriceRates {
  input: number;
  output: number;
  cacheRead?: number;
  cacheWrite?: number;
  cacheWrite1h?: number;
}

export interface MediaModelPricing {
  quotaType: 0 | 1;
  tokenPrices?: MediaModelPriceRates & { longContext?: MediaModelPriceRates; timeBased?: boolean };
  // 按次单价（货币/次），未乘分组倍率。
  callPrice?: number;
  groupRatio?: number;
  currency?: string;
}

export function hasMediaModelPrice(pricing?: MediaModelPricing): boolean {
  if (!pricing) return false;
  if (pricing.quotaType === 1) return typeof pricing.callPrice === "number" && Number.isFinite(pricing.callPrice) && pricing.callPrice > 0;
  return typeof pricing.tokenPrices?.input === "number" && Number.isFinite(pricing.tokenPrices.input) && pricing.tokenPrices.input > 0;
}

function formatPriceNumber(value: number): string {
  return Number(value.toFixed(6)).toString();
}

function readGroupRatio(pricing: MediaModelPricing): number {
  return typeof pricing.groupRatio === "number" && Number.isFinite(pricing.groupRatio) && pricing.groupRatio > 0 ? pricing.groupRatio : 1;
}

// 与 AITREEZ 定价页一致：展示乘分组倍率后的实付单价，Token 模型统一按每 1M Token。
export function buildModelPricingRows(pricing?: MediaModelPricing): { label: string; value: string }[] {
  if (!pricing || !hasMediaModelPrice(pricing)) return [];
  const currency = pricing.currency?.trim() || "积分";
  const groupRatio = readGroupRatio(pricing);
  const price = (value: number) => `${formatPriceNumber(value * groupRatio)} ${currency}`;
  const rows: { label: string; value: string }[] = [];
  if (pricing.quotaType === 1) {
    rows.push({ label: "单次价格", value: `${price(pricing.callPrice!)} / 次` });
  } else {
    const rates = pricing.tokenPrices!;
    const push = (prefix: string, source: MediaModelPriceRates) => {
      rows.push({ label: `${prefix}输入价格`, value: `${price(source.input)} / 1M Token` });
      rows.push({ label: `${prefix}输出价格`, value: `${price(source.output)} / 1M Token` });
      if (source.cacheRead !== undefined) rows.push({ label: `${prefix}缓存读取`, value: `${price(source.cacheRead)} / 1M Token` });
      if (source.cacheWrite !== undefined) rows.push({ label: `${prefix}缓存写入`, value: `${price(source.cacheWrite)} / 1M Token` });
      if (source.cacheWrite1h !== undefined) rows.push({ label: `${prefix}缓存写入(1h)`, value: `${price(source.cacheWrite1h)} / 1M Token` });
    };
    push("", rates);
    if (rates.longContext) push("长上下文", rates.longContext);
    if (rates.timeBased) rows.push({ label: "时段计价", value: "高峰时段另有加价，按实际请求时间结算" });
  }
  if (pricing.groupRatio !== undefined) rows.push({ label: "分组倍率", value: `${formatPriceNumber(pricing.groupRatio)}x（已计入上述价格）` });
  return rows;
}

export function estimateMediaPrice(pricing?: MediaModelPricing): { price: string; tips: string } | null {
  if (!hasMediaModelPrice(pricing) || !pricing) return null;
  const groupRatio = readGroupRatio(pricing);
  const currency = pricing.currency?.trim() || "积分";
  const groupTip = pricing.groupRatio !== undefined ? ` · 分组倍率 ${formatPriceNumber(pricing.groupRatio)}x` : "";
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

export type CloudMediaGenerationRequest = Omit<MediaGenerationRequest, "outputDirectory">;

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
