import { compareVideoResolutions } from "@coda/media/types";
import { modelCatalogEntrySchema, resolveUpstreamCompatModel, findVideoChannelAdapter, imageOptions } from "@coda/providers/compat";
import type { VideoMode } from "@coda/providers/types";
import type { NewApiMediaModel } from "@coda/providers/media/newApi";
import type { MusicModelCapabilities } from "@coda/music/types";
import { z } from "zod";
import type { Session, Source } from "./auth";
import { linkedSources, query, remember, type Payer } from "./sources";
import type { Model } from "../src/types";

const entrySchema = z.object({
  id: z.string(),
  coda: z.object({
    id: z.string(), mediaType: z.enum(["video", "audio", "image"]), upstreamModelId: z.string().min(1),
    isPrimary: z.boolean(), group: z.string(), groupLabel: z.string().optional(),
    supportedEndpoints: z.array(z.string()), endpointConstrained: z.boolean(),
    spec: z.object({
      label: z.string().trim().min(1).max(128).optional().catch(undefined),
      adaptiveRequiresInput: z.boolean().nullish(),
      protocol: z.string().optional(), music: z.unknown().optional(),
      modes: z.unknown().optional(), mode: z.unknown().optional(),
      durationResolutionMap: z.unknown().optional(), audio: z.unknown().optional(),
      resolutions: z.array(z.string().max(32)).max(16).nullish(),
      ratio: z.array(z.string().trim().max(16)).max(16).nullish(),
      ratios: z.array(z.string().trim().max(16)).max(16).nullish(),
      imageSizes: z.array(z.string().trim().min(1).max(64)).max(64).nullish().catch(undefined),
      imageRatios: z.array(z.string().regex(/^[1-9]\d{0,3}:[1-9]\d{0,3}$/)).max(64).nullish().catch(undefined),
      maxReferences: z.number().int().nonnegative().nullish().catch(undefined),
    }).nullish(),
  }),
});
// `view` 给页面，`provider` 用于提交，里面是网关自己的条目编号。
export type Choice = { view: Model; provider: NewApiMediaModel };

