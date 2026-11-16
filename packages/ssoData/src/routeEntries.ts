import { declaredEndpointsOf, endpointFamilyOf, preferredEndpointFromProtocol } from "@coda/identity/endpoints";
import type {
  EndpointType,
  PreferredEndpoint,
  RouteEntryMediaType,
  SiteEntitlement,
  SiteId,
  SiteModelMetadata,
  SiteModelPricing,
  TenantId,
} from "@coda/identity/types";
import { isEmbeddingModelId } from "@coda/providers/compat";

// 归一后的路由条目事实（设计文档 §8.1）：三租户在进入策略合成前统一转换为此结构。
export interface RouteEntryFact {
  tenant: TenantId;
  entryId: string;
  upstreamModelId: string;
  groupKey: string;
  groupLabel: string;
  isPrimary: boolean;
  ratio?: number;
  mediaType: RouteEntryMediaType;
  declaredEndpoints?: EndpointType[];
  modelPreferredEndpoint?: PreferredEndpoint;
  modelSpec: unknown;
  pricing?: SiteModelPricing;
  categoryOrder?: number;
  metadata: SiteModelMetadata;
}

export function inferRouteEntryMediaType(
  upstreamModelId: string,
  rawType: unknown,
  protocol?: unknown,
  declaredEndpoints?: readonly EndpointType[],
): RouteEntryMediaType {
  if (rawType === "music" || (rawType === "audio" && protocol === "newApiMusicAsync")) return "music";
  if (rawType === "image") return "image";
  if (rawType === "video") return "video";
  if (rawType === "audio") return "audio";
  if (
    isEmbeddingModelId(upstreamModelId) ||
    Boolean(declaredEndpoints?.length && declaredEndpoints.every(item => endpointFamilyOf[item] === "embedding"))
  ) {
    return "embedding";
  }
  return "text";
}

export function normalizeSiteRouteEntries(shaped: SiteEntitlement, tenant: SiteId): RouteEntryFact[] {
  const metadataMap = shaped.modelMetadata ?? {};
  return shaped.modelIds.map(entryId => {
    const meta = metadataMap[entryId] ?? {};
    const upstreamModelId = meta.upstreamModelId?.trim() || entryId;
    const groupKey = meta.group?.trim() ?? "";
    const spec = meta.modelSpec && typeof meta.modelSpec === "object"
      ? (meta.modelSpec as { type?: unknown; protocol?: unknown })
      : undefined;
    const declared = declaredEndpointsOf(meta);
    const mediaType = inferRouteEntryMediaType(upstreamModelId, spec?.type, spec?.protocol, declared);
    return {
      tenant,
      entryId,
      upstreamModelId,
      groupKey,
      groupLabel: groupKey,
      isPrimary: meta.upstreamModelId === undefined,
      ...(typeof meta.pricing?.groupRatio === "number" ? { ratio: meta.pricing.groupRatio } : {}),
      mediaType,
      ...(declared.length ? { declaredEndpoints: declared } : {}),
      ...(meta.preferredEndpoint
        ? { modelPreferredEndpoint: meta.preferredEndpoint }
        : preferredEndpointFromProtocol(meta.preferredProtocol)
          ? { modelPreferredEndpoint: preferredEndpointFromProtocol(meta.preferredProtocol) }
          : {}),
      modelSpec: meta.modelSpec,
      ...(meta.pricing ? { pricing: meta.pricing } : {}),
      ...(meta.categoryOrder !== undefined ? { categoryOrder: meta.categoryOrder } : {}),
      metadata: meta,
    };
  });
}
