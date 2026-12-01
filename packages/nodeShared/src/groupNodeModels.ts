import { getMusicOperationMeta, resolveMusicVersionTier, type MusicModelCapabilities } from "@coda/music";
import { buildModelPricingRows, readNodeModelId, type NodeModelPricing } from "@coda/nodes-scaffold/nodeAi";

export { readNodeModelId, type NodeModelPricing };

export type SelectableModelItem = {
  providerLabel: string;
  modelId: string;
  label: string;
  type?: "text" | "image" | "video" | "audio";
  protocol?: string;
  streaming?: boolean;
  toolCalls?: boolean;
  contextWindow?: number;
  maxOutputTokens?: number;
  reasoningLevels?: readonly string[];
  mode?: readonly (string | string[])[] | unknown;
  imageSizes?: readonly string[];
  imageRatios?: readonly string[];
  maxReferences?: number;
  supportsMask?: boolean;
  durationResolutionMap?: readonly { duration: readonly number[]; resolution: readonly string[] }[];
  audio?: boolean | "optional";
  voices?: readonly { title: string; voice: string }[];
  music?: MusicModelCapabilities;
  category?: string;
  categoryOrder?: number;
  group?: string;
  groups?: readonly string[];
  vendor?: string;
  pricing?: NodeModelPricing;
};

export type ModelTooltipDetail = {
  modelId: string;
  label: string;
  typeLabel: string;
  badges: string[];
  specs: { label: string; value: string }[];
  summary: string[];
  pricingRows: { label: string; value: string }[];
};

const referenceLabels: Record<string, { name: string; unit: string }> = {
  image: { name: "参考图", unit: "张" },
  video: { name: "参考视频", unit: "段" },
  audio: { name: "参考音频", unit: "段" },
};

// 图片、视频模型的简要说明：只写模型显式登记过的素材上限与编辑能力，字段缺失时不显示；模式、音频、时长与分辨率已在徽标和规格里。
export function buildModelCapabilityLines(model: SelectableModelItem): string[] {
  if (model.type === "image") {
    const lines: string[] = [];
    if (typeof model.maxReferences === "number") lines.push(model.maxReferences > 0 ? `支持最多 ${model.maxReferences} 张参考图` : "不支持参考图");
    if (model.supportsMask === true) lines.push("支持局部重绘");
    return lines;
  }
  if (model.type === "audio" && model.music) {
    const lines: string[] = [];
    const tier = resolveMusicVersionTier(model.modelId);
    if (tier) lines.push(tier.description);
    if (model.music.sources.min > 0) {
      const range = model.music.sources.min === model.music.sources.max
        ? `${model.music.sources.min}`
        : `${model.music.sources.min}–${model.music.sources.max}`;
      lines.push(`需提供 ${range} 段音频作为输入`);
    } else if (model.music.sources.max > 0 && model.music.sources.upload) {
      lines.push(`支持上传最多 ${model.music.sources.max} 段参考音频`);
    }
    if (model.music.instrumentalOnly) lines.push("仅生成纯音乐");
    return lines;
  }
  if (model.type !== "video" || !Array.isArray(model.mode)) return [];
  // 混合参考模式形如 ["imageReference:9", "audioReference:3"]，冒号后是该类素材上限。
  const limits = new Map<string, number>();
  for (const item of model.mode as readonly unknown[]) {
    if (!Array.isArray(item)) continue;
    for (const token of item) {
      const [kind = "", count] = String(token).split("Reference:");
      const value = Number(count);
      if (referenceLabels[kind] && Number.isInteger(value) && value > 0) limits.set(kind, Math.max(limits.get(kind) ?? 0, value));
    }
  }
  return ["image", "video", "audio"].flatMap(kind => {
    const value = limits.get(kind);
    const label = referenceLabels[kind]!;
    return value ? [`支持最多 ${value} ${label.unit}${label.name}`] : [];
  });
}

const videoModeLabels: Record<string, string> = {
  text: "文生视频",
  singleImage: "单图参考",
  startFrameOptional: "首帧可选",
  endFrameOptional: "尾帧可选",
  startEndRequired: "首尾帧必填",
};

function formatTokenCount(value: number) {
  if (value >= 1048576 && value % 1048576 === 0) return `${value / 1048576}M`;
  if (value >= 1024 && value % 1024 === 0) return `${value / 1024}K`;
  if (value >= 1000 && value % 1000 === 0) return `${value / 1000}K`;
  return String(value);
}

