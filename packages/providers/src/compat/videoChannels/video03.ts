import { z } from "zod";
import type { VideoRequest } from "../types";
import { invalid, mediaInputToDataOrUrl } from "../endpoints";
import type { VideoChannelAdapter, VideoChannelModel } from "./index";

// 上游站点 插件 video-03 1.0.1（AITREEZ 渠道「<上游供应商> Video (03)」，openai_video，源码 sha256 940a78d9…42dde87d1）：
// 提示词必填，整数秒与分辨率按模型档位；首尾帧与参考图一律并入 images 作参考图（不区分首尾帧），提示词里的
// @Image/参考图、@Video/参考视频、@Audio/参考音频 序号不能超过素材数；比例见 allRatios / standardRatios（adaptive 会被改成 16:9）；
// 普通版 2.0、Fast 2.0 与 Fast GW 必带至少一张参考图，普通版 2.0 另限制六种比例与 8000 码点提示词上限；
// 只有 H3 768P、2K 接受 enable_audio，其余模型静默忽略。
// ACT: 插件的参考视频、音频只收公开 HTTP(S) 地址，而 Coda 客户端素材以内联数据提交，暂只声明参考图；
// 客户端能提供公开素材地址后，再按插件上限（9/3/3、2.5 系列 30/10/10，Mini 与 H3 按次不收视频音频）放开。
const allRatios = ["16:9", "9:16", "1:1", "4:3", "3:4", "3:2", "2:3", "21:9"] as const;
const standardRatios = ["16:9", "9:16", "1:1", "4:3", "3:4", "21:9"] as const;

type Spec = {
  label: string;
  vendor?: "seedance" | "hailuo";
  resolution: string[];
  min: number;
  max: number;
  images: number;
  requireImage?: boolean;
  audio?: boolean;
  ratios?: readonly string[];
  maxPromptLength?: number;
};

const specs: Record<string, Spec> = {
  "seedance-cn-2.0-03-aitreez": { label: "Seedance 2.0 国内 03", vendor: "seedance", resolution: ["480p", "720p"], min: 4, max: 15, images: 9, requireImage: true, ratios: standardRatios, maxPromptLength: 8000 },
  "seedance-cn-2.0-fast-03-aitreez": { label: "Seedance 2.0 Fast 国内 03", vendor: "seedance", resolution: ["480p", "720p"], min: 4, max: 15, images: 9, requireImage: true },
  "seedance-cn-2.0-fast-gw-03-aitreez": { label: "Seedance 2.0 Fast GW 国内 03", vendor: "seedance", resolution: ["480p", "720p"], min: 4, max: 15, images: 9, requireImage: true },
  "seedance-cn-2.0-gw-03-aitreez": { label: "Seedance 2.0 GW 国内 03", vendor: "seedance", resolution: ["480p", "720p"], min: 4, max: 15, images: 9 },
  "seedance-cn-2.0-mini-03-aitreez": { label: "Seedance 2.0 Mini 国内 03", vendor: "seedance", resolution: ["720p"], min: 5, max: 15, images: 9 },
  "seedance-cn-2.5-03-aitreez": { label: "Seedance 2.5 国内 03", vendor: "seedance", resolution: ["480p", "720p", "1080p"], min: 4, max: 30, images: 30 },
  "seedance-cn-2.5-gw-03-aitreez": { label: "Seedance 2.5 GW 国内 03", vendor: "seedance", resolution: ["480p", "720p"], min: 4, max: 30, images: 30 },
  "seedance-cn-2.5-pro-03-aitreez": { label: "Seedance 2.5 Pro 国内 03", vendor: "seedance", resolution: ["720p"], min: 10, max: 30, images: 30 },
  "minimax-h3-768p-03-aitreez": { label: "MiniMax H3 768P 03", vendor: "hailuo", resolution: ["768P"], min: 4, max: 15, images: 9, audio: true },
  "minimax-h3-2k-03-aitreez": { label: "MiniMax H3 2K 03", vendor: "hailuo", resolution: ["2K"], min: 4, max: 15, images: 9, audio: true },
  "minimax-h3-req-03-aitreez": { label: "MiniMax H3 按次 03", vendor: "hailuo", resolution: ["720p", "1080p"], min: 4, max: 15, images: 9 },
  "wan-3.0-pro-03-aitreez": { label: "Wan 3.0 Pro 03", resolution: ["720p", "1080p"], min: 4, max: 30, images: 9 },
};

