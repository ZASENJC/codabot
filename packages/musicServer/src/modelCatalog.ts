import type { MusicModelCapabilities } from "@coda/music";
import { hasMediaModelPrice, type MediaModel } from "@coda/media/types";
import { modelCatalogEntrySchema, type ModelCatalogEntry } from "@coda/providers/compat";
import type { SiteModelMetadata, TextWireProtocol } from "@coda/identity/types";

export type CatalogModel = ModelCatalogEntry;
export type MediaCatalogModel = Extract<CatalogModel, { type: "image" | "video" | "audio" }>;

const modelSchema = modelCatalogEntrySchema;
const legacyUuidSuffixRegex = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const supportedTextProtocolSet = new Set<TextWireProtocol>([
  "openai-completions",
  "openai-responses",
  "anthropic-messages",
  "google-generative-ai",
]);

/** 识别旧版 coda 计费分组条目 `<模型 ID>@<UUID>`，返回 `@` 前的裸模型 ID；非该形态返回 undefined。 */
export function parseLegacyUuidModelId(entryId: string): string | undefined {
  if (entryId.startsWith("custom:")) return undefined;
  const idx = entryId.lastIndexOf("@");
  if (idx <= 0 || idx + 1 >= entryId.length) return undefined;
  const suffix = entryId.slice(idx + 1);
  if (!legacyUuidSuffixRegex.test(suffix)) return undefined;
  return entryId.slice(0, idx);
}

/**
 * 通用内存回退解析：
 * 1) 精确命中原 ID 优先；
 * 2) 若原 ID 为旧 `<模型>@<UUID>` 形态，按裸模型 ID 匹配新列表的主条目（isPrimary 优先，其次裸模型 ID 条目）；
 * 3) 若原 ID 为已被去重的 `<模型>@<主分组>` 显式条目，且列表中存在同 `(base, group)` 的 `isPrimary` 主条目，则归并到该主条目。
 */
export function resolveOnlineModelId(
  requested: string,
  modelIds: readonly string[],
  metadata?: Record<string, SiteModelMetadata>,
): string | undefined {
  if (modelIds.includes(requested)) return requested;
  const base = parseLegacyUuidModelId(requested);
  if (base) {
    const primary = modelIds.find(id => {
      const meta = metadata?.[id];
      if (meta?.isPrimary !== true) return false;
      return id === base || meta.upstreamModelId === base;
    });
    if (primary) return primary;
    return modelIds.find(id => id === base && !id.includes("@"));
  }
  if (!requested.startsWith("custom:")) {
    const idx = requested.lastIndexOf("@");
    if (idx > 0 && idx + 1 < requested.length) {
      const requestedBase = requested.slice(0, idx);
      const requestedGroup = requested.slice(idx + 1).trim();
      if (requestedGroup) {
        return modelIds.find(id => {
          const meta = metadata?.[id];
          return meta?.isPrimary === true
            && meta.group?.trim() === requestedGroup
            && (id === requestedBase || meta.upstreamModelId === requestedBase);
        });
      }
    }
  }
  return undefined;
}

/** 展示用模型列表去重与排序：去掉与 isPrimary 主条目重复的 `@主分组` 副本，同一模型下主条目置前。 */
export function dedupAndSortGatewayModels(
  modelIds: Iterable<string>,
  metadata?: Record<string, SiteModelMetadata>,
): string[] {
  const uniqueIds = [...new Set([...modelIds].map(id => id.trim()).filter(Boolean))];
  const primaryGroupKeys = new Set<string>();
  const baseOf = (id: string, meta?: SiteModelMetadata) => {
    const upstream = meta?.upstreamModelId?.trim();
    if (upstream) return upstream;
    const idx = id.lastIndexOf("@");
    return idx > 0 ? id.slice(0, idx) : id;
  };

  for (const id of uniqueIds) {
    const meta = metadata?.[id];
    const isPrimary = meta?.isPrimary === true;
    const isBare = !id.includes("@");
    if (!isPrimary && !isBare) continue;
    const base = baseOf(id, meta);
    const group = meta?.group?.trim();
    if (group) primaryGroupKeys.add(`${base}\0${group}`);
  }

  const baseOrder = new Map<string, number>();
  const ranked: { id: string; groupOrder: number; rank: number; index: number }[] = [];
  uniqueIds.forEach((id, index) => {
    const meta = metadata?.[id];
    const isPrimary = meta?.isPrimary === true;
    const isBare = !id.includes("@");
    const base = baseOf(id, meta);
    const group = meta?.group?.trim();
    if (!isBare && !isPrimary && group && primaryGroupKeys.has(`${base}\0${group}`)) {
      return;
    }
    let groupOrder = baseOrder.get(base);
    if (groupOrder === undefined) {
      groupOrder = baseOrder.size;
      baseOrder.set(base, groupOrder);
    }
    const rank = isPrimary ? 0 : isBare ? 1 : 2;
    ranked.push({ id, groupOrder, rank, index });
  });

  ranked.sort((left, right) => left.groupOrder - right.groupOrder || left.rank - right.rank || left.index - right.index);
  return ranked.map(entry => entry.id);
}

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
      const orderedIds = dedupAndSortGatewayModels(modelIds, metadata);
      const list = resolveModels(issuer, orderedIds, metadata).flatMap(model => {
        if (model.type !== "text") return [];
        const meta = metadata?.[model.id];
        const supportedProtocols = meta?.supportedProtocols?.filter(
          (item): item is TextWireProtocol => supportedTextProtocolSet.has(item),
        );
        const preferredProtocol = meta?.preferredProtocol && supportedTextProtocolSet.has(meta.preferredProtocol)
          ? meta.preferredProtocol
          : undefined;
        const primaryProtocol: TextWireProtocol = preferredProtocol && (!supportedProtocols?.length || supportedProtocols.includes(preferredProtocol))
          ? preferredProtocol
          : (supportedProtocols?.[0] ?? "openai-completions");
        return [{
          providerLabel: formatProviderLabel(meta), protocol: primaryProtocol,
          modelId: model.id, label: model.label, streaming: model.streaming === true, toolCalls: model.toolCalls === true,
          contextWindow: model.contextWindow ?? 262144, maxOutputTokens: model.maxOutputTokens ?? 32768, reasoningLevels: model.reasoningLevels ?? [],
          ...(supportedProtocols?.length ? { supportedProtocols } : {}),
          ...(preferredProtocol ? { preferredProtocol } : {}),
          ...(meta?.isPrimary !== undefined ? { isPrimary: meta.isPrimary } : {}),
          ...(meta?.upstreamModelId ? { upstreamModelId: meta.upstreamModelId } : {}),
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