export function buildModelTooltipDetail(model: SelectableModelItem): ModelTooltipDetail {
  const type = model.type ?? "text";
  const typeLabel = type === "image" ? "图片" : type === "video" ? "视频" : type === "audio" ? "音频" : "文本";
  const badges: string[] = [typeLabel];
  const specs: { label: string; value: string }[] = [];

  if (type === "text") {
    if (model.streaming !== false) badges.push("流式输出");
    if (model.toolCalls) badges.push("工具调用");
    if (model.reasoningLevels?.length) badges.push("深度思考");
    if (model.contextWindow) specs.push({ label: "上下文", value: formatTokenCount(model.contextWindow) });
    if (model.maxOutputTokens) specs.push({ label: "最大输出", value: formatTokenCount(model.maxOutputTokens) });
  } else if (type === "image") {
    if (model.imageRatios?.length) specs.push({ label: "画面比例", value: model.imageRatios.join(" / ") });
    if (model.imageSizes?.length) specs.push({ label: "图片尺寸", value: model.imageSizes.join(" / ") });
  } else if (type === "video") {
    const modes = Array.isArray(model.mode) ? model.mode : [];
    for (const item of modes) {
      const label = Array.isArray(item) ? "混合参考" : videoModeLabels[String(item)] ?? String(item);
      if (label && !badges.includes(label)) badges.push(label);
    }
    if (model.audio === true) badges.push("含音频");
    else if (model.audio === "optional") badges.push("可选音频");
    if (model.durationResolutionMap?.length) {
      const text = model.durationResolutionMap
        .map(entry => `${entry.duration.map(duration => `${duration}秒`).join("/")} · ${entry.resolution.join("/")}`)
        .join("；");
      specs.push({ label: "视频规格", value: text });
    }
  } else if (type === "audio") {
    if (model.music) {
      const categories = new Set<string>();
      const opLabels: string[] = [];
      for (const op of model.music.operations) {
        const meta = getMusicOperationMeta(op);
        if (meta) {
          categories.add(meta.categoryLabel);
          if (!opLabels.includes(meta.label)) opLabels.push(meta.label);
        }
      }
      for (const category of categories) badges.push(category);
      if (!categories.size) badges.push("音乐生成");
      const tier = resolveMusicVersionTier(model.modelId);
      if (tier) badges.push(tier.label);
      if (opLabels.length) specs.push({ label: "支持功能", value: opLabels.join("、") });
      if (model.music.durationMax) specs.push({ label: "最长时长", value: `${model.music.durationMax} 秒` });
      if (model.music.variants?.length) specs.push({ label: "可用版本", value: model.music.variants.map(item => item.label).join(" / ") });
    } else if (model.protocol === "newApiMusicAsync") {
      badges.push("音乐生成");
    } else if (model.protocol === "openaiSpeech") {
      badges.push("语音合成");
    }
    if (model.voices?.length) specs.push({ label: "可选音色", value: model.voices.map(item => item.title).join("、") });
  }

  const category = model.category || model.vendor;
  if (category) specs.unshift({ label: "分类", value: category });
  const groupText = model.groups?.length ? model.groups.join("、") : model.group;
  if (groupText) specs.push({ label: "可用分组", value: groupText });

  const pricingRows = buildModelPricingRows(model.pricing);

  return {
    modelId: model.modelId,
    label: model.label,
    typeLabel,
    badges,
    specs,
    summary: buildModelCapabilityLines(model),
    pricingRows,
  };
}

export function resolveModelCategoryLabel(model: { category?: string; providerLabel?: string; group?: string; vendor?: string }) {
  return model.category?.trim() || model.providerLabel?.trim() || model.group?.trim() || model.vendor?.trim() || "站点模型";
}

export function groupNodeModels<T extends { providerLabel: string; category?: string; categoryOrder?: number; group?: string; vendor?: string }>(models: readonly T[]) {
  const buckets = new Map<string, { id: string; label: string; order: number; firstIndex: number; models: T[] }>();
  models.forEach((item, index) => {
    const label = resolveModelCategoryLabel(item);
    const order = typeof item.categoryOrder === "number" && Number.isFinite(item.categoryOrder) ? item.categoryOrder : Infinity;
    let bucket = buckets.get(label);
    if (!bucket) {
      bucket = { id: label, label, order, firstIndex: index, models: [] };
      buckets.set(label, bucket);
    } else if (order < bucket.order) {
      bucket.order = order;
    }
    bucket.models.push(item);
  });
  return [...buckets.values()]
    .sort((left, right) => left.order - right.order || left.firstIndex - right.firstIndex)
    .map(({ id, label, models: items }) => ({ id, label, models: items }));
}