const range = (min: number, max: number) => Array.from({ length: max - min + 1 }, (_, index) => min + index);
const models: Record<string, VideoChannelModel> = Object.fromEntries(Object.entries(specs).map(([id, spec]) => [id, {
  label: spec.label, ...(spec.vendor ? { vendor: spec.vendor } : {}),
  modes: [...(spec.requireImage ? [] : ["text"]), [`imageReference:${spec.images}`]],
  durationResolutionMap: [{ duration: range(spec.min, spec.max), resolution: spec.resolution }],
  ...(spec.audio ? { audio: "optional" as const } : {}),
}]));

const upstreamSchema = z.strictObject({
  model: z.string(), modelId: z.string().optional(), prompt: z.string().trim().min(1),
  seconds: z.coerce.number().int().positive(), duration: z.coerce.number().int().positive().optional(),
  resolution: z.string(), images: z.array(z.string().regex(/^(https?:\/\/|data:image\/)/i)).min(1).max(30).optional(),
  aspect_ratio: z.enum(allRatios).optional(), enable_audio: z.boolean().optional(),
  n: z.literal(1).optional(), request_id: z.string().optional(), requestId: z.string().optional(),
});

function assertPromptReferences(prompt: string, images: number) {
  const tags = [[/(?:@Image|参考图)\s*(\d+)/gi, images], [/(?:@Video|参考视频)\s*(\d+)/gi, 0], [/(?:@Audio|参考音频)\s*(\d+)/gi, 0]] as const;
  for (const [pattern, count] of tags) {
    if ([...prompt.matchAll(pattern)].some(match => Number(match[1]) > count)) invalid("提示词引用的参考素材序号超出已提供的数量");
  }
}

export const video03Adapter: VideoChannelAdapter = {
  id: "video-03",
  models,
  assertRequest(request, options) {
    const spec = specs[request.model]!;
    const { duration, resolution } = request;
    if (duration === undefined || resolution === undefined) invalid("请选择视频时长与分辨率");
    if (!Number.isInteger(duration) || duration < spec.min || duration > spec.max || (!options?.declaredResolution && !spec.resolution.includes(resolution))) {
      invalid(`该模型支持 ${spec.min}-${spec.max} 秒，分辨率 ${spec.resolution.join("、")}`);
    }
    if (request.firstFrame || request.lastFrame) invalid("该渠道不区分首尾帧，请改用参考图");
    if (request.videos?.length || request.audios?.length) invalid("该渠道暂只接受参考图，不接受参考视频或音频");
    const images = request.images?.length ?? 0;
    if (images > spec.images) invalid(`该模型最多 ${spec.images} 张参考图`);
    if (spec.requireImage && !images) invalid("该模型需要至少一张参考图");
    const allowedRatios = spec.ratios ?? allRatios;
    if (request.ratio !== undefined && !allowedRatios.includes(request.ratio)) invalid(`视频比例仅支持 ${allowedRatios.join("、")}`);
    if (spec.maxPromptLength !== undefined && Array.from(request.prompt.trim()).length > spec.maxPromptLength) {
      invalid(`视频提示词不能超过 ${spec.maxPromptLength} 个字符`);
    }
    if (request.generateAudio !== undefined && !spec.audio) invalid("该模型不支持音频选项");
    if (request.watermark !== undefined) invalid("Coda 暂未开放该渠道的水印参数");
    assertPromptReferences(request.prompt, images);
  },
  buildPayload(request) {
    const images = (request.images ?? []).map(image => mediaInputToDataOrUrl(image, "image"));
    return {
      model: request.model, prompt: request.prompt.trim(), seconds: request.duration, resolution: request.resolution,
      ...(images.length ? { images } : {}),
      ...(request.ratio === undefined ? {} : { aspect_ratio: request.ratio }),
      ...(request.generateAudio === undefined ? {} : { enable_audio: request.generateAudio }),
    };
  },
  // 只做结构与一致性校验；时长、分辨率、比例、素材与音频规则由随后的 assertCompatVideoRequest 调用 assertRequest 检查。
  assertUpstreamBody(body): VideoRequest {
    const parsed = upstreamSchema.safeParse(body);
    if (!parsed.success) invalid("Video 03 视频参数无效：请使用声明的时长、分辨率、比例与参考图字段");
    const value = parsed.data;
    const spec = specs[value.model];
    if (!spec || (value.modelId !== undefined && value.modelId !== value.model)
      || (value.duration !== undefined && value.duration !== value.seconds)) invalid("Video 03 视频模型或时长参数不一致");
    return {
      model: value.model, prompt: value.prompt, duration: value.seconds, resolution: value.resolution,
      mode: value.images ? [`imageReference:${value.images.length}`] : "text",
      ...(value.images ? { images: value.images.map(url => ({ type: "url" as const, url })) } : {}),
      ...(value.aspect_ratio === undefined ? {} : { ratio: value.aspect_ratio }),
      ...(value.enable_audio === undefined ? {} : { generateAudio: value.enable_audio }),
    };
  },
};
