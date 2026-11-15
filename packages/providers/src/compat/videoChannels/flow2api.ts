import { z } from "zod";
import type { MediaInput, VideoRequest } from "../types";
import { invalid, mediaInputToDataOrUrl } from "../endpoints";
import type { VideoChannelAdapter, VideoChannelModel } from "./index";

// 上游站点 plugins/tasks/flow2api（openai_video）：Flow 自选画面尺寸，拒绝 resolution/size/quality/generate_audio；
// 文生 4/6/8 秒；普通图生 1-2 张（首帧、尾帧）且 4/6 秒；r2v 1-3 张参考图且 8 秒；omni 0-3 张参考图 4/6/8/10 秒；比例 16:9 或 9:16。
const veo = (tier: string): VideoChannelModel => ({
  label: `Veo 3.1 ${tier}`,
  modes: ["text", "singleImage", "startEndRequired"],
  durationResolutionMap: [{ duration: [4, 6, 8], resolution: [], modes: ["text"] }, { duration: [4, 6], resolution: [], modes: ["singleImage", "startEndRequired"] }],
});
const referenceVeo = (tier: string): VideoChannelModel => ({
  label: `Veo 3.1 ${tier} 参考生视频`, modes: [["imageReference:3"]], durationResolutionMap: [{ duration: [8], resolution: [] }],
});

const models: Record<string, VideoChannelModel> = {
  "veo-3.1-lite-aitreez": veo("Lite"),
  "veo-3.1-fast-aitreez": veo("Fast"),
  "veo-3.1-quality-aitreez": veo("Quality"),
  "veo-3.1-lite-r2v-aitreez": referenceVeo("Lite"),
  "veo-3.1-fast-r2v-aitreez": referenceVeo("Fast"),
  "omni-1.1-flash-aitreez": { label: "Omni 1.1 Flash", modes: ["text", ["imageReference:3"]], durationResolutionMap: [{ duration: [4, 6, 8, 10], resolution: [] }] },
};
const referenceModels = new Set(["veo-3.1-lite-r2v-aitreez", "veo-3.1-fast-r2v-aitreez"]);
const imageSource = z.string().regex(/^(https:\/\/|data:image\/(png|jpeg|webp);base64,)/);
const imageValue = z.union([imageSource, z.strictObject({ url: imageSource })]);
const imageList = z.union([imageValue, z.array(imageValue).max(3)]).optional();
const upstreamSchema = z.strictObject({
  model: z.string(), modelId: z.string().optional(), prompt: z.string().trim().min(1).max(16000),
  seconds: z.coerce.number().int().positive(), duration: z.coerce.number().int().positive().optional(),
  n: z.literal(1).optional(), aspect_ratio: z.enum(["16:9", "9:16"]).optional(),
  image: imageList, input_reference: imageList, images: imageList, reference_images: imageList,
  request_id: z.string().optional(), requestId: z.string().optional(),
});

function image(input: MediaInput): string {
  const value = mediaInputToDataOrUrl(input, "image");
  if (!/^(https:\/\/|data:image\/(png|jpeg|webp);base64,)/.test(value)) invalid("Flow 参考图片仅支持 HTTPS 地址或 PNG、JPEG、WebP 图片");
  return value;
}

export const flow2apiAdapter: VideoChannelAdapter = {
  id: "flow2api",
  models,
  assertRequest(request) {
    const duration = request.duration;
    if (duration === undefined) invalid("请选择视频时长");
    if (request.resolution !== undefined) invalid("Flow 视频由比例决定画面尺寸，不接受分辨率参数");
    if (request.generateAudio !== undefined || request.watermark !== undefined || request.videos?.length || request.audios?.length) invalid("Flow 视频只接受提示词、时长、比例与参考图片");
    if (request.ratio !== undefined && request.ratio !== "16:9" && request.ratio !== "9:16") invalid("Flow 视频比例仅支持 16:9 或 9:16");
    if (request.prompt.trim().length > 16000) invalid("视频提示词不能超过 16000 个字符");
    if ((referenceModels.has(request.model) || request.model === "omni-1.1-flash-aitreez") && (request.firstFrame || request.lastFrame)) {
      invalid("该模型不区分首尾帧，请改用参考图");
    }
    const images = (request.firstFrame ? 1 : 0) + (request.lastFrame ? 1 : 0) + (request.images?.length ?? 0);
    const allowed = referenceModels.has(request.model) ? images >= 1 && images <= 3 && duration === 8
      : request.model === "omni-1.1-flash-aitreez" ? images <= 3 && [4, 6, 8, 10].includes(duration)
        : images === 0 ? [4, 6, 8].includes(duration) : images <= 2 && [4, 6].includes(duration);
    if (!allowed) invalid("Flow 视频要求：文生 4/6/8 秒；图生 1-2 张图 4/6 秒；参考生视频 1-3 张图 8 秒；Omni 至多 3 张图 4/6/8/10 秒");
  },
  buildPayload(request) {
    // 图片按首帧、尾帧、参考图顺序进入 images，插件据此选择 i2v 或 r2v 上游模型。
    const images = [request.firstFrame, request.lastFrame, ...(request.images ?? [])].filter((item): item is MediaInput => Boolean(item)).map(image);
    return {
      model: request.model, prompt: request.prompt.trim(), seconds: request.duration,
      ...(images.length ? { images } : {}),
      ...(request.ratio === undefined ? {} : { aspect_ratio: request.ratio }),
    };
  },
  assertUpstreamBody(body) {
    const parsed = upstreamSchema.safeParse(body);
    if (!parsed.success) invalid("Flow 视频参数无效：仅支持声明的时长、比例与参考图片字段");
    const value = parsed.data;
    if (!models[value.model] || (value.modelId !== undefined && value.modelId !== value.model)
      || (value.duration !== undefined && value.duration !== value.seconds)) invalid("Flow 视频模型或时长参数不一致");
    const images = [value.image, value.input_reference, value.images, value.reference_images]
      .flatMap(item => item === undefined ? [] : Array.isArray(item) ? item : [item]);
    const duration = value.seconds;
    const valid = referenceModels.has(value.model) ? images.length >= 1 && images.length <= 3 && duration === 8
      : value.model === "omni-1.1-flash-aitreez" ? images.length <= 3 && [4, 6, 8, 10].includes(duration)
        : images.length === 0 ? [4, 6, 8].includes(duration) : images.length <= 2 && [4, 6].includes(duration);
    if (!valid) invalid("Flow 视频时长与参考图片数量不匹配");
    const references = images.map(item => ({ type: "url" as const, url: typeof item === "string" ? item : item.url }));
    const mixed = referenceModels.has(value.model) || value.model === "omni-1.1-flash-aitreez";
    return {
      model: value.model, prompt: value.prompt, duration,
      mode: references.length ? mixed ? [`imageReference:${references.length}`] : references.length === 2 ? "startEndRequired" : "singleImage" : "text",
      ...(mixed ? { images: references } : { firstFrame: references[0], lastFrame: references[1] }),
      ...(value.aspect_ratio === undefined ? {} : { ratio: value.aspect_ratio }),
    };
  },
};