function choice(raw: unknown): Choice | undefined {
  const parsed = entrySchema.safeParse(raw);
  if (!parsed.success) return;
  const { id, coda } = parsed.data;
  if (id !== coda.id) return;
  const { upstreamModelId, isPrimary, group, spec, supportedEndpoints, endpointConstrained } = coda;
  const base = { modelId: id, upstreamModelId, group, category: coda.groupLabel || group, isPrimary };
  const preset = resolveUpstreamCompatModel(upstreamModelId);
  const label = spec?.label ?? (preset.label || upstreamModelId).slice(0, 128);
  if (coda.mediaType === "audio") {
    if (spec?.protocol !== "newApiMusicAsync" || (endpointConstrained && !supportedEndpoints.includes("music"))) return;
    const audio = modelCatalogEntrySchema.safeParse({
      id, label, type: "audio", protocol: spec.protocol, music: spec.music,
    });
    if (!audio.success || audio.data.type !== "audio" || !audio.data.music?.operations.includes("generate")) return;
    const music = audio.data.music as MusicModelCapabilities;
    return {
      view: { ...base, label, kind: "music", music },
      provider: { modelId: id, upstreamModelId, type: "audio", protocol: "newApiMusicAsync", music },
    };
  }
  if (coda.mediaType === "image") {
    const generates = !endpointConstrained || supportedEndpoints.includes("image-generation");
    const edits = !endpointConstrained || supportedEndpoints.includes("image-edit");
    if (!generates && !edits) return;
    // 目录没有声明时，与桌面一样取自图片尺寸登记。
    const options = imageOptions(upstreamModelId);
    const sizes = spec?.imageSizes ?? options.imageSizes;
    const ratios = spec?.imageRatios ?? options.imageRatios;
    const mode = !edits ? ["text"] : Array.isArray(spec?.modes) && spec.modes.length ? spec.modes : ["text", "singleImage", "multiReference"];
    const many = mode.some(item => item === "multiReference" || Array.isArray(item));
    const max = many ? Math.min(spec?.maxReferences ?? 16, 16) : mode.includes("singleImage") ? 1 : 0;
    return {
      view: { ...base, label, kind: "picture", sizes, ratios, references: { min: generates ? 0 : 1, max } },
      provider: {
        modelId: id, upstreamModelId, type: "image", protocol: "openaiImages",
        mode, imageSizes: sizes, imageRatios: ratios, maxReferences: max,
      },
    };
  }
  const unified = supportedEndpoints.includes("openai-video");
  const alternate = supportedEndpoints.includes("video-generation");
  if (endpointConstrained && !unified && !alternate) return;
  const fallback = preset.type === "video" ? preset : undefined;
  const channel = findVideoChannelAdapter(upstreamModelId);
  const flow = channel?.id === "flow2api";
  const declaredRatios = spec?.ratio?.length ? spec.ratio : spec?.ratios?.length ? spec.ratios : undefined;
  const ratios = declaredRatios ?? fallback?.ratio;
  const declaredSizes = [...new Set(spec?.resolutions?.map(value => value.trim())
    .filter(value => value && value.toLowerCase() !== "auto"))];
  const video = modelCatalogEntrySchema.safeParse({
    id, label, type: "video", protocol: "newApiVideoAsync",
    modes: spec?.modes ?? spec?.mode ?? fallback?.modes ?? ["text"],
    durationResolutionMap: spec?.durationResolutionMap ?? fallback?.durationResolutionMap,
    ratio: ratios?.length ? ratios : undefined,
    audio: flow ? undefined : spec?.audio ?? fallback?.audio,
  });
  if (!video.success || video.data.type !== "video") return;
  const { modes, audio } = video.data;
  const durationResolutionMap = video.data.durationResolutionMap?.flatMap(item => {
    let resolution = item.resolution.filter(value => value.toLowerCase() !== "auto");
    if (flow) {
      resolution = [];
    } else if (declaredSizes.length) {
      if (spec?.durationResolutionMap && resolution.length) {
        const allowed = new Set(declaredSizes.map(value => value.toLowerCase()));
        resolution = resolution.filter(value => allowed.has(value.toLowerCase()));
        if (!resolution.length) return [];
      } else {
        resolution = [...declaredSizes];
      }
    } else if (!resolution.length && channel) {
      resolution = [...(channel.models[upstreamModelId]?.durationResolutionMap[0]?.resolution ?? [])];
    }
    return [{ ...item, resolution: resolution.sort(compareVideoResolutions) }];
  });
  if (durationResolutionMap && !durationResolutionMap.length) return;
  const options = (modes ?? []).flatMap(mode => {
    const key = Array.isArray(mode) ? "references" : mode;
    const entries = durationResolutionMap?.filter(item => !item.modes || item.modes.some(value => value === key));
    return (entries ?? [{ duration: [], resolution: [] }]).map(item => ({
      mode: mode as VideoMode, duration: item.duration, resolution: item.resolution,
    }));
  });
  const provider: NewApiMediaModel = {
    modelId: id, upstreamModelId, type: "video", protocol: "newApiVideoAsync",
    videoEndpoint: !unified && alternate ? "video-generation" : undefined,
    adaptiveRequiresInput: spec?.adaptiveRequiresInput === true || fallback?.adaptiveRequiresInput === true,
    mode: modes, durationResolutionMap, audio, ratio: ratios,
    strictDurations: !!spec?.durationResolutionMap || fallback?.strictDurations,
    strictResolutions: !!spec?.durationResolutionMap || !!declaredSizes.length || fallback?.strictResolutions,
    strictRatios: !!declaredRatios || fallback?.strictRatios,
  };
  return {
    view: { ...base, label, kind: "video", options, audio, ratios, adaptiveRequiresInput: provider.adaptiveRequiresInput },
    provider,
  };
}

// 关联账号的模型写明站点和账号，编号带上是哪条关联。
function linkedChoice({ view, provider }: Choice, { key, id, tenant, label, account }: Source): Choice {
  return {
    provider,
    view: {
      ...view, modelId: key + view.modelId,
      label: [view.label, label, account].join(" · "), category: [label, account, view.category].join(" · "),
      sourceId: id, sourceTenant: tenant, sourceLabel: label, sourceAccount: account, sourceModelLabel: view.label,
    },
  };
}

async function load(payer: Payer) {
  const { data } = z.object({ data: z.array(z.unknown()) }).parse(await query(payer, "/v1/models"));
  const entries = new Map<string, Choice>();
  for (const raw of data) {
    const item = choice(raw);
    if (!item) continue;
    const { upstreamModelId, group, isPrimary } = item.view;
    const key = JSON.stringify([upstreamModelId, group]);
    if (isPrimary || !entries.has(key)) entries.set(key, item);
  }
  const { source } = payer;
  return Array.from(entries.values(), item => source ? linkedChoice(item, source) : item);
}

// 一个付款账号的目录。
export function catalog(payer: Payer) {
  return remember(payer.session, payer.source?.key ?? "models", () => load(payer));
}

// 全部关联账号的目录。各站点互不影响，读不到的先不列。
export async function linkedCatalog(session: Session) {
  const sources = (await linkedSources(session)).filter(source => source.media);
  const found = await Promise.allSettled(sources.map(source => catalog({ session, source })));
  return found.flatMap(item => item.status === "fulfilled" ? item.value : []);
}
