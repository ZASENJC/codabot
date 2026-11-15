import type { MusicModelCapabilities } from "@coda/music";
import { hasMediaModelPrice, type MediaModel } from "@coda/media/types";
import { modelCatalogEntrySchema, type ModelCatalogEntry } from "@coda/providers/compat";
import type { SiteModelMetadata } from "@coda/identity/types";

export type CatalogModel = ModelCatalogEntry;
export type MediaCatalogModel = Extract<CatalogModel, { type: "image" | "video" | "audio" }>;

const modelSchema = modelCatalogEntrySchema;

function formatProviderLabel(meta?: SiteModelMetadata) {
  return meta?.category?.trim() || meta?.group?.trim() || meta?.vendor?.trim() || "站点模型";
}

function attachSiteMetadata(meta?: SiteModelMetadata) {
  return {
    ...(meta?.category ? { category: meta.category } : {}),
    ...(meta?.categoryOrder !== undefined ? { categoryOrder: meta.categoryOrder } : {}),
    ...(meta?.group ? { group: meta.group } : {}),
    ...(meta?.groups?.length ? { groups: meta.groups } : {}),
    ...(meta?.vendor ? { vendor: meta.vendor } : {}),
    ...(meta?.pricing ? { pricing: meta.pricing } : {}),
  };
}

function sortByCategoryOrder<T extends { modelId: string; providerLabel: string }>(items: T[], metadata?: Record<string, SiteModelMetadata>) {
  if (!metadata) return items;
  const categoryFirstIndex = new Map<string, number>();
  const categoryMinOrder = new Map<string, number>();
  items.forEach((item, index) => {
    const label = metadata[item.modelId]?.category?.trim() || item.providerLabel;
    if (!categoryFirstIndex.has(label)) categoryFirstIndex.set(label, index);
    const order = metadata[item.modelId]?.categoryOrder ?? Infinity;
    const prev = categoryMinOrder.get(label) ?? Infinity;
    if (order < prev) categoryMinOrder.set(label, order);
  });
  return items
    .map((item, index) => {
      const label = metadata[item.modelId]?.category?.trim() || item.providerLabel;
      return {
        item,
        index,
        groupOrder: categoryMinOrder.get(label) ?? Infinity,
        groupFirstIndex: categoryFirstIndex.get(label) ?? index,
      };
    })
    .sort((left, right) =>
      left.groupOrder - right.groupOrder
      || left.groupFirstIndex - right.groupFirstIndex
      || left.index - right.index)
    .map(entry => entry.item);
}

function toMediaModel(model: MediaCatalogModel, meta?: SiteModelMetadata): MediaModel {
  return {
    providerLabel: formatProviderLabel(meta), modelId: model.id, label: model.label, type: model.type, protocol: model.protocol,
    ...(hasMediaModelPrice(meta?.pricing) ? { supportsPrice: true } : {}),
    ...attachSiteMetadata(meta),
    ...(meta?.upstreamModelId ? { upstreamModelId: meta.upstreamModelId } : {}),
    ...(model.vendor ? { vendor: model.vendor } : {}),
    ...(model.endpointStyle ? { endpointStyle: model.endpointStyle } : {}),
    ...(model.type === "image" ? {
      ...(model.modes ? { mode: model.modes } : {}),
      ...(model.imageSizes ? { imageSizes: model.imageSizes } : {}),
      ...(model.imageRatios ? { imageRatios: model.imageRatios } : {}),
      ...(model.qualities ? { qualities: model.qualities } : {}),
      ...(model.outputFormats ? { outputFormats: model.outputFormats } : {}),
      ...(model.maxReferences === undefined ? {} : { maxReferences: model.maxReferences }),
      ...(model.supportsMask === undefined ? {} : { supportsMask: model.supportsMask }),
    } : {}),
    ...(model.type === "video" ? { ...(model.modes ? { mode: model.modes } : {}), ...(model.durationResolutionMap ? { durationResolutionMap: model.durationResolutionMap } : {}),
      ...(model.audio === undefined ? {} : { audio: model.audio }) } : {}),
    ...(model.type === "audio" ? {
      ...(model.voices ? { voices: model.voices } : {}),
      ...(model.formats ? { formats: model.formats } : {}),
      ...(model.sampleRates ? { sampleRates: model.sampleRates } : {}),
      ...(model.maxReferences === undefined ? {} : { maxReferences: model.maxReferences }),
      ...(model.music ? { music: model.music as MusicModelCapabilities } : {}),
    } : {}),
  };
}

// 工作台与桌面端目录只消费由 SSO 返回并经 schema 校验的 modelSpec，不再直接推断或持有上游站点配置。
export function createCloudModelCatalog(env = process.env) {
  const ssoOrigin = env.CODA_SSO_ORIGIN?.trim().replace(/\/$/, "");
  if (!ssoOrigin) {
    throw new Error("CODA_SSO_ORIGIN 必须配置");
  }
  const allowedIssuers = new Set([`${ssoOrigin}/oidc`, ssoOrigin]);

  function resolveModels(issuer: string, modelIds: Iterable<string>, metadata?: Record<string, SiteModelMetadata>): CatalogModel[] {
    if (!allowedIssuers.has(issuer)) throw Object.assign(new Error("登录身份签发方未配置，请重新登录"), { status: 401 });
    const entitled = [...new Set([...modelIds].map(id => id.trim()).filter(Boolean))];
    return entitled.map(id => {
      const parsed = modelSchema.safeParse(metadata?.[id]?.modelSpec);
      if (!parsed.success || parsed.data.id !== id) throw Object.assign(new Error("SSO 模型能力声明无效"), { status: 502 });
      return parsed.data;
    });
  }

  return {
    text(issuer: string, modelIds: Iterable<string>, metadata?: Record<string, SiteModelMetadata>) {
      const list = resolveModels(issuer, modelIds, metadata).flatMap(model => {
        if (model.type !== "text") return [];
        const meta = metadata?.[model.id];
        const supportedProtocols = meta?.supportedProtocols?.filter(
          item => item === "openai-completions" || item === "openai-responses",
        );
        const preferredProtocol = meta?.preferredProtocol === "openai-completions" || meta?.preferredProtocol === "openai-responses"
          ? meta.preferredProtocol
          : undefined;
        return [{
          providerLabel: formatProviderLabel(meta), protocol: "openai-completions" as const,
          modelId: model.id, label: model.label, streaming: model.streaming === true, toolCalls: model.toolCalls === true,
          contextWindow: model.contextWindow ?? 262144, maxOutputTokens: model.maxOutputTokens ?? 32768, reasoningLevels: model.reasoningLevels ?? [],
          ...(supportedProtocols?.length ? { supportedProtocols } : {}),
          ...(preferredProtocol ? { preferredProtocol } : {}),
          ...attachSiteMetadata(meta),
        }];
      });
      return sortByCategoryOrder(list, metadata);
    },
    media(issuer: string, modelIds: Iterable<string>, metadata?: Record<string, SiteModelMetadata>) {
      const list = resolveModels(issuer, modelIds, metadata).flatMap(model => model.type !== "text" ? [toMediaModel(model, metadata?.[model.id])] : []);
      return sortByCategoryOrder(list, metadata);
    },
  };
}

export type CloudModelCatalog = ReturnType<typeof createCloudModelCatalog>;
