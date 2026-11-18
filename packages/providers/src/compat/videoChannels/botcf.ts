import { z } from "zod";
import { invalid, videoContentItems } from "../endpoints";
import type { VideoChannelAdapter, VideoChannelModel } from "./index";

// 上游站点 contrib/video-plugins/video-botcf01（openai_video）：Seedance 整数 1-15 秒（2.5 为 1-30 秒）、按模型档位分辨率；
// MiniMax H3 固定 768P、1-15 秒；首尾帧与参考素材按 content 角色读取，比例缺省时有素材取 adaptive、否则 16:9。
const frameModes = ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional"];
const seconds = (max: number) => Array.from({ length: max }, (_, index) => index + 1);
const seedance = (label: string, resolution: string[], max: number): VideoChannelModel => ({
  label, vendor: "seedance", modes: [...frameModes, ["imageReference:9", "videoReference:3", "audioReference:3"]],
  durationResolutionMap: [{ duration: seconds(max), resolution }], audio: "optional",
});

const models: Record<string, VideoChannelModel> = {
  "seedance-cn-2.0-aitreez": seedance("Seedance 2.0 国内", ["480p", "720p", "1080p", "4k"], 15),
  "seedance-cn-2.0-fast-aitreez": seedance("Seedance 2.0 Fast 国内", ["480p", "720p"], 15),
  "seedance-cn-2.0-mini-aitreez": seedance("Seedance 2.0 Mini 国内", ["480p", "720p"], 15),
  "seedance-cn-2.5-aitreez": seedance("Seedance 2.5 国内", ["480p", "720p", "1080p"], 30),
  "seedance-intl-2.0-aitreez": seedance("Seedance 2.0 国际", ["480p", "720p", "1080p", "4k"], 15),
  "seedance-intl-2.0-fast-aitreez": seedance("Seedance 2.0 Fast 国际", ["480p", "720p"], 15),
  "seedance-intl-2.0-mini-aitreez": seedance("Seedance 2.0 Mini 国际", ["480p", "720p"], 15),
  "seedance-intl-2.5-aitreez": seedance("Seedance 2.5 国际", ["480p", "720p", "1080p"], 30),
  "minimax-h3-768p-aitreez": { label: "MiniMax H3 768P", vendor: "hailuo", modes: frameModes, durationResolutionMap: [{ duration: seconds(15), resolution: ["768P"] }] },
};

const botcfRatios = ["16:9", "9:16", "1:1", "4:3", "3:4", "21:9", "adaptive"] as const;
const source = z.strictObject({ url: z.string().min(1) });
const contentItem = z.discriminatedUnion("type", [
  z.strictObject({ type: z.literal("image_url"), image_url: source, role: z.enum(["first_frame", "last_frame", "reference_image"]) }),
  z.strictObject({ type: z.literal("video_url"), video_url: source, role: z.literal("reference_video") }),
  z.strictObject({ type: z.literal("audio_url"), audio_url: source, role: z.literal("reference_audio") }),
]);
const upstreamSchema = z.strictObject({
  model: z.string(), modelId: z.string().optional(), prompt: z.string().trim().min(1),
  seconds: z.coerce.number().int().positive(), duration: z.coerce.number().int().positive().optional(),
  resolution: z.string(), content: z.array(contentItem).max(15).optional(),
  ratio: z.enum(botcfRatios).optional(),
  generate_audio: z.boolean().optional(), n: z.literal(1).optional(),
  request_id: z.string().optional(), requestId: z.string().optional(),
});

