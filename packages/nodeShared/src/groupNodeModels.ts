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
  durationResolutionMap?: readonly { duration: readonly number[]; resolution: readonly string[] }[];
  audio?: boolean | "optional";
  voices?: readonly { title: string; voice: string }[];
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
  pricingRows: { label: string; value: string }[];
};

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
    if (model.protocol === "newApiMusicAsync") badges.push("音乐生成");
    else if (model.protocol === "openaiSpeech") badges.push("语音合成");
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