export const botcfAdapter: VideoChannelAdapter = {
  id: "video-botcf01",
  models,
  assertRequest(request, options) {
    const entries = models[request.model]!.durationResolutionMap;
    if (request.duration === undefined || request.resolution === undefined) invalid("请选择视频时长与分辨率");
    // 分辨率已按模型声明校验时只复核时长，代码清单不再覆盖后台同步的分辨率。
    const matches = (entry: (typeof entries)[number]) => entry.duration.includes(request.duration!)
      && (options?.declaredResolution || entry.resolution.includes(request.resolution!));
    if (!entries.some(matches)) invalid("所选视频时长与分辨率不受该模型支持");
    const hasFrames = Boolean(request.firstFrame || request.lastFrame);
    const hasReferences = Boolean(request.images?.length || request.videos?.length || request.audios?.length);
    if (hasFrames && hasReferences) invalid("BotCF 视频参考素材数量或模式冲突");
    if (request.ratio !== undefined && !(botcfRatios as readonly string[]).includes(request.ratio)) invalid(`视频比例仅支持 ${botcfRatios.join("、")}`);
    if (request.ratio === "adaptive" && !hasFrames && !hasReferences) invalid("自适应比例需要参考素材");
    if (request.watermark !== undefined) invalid("Coda 暂未开放该渠道的水印参数");
  },
  buildPayload(request) {
    const content = videoContentItems(request);
    return {
      model: request.model, prompt: request.prompt.trim(), seconds: request.duration, resolution: request.resolution,
      ...(content.length ? { content } : {}),
      ...(request.ratio === undefined ? {} : { ratio: request.ratio }),
      ...(request.generateAudio === undefined ? {} : { generate_audio: request.generateAudio }),
    };
  },
  assertUpstreamBody(body) {
    const parsed = upstreamSchema.safeParse(body);
    if (!parsed.success) invalid("BotCF 视频参数无效：请使用声明的时长、分辨率与 content 素材字段");
    const value = parsed.data;
    const model = models[value.model];
    if (!model || (value.modelId !== undefined && value.modelId !== value.model)
      || (value.duration !== undefined && value.duration !== value.seconds)) invalid("BotCF 视频模型或时长参数不一致");
    // 分辨率由随后的 assertCompatVideoRequest 按模型声明校验（后台可同步上游新增的分辨率），这里只核对时长。
    if (!model.durationResolutionMap.some(entry => entry.duration.includes(value.seconds))) invalid("BotCF 视频时长不受该模型支持");
    const content = value.content ?? [];
    const count = (role: string) => content.filter(item => item.role === role).length;
    const first = count("first_frame"), last = count("last_frame");
    const image = count("reference_image"), video = count("reference_video"), audio = count("reference_audio");
    if (first > 1 || last > 1 || image > 9 || video > 3 || audio > 3 || ((first || last) && (image || video || audio))) invalid("BotCF 视频参考素材数量或模式冲突");
    if (value.model === "minimax-h3-768p-aitreez" && (image || video || audio || value.generate_audio !== undefined)) invalid("当前 H3 模型仅支持首尾帧，不支持混合参考或音频选项");
    if (value.ratio === "adaptive" && !content.length) invalid("自适应比例需要参考素材");
    const images = content.filter(item => item.type === "image_url");
    const videos = content.filter(item => item.type === "video_url");
    const audios = content.filter(item => item.type === "audio_url");
    const referenceMode = [
      ...(image ? [`imageReference:${image}` as const] : []),
      ...(video ? [`videoReference:${video}` as const] : []),
      ...(audio ? [`audioReference:${audio}` as const] : []),
    ];
    return {
      model: value.model, prompt: value.prompt, duration: value.seconds, resolution: value.resolution,
      mode: referenceMode.length ? referenceMode
        : first && last ? "startEndRequired" : first ? "singleImage" : last ? "startFrameOptional" : "text",
      firstFrame: images.find(item => item.role === "first_frame") ? { type: "url", url: images.find(item => item.role === "first_frame")!.image_url.url } : undefined,
      lastFrame: images.find(item => item.role === "last_frame") ? { type: "url", url: images.find(item => item.role === "last_frame")!.image_url.url } : undefined,
      images: images.filter(item => item.role === "reference_image").map(item => ({ type: "url", url: item.image_url.url })),
      videos: videos.map(item => ({ type: "url", url: item.video_url.url })),
      audios: audios.map(item => ({ type: "url", url: item.audio_url.url })),
      ...(value.ratio === undefined ? {} : { ratio: value.ratio }),
      generateAudio: value.generate_audio,
    };
  },
};
