import { randomUUID } from "node:crypto";
import { z } from "zod";
import type { CompatAuthContext, CompatModelSpec, CompatMultipartBody, CompatSiteId, EndpointStyle, MediaInput, MediaVendorFamily, OfficialEndpointSpec, VideoRequest } from "./types";
import { findVideoChannelAdapter } from "./videoChannels";
import type { reasoningLevelsSchema } from "./catalog";

export type UpstreamCompatCatalogEntry =
  | { id: string; label: string; type: "text"; protocol: "openaiChatCompletions"; streaming: boolean; toolCalls: boolean; contextWindow?: number; maxOutputTokens: number; reasoningLevels?: z.infer<typeof reasoningLevelsSchema> }
  | (Omit<CompatModelSpec, "modelId" | "upstreamModelId" | "mode"> & { id: string; label: string; modes?: CompatModelSpec["mode"] });

export const fixedCanonicalPorts = {
  video: { submit: "/v1/video/generations", status: "/v1/video/generations/:taskId", artifacts: "/v1/video/generations/:taskId/artifacts", cancel: "/v1/video/generations/:taskId/cancel" },
  audio: { submit: "/v1/audio/generations", status: "/v1/audio/generations/:taskId", artifacts: "/v1/audio/generations/:taskId/artifacts", cancel: "/v1/audio/generations/:taskId/cancel" },
  image: { submit: "/v1/images/generations", edit: "/v1/images/edits" },
} as const;

export const defaultSiteBaseUrls: Record<CompatSiteId, string> = { siteA: "https://aitreez.com", siteB: "https://site-b.aitreez.com" };

export function resolveCompatBaseUrl(auth: CompatAuthContext, env: Record<string, string | undefined> = process.env): URL {
  const siteId = auth.mode === "site" ? auth.siteId ?? "siteA" : undefined;
  const value = auth.mode === "custom" ? auth.baseUrl : auth.origin ?? (siteId === "siteA" ? env.CODA_SITE_A_ORIGIN : env.CODA_SITE_B_ORIGIN) ?? defaultSiteBaseUrls[siteId!];
  let url: URL;
  try { url = new URL(value); } catch { throw new Error("站点媒体 Origin 无效"); }
  if (auth.mode === "custom") {
    if ((url.protocol !== "https:" && url.protocol !== "http:") || url.username || url.password || url.search || url.hash) {
      throw new Error("自定义媒体供应商地址无效");
    }
    const cleanPath = url.pathname.replace(/\/+$/, "").replace(/\/v1$/, "");
    url.pathname = cleanPath ? `${cleanPath}/` : "/";
    return url;
  }
  if ((url.protocol !== "https:" && !(url.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname))) || url.username || url.password || url.search || url.hash || url.pathname !== "/") {
    throw new Error("站点媒体 Origin 无效");
  }
  return url;
}

export const officialEndpointRegistry: Record<MediaVendorFamily, readonly OfficialEndpointSpec[]> = {
  seedance: [
    { id: "seedanceArkOfficial", vendor: "seedance", mediaType: "video", style: "official", label: "Seedance Ark", submitMethod: "POST", submitPath: "/api/v3/contents/generations/tasks", statusMethod: "GET", statusPath: "/api/v3/contents/generations/tasks/:taskId", cancelMethod: "DELETE", cancelPath: "/api/v3/contents/generations/tasks/:taskId" },
    { id: "seedanceNewApiArk", vendor: "seedance", mediaType: "video", style: "official", label: "Seedance New API Ark", submitMethod: "POST", submitPath: "/volcengine/api/v3/contents/generations/tasks", statusMethod: "GET", statusPath: "/volcengine/api/v3/contents/generations/tasks/:taskId", cancelMethod: "DELETE", cancelPath: "/volcengine/api/v3/contents/generations/tasks/:taskId" },
    { id: "seedanceVideoUnified", vendor: "seedance", mediaType: "video", style: "unified", label: "Seedance Videos", submitMethod: "POST", submitPath: "/v1/videos", statusMethod: "GET", statusPath: "/v1/videos/:taskId", artifactsMethod: "GET", artifactsPath: "/v1/tasks/:taskId/artifacts" },
    { id: "seedanceVideoGenerations", vendor: "seedance", mediaType: "video", style: "unified", label: "Seedance Video Generations", submitMethod: "POST", submitPath: "/v1/video/generations", statusMethod: "GET", statusPath: "/v1/video/generations/:taskId", artifactsMethod: "GET", artifactsPath: "/v1/tasks/:taskId/artifacts" },
  ],
  hailuo: [
    { id: "hailuoOfficial", vendor: "hailuo", mediaType: "video", style: "official", label: "Hailuo", submitMethod: "POST", submitPath: "/v1/video_generation", statusMethod: "GET", statusPath: "/v1/query/video_generation?task_id=:taskId", fileRetrievePath: "/v1/files/retrieve?file_id=:fileId" },
    { id: "hailuoVideoUnified", vendor: "hailuo", mediaType: "video", style: "unified", label: "Hailuo Videos", submitMethod: "POST", submitPath: "/v1/videos", statusMethod: "GET", statusPath: "/v1/videos/:taskId", artifactsMethod: "GET", artifactsPath: "/v1/tasks/:taskId/artifacts" },
    { id: "hailuoVideoGenerations", vendor: "hailuo", mediaType: "video", style: "unified", label: "Hailuo Video Generations", submitMethod: "POST", submitPath: "/v1/video/generations", statusMethod: "GET", statusPath: "/v1/video/generations/:taskId", artifactsMethod: "GET", artifactsPath: "/v1/tasks/:taskId/artifacts" },
  ],
  suno: [
    { id: "sunoOfficialMusic", vendor: "suno", mediaType: "audio", style: "official", label: "Suno Music", submitMethod: "POST", submitPath: "/suno/submit/music", statusMethod: "GET", statusPath: "/suno/fetch/:taskId" },
    { id: "sunoOfficialLyrics", vendor: "suno", mediaType: "audio", style: "official", label: "Suno Lyrics", submitMethod: "POST", submitPath: "/suno/submit/lyrics", statusMethod: "GET", statusPath: "/suno/fetch/:taskId" },
    { id: "sunoOfficialConcat", vendor: "suno", mediaType: "audio", style: "official", label: "Suno Concat", submitMethod: "POST", submitPath: "/suno/submit/concat", statusMethod: "GET", statusPath: "/suno/fetch/:taskId" },
    { id: "sunoMusicUnified", vendor: "suno", mediaType: "audio", style: "unified", label: "Suno Music Tasks", submitMethod: "POST", submitPath: "/music/v1/tasks", statusMethod: "GET", statusPath: "/music/v1/tasks/:taskId", artifactsMethod: "GET", artifactsPath: "/music/v1/tasks/:taskId/artifacts" },
  ],
  minimaxMusic: [
    { id: "minimaxMusicOfficial", vendor: "minimaxMusic", mediaType: "audio", style: "official", label: "MiniMax Music", submitMethod: "POST", submitPath: "/v1/music_generation", statusMethod: "GET", statusPath: "/v1/query/music_generation?task_id=:taskId" },
    { id: "minimaxMusicUploadOfficial", vendor: "minimaxMusic", mediaType: "audio", style: "official", label: "MiniMax Music Upload", submitMethod: "POST", submitPath: "/v1/music_upload" },
    { id: "minimaxMusicUnified", vendor: "minimaxMusic", mediaType: "audio", style: "unified", label: "MiniMax Music Tasks", submitMethod: "POST", submitPath: "/music/v1/tasks", statusMethod: "GET", statusPath: "/music/v1/tasks/:taskId", artifactsMethod: "GET", artifactsPath: "/music/v1/tasks/:taskId/artifacts" },
  ],
  lyria: [
    { id: "lyriaVertexPredict", vendor: "lyria", mediaType: "audio", style: "official", label: "Lyria Vertex Predict", submitMethod: "POST", submitPath: "/v1/publishers/google/models/:model:predict", statusMethod: "GET", statusPath: "/v1/:operationName" },
    { id: "lyriaGeminiPredict", vendor: "lyria", mediaType: "audio", style: "official", label: "Lyria Gemini Predict", submitMethod: "POST", submitPath: "/v1beta/models/:model:predict", statusMethod: "GET", statusPath: "/v1beta/:operationName" },
    { id: "lyriaGeminiGenerateContent", vendor: "lyria", mediaType: "audio", style: "official", label: "Lyria Gemini Generate Content", submitMethod: "POST", submitPath: "/v1beta/models/:model:generateContent" },
    { id: "lyriaMusicUnified", vendor: "lyria", mediaType: "audio", style: "unified", label: "Lyria Music Tasks", submitMethod: "POST", submitPath: "/music/v1/tasks", statusMethod: "GET", statusPath: "/music/v1/tasks/:taskId", artifactsMethod: "GET", artifactsPath: "/music/v1/tasks/:taskId/artifacts" },
  ],
  seedAudio: [
    { id: "seedAudioOfficial", vendor: "seedAudio", mediaType: "audio", style: "official", label: "Seed Audio", submitMethod: "POST", submitPath: "/v1/tts/create", statusMethod: "POST", statusPath: "/v1/tts/getAudioStatus" },
  ],
  openaiSpeech: [
    { id: "openaiSpeechOfficial", vendor: "openaiSpeech", mediaType: "audio", style: "official", label: "OpenAI Speech", submitMethod: "POST", submitPath: "/v1/audio/speech" },
  ],
  openaiImages: [
    { id: "openaiImagesOfficial", vendor: "openaiImages", mediaType: "image", style: "official", label: "OpenAI Images", submitMethod: "POST", submitPath: "/v1/images/generations" },
    { id: "openaiImagesEditsOfficial", vendor: "openaiImages", mediaType: "image", style: "official", label: "OpenAI Image Edits", submitMethod: "POST", submitPath: "/v1/images/edits" },
  ],
};

export function resolveModelVendor(modelId: string, type: "image" | "video" | "audio", protocol?: string, explicitVendor?: MediaVendorFamily): MediaVendorFamily {
  if (explicitVendor) return explicitVendor;
  if (type === "image") return "openaiImages";
  const name = modelId.toLowerCase();
  if (type === "video") return name.includes("seedance") ? "seedance" : "hailuo";
  if (name.includes("seed-audio") || name.includes("seedaudio")) return "seedAudio";
  if (name.includes("lyria")) return "lyria";
  if (["music3", "minimax", "music-01", "music-2.0", "music-v3"].some(part => name.includes(part))) return "minimaxMusic";
  if (protocol === "newApiMusicAsync" || ["suno", "chirp", "music-"].some(part => name.includes(part))) return "suno";
  return "openaiSpeech";
}

type VideoPreset = {
  label: string;
  vendor?: MediaVendorFamily;
  endpointStyle?: EndpointStyle;
  modes?: unknown;
  durationResolutionMap?: { duration: number[]; resolution: string[]; modes?: string[] }[];
  audio?: boolean | "optional";
};

const compatVideoPresets: Record<string, VideoPreset> = {
  "MiniMax-H3-768P": { label: "MiniMax-H3-768P", vendor: "hailuo", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional"], durationResolutionMap: [{ duration: [5, 10], resolution: ["768p"] }] },
  "MiniMax-H3-2K": { label: "MiniMax-H3-2K", vendor: "hailuo", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional"], durationResolutionMap: [{ duration: [5, 10], resolution: ["2K"] }] },
  "MiniMax-H3": { label: "MiniMax-H3", vendor: "hailuo", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional"], durationResolutionMap: [{ duration: [5, 10], resolution: ["768p", "2K"] }] },
  "seedance-2-0-pro-fast": { label: "Seedance 2.0 Pro Fast", vendor: "seedance", endpointStyle: "auto", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional", ["imageReference:9", "videoReference:3", "audioReference:3"]], durationResolutionMap: [{ duration: [5, 10], resolution: ["1080p"] }], audio: "optional" },
  "minimax-hailuo-video": { label: "海螺 Hailuo 视频", vendor: "hailuo", endpointStyle: "auto", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional"], durationResolutionMap: [{ duration: [6, 10], resolution: ["768p", "1080p"] }], audio: true },
};

const compatAudioLabels: Record<string, string> = {
  "music-v6-generate": "Suno V6",
  "music-v6mini-generate": "Suno V6 Mini",
  "music-v6wild-generate": "Suno V6 Wild",
  "music-v6-generate-3": "Suno V6 (SunoAPI)",
  "music-music3": "MiniMax Music 3",
  "music-music3-generate": "MiniMax Music 3 (歌曲)",
  "music-music3-instrumental": "MiniMax Music 3 (纯音乐)",
  "music-minimax": "MiniMax Music",
  "music-minimax-generate": "MiniMax Music (歌曲)",
  "music-minimax-instrumental": "MiniMax Music (纯音乐)",
  "music-lyria3pro-generate": "Lyria 3 Pro",
  "music-lyria3pro-generate-2": "Lyria 3 Pro",
  "music-lyria35-generate": "Lyria 3.5",
  "music-lyria35-generate-2": "Lyria 3.5",
};

// 向量（embedding）模型按名称识别：不进聊天模型列表，只供记忆检索选用；重排模型（rerank）不算。
// ACT: 上游 NewAPI 目录不区分向量模型，按名称判断；以后上游给出类型时改用上游字段。
export function isEmbeddingModelId(modelId: string) {
  const id = modelId.trim().toLowerCase();
  return !id.includes("rerank") && (/embed/.test(id) || /(^|[/_-])(bge|gte|e5)-/.test(id) || id.startsWith("voyage-"));
}

export function resolveUpstreamCompatModel(modelId: string, metadata?: { category?: string; group?: string; groups?: readonly string[]; vendor?: string }): UpstreamCompatCatalogEntry {
  const id = modelId.trim();
  const lower = id.toLowerCase();
  const category = [metadata?.category, metadata?.group, ...(metadata?.groups ?? [])].filter(Boolean).join(" ").toLowerCase();
  // 计费分组可能同时包含图片、视频与音乐，明确的图片模型名称优先于分组名称。
  const imageModel = ["image", "imagine", "banana", "dall", "flux", "ideogram", "recraft", "midjourney", "seedream", "imagen", "stable-diffusion"].some(part => lower.includes(part));
  const videoPreset = compatVideoPresets[id] ?? findVideoChannelAdapter(id)?.models[id];
  if (videoPreset) return { id, type: "video", protocol: "newApiVideoAsync", ...videoPreset };
  if (lower.includes("seed-audio") || lower.includes("seedaudio")) {
    return { id, label: id === "seed-audio-1.0" ? "Seed Audio 1.0" : id, type: "audio", protocol: "openaiSpeech", vendor: "seedAudio", sampleRates: [8000, 16000, 22050, 24000, 32000, 44100, 48000] };
  }
  if (lower.startsWith("music-") || ["suno", "chirp", "lyria"].some(part => lower.includes(part)) || (!imageModel && category.includes("音乐"))) {
    const vendor = resolveModelVendor(id, "audio", "newApiMusicAsync");
    return { id, label: compatAudioLabels[id] ?? id, type: "audio", protocol: "newApiMusicAsync", vendor };
  }
  if (["tts", "speech", "audio", "whisper", "voice"].some(part => lower.includes(part)) || (!imageModel && (category.includes("语音") || category.includes("音频")))) {
    const vendor = resolveModelVendor(id, "audio", "openaiSpeech");
    return { id, label: id, type: "audio", protocol: "openaiSpeech", vendor };
  }
  if (["seedance", "hailuo", "minimax-h3", "video", "sora", "kling", "veo", "wan", "runway", "pika"].some(part => lower.includes(part)) || (!imageModel && category.includes("视频"))) {
    const vendor = resolveModelVendor(id, "video", "newApiVideoAsync");
    return {
      id, label: id, type: "video", protocol: "newApiVideoAsync", vendor, endpointStyle: "auto",
      modes: vendor === "seedance"
        ? ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional", ["imageReference:9", "videoReference:3", "audioReference:3"]]
        : ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional"],
      durationResolutionMap: [{ duration: [5, 10], resolution: ["768p", "1080p", "2K"] }],
      ...(vendor === "seedance" ? { audio: "optional" as const } : {}),
    };
  }
  if (imageModel || category.includes("图片") || category.includes("图像") || category.includes("绘图") || category.includes("生图")) {
    return {
      id, label: id, type: "image", protocol: "openaiImages", vendor: "openaiImages",
      modes: ["text", "singleImage", "multiReference"],
      imageSizes: ["1024x1024", "1536x1024", "1024x1536"],
      imageRatios: ["1:1", "3:2", "2:3"],
    };
  }
  return { id, label: id, type: "text", protocol: "openaiChatCompletions", streaming: true, toolCalls: true, maxOutputTokens: 32768 };
}

export function getOfficialEndpoints(vendor: MediaVendorFamily, style: EndpointStyle = "auto"): readonly OfficialEndpointSpec[] {
  const endpoints = officialEndpointRegistry[vendor];
  return style === "auto" ? endpoints : endpoints.filter(endpoint => endpoint.style === style);
}

export const taskIdSchema = z.string().min(1).max(256).refine(value => value === value.trim() && !/[\u0000-\u001f\u007f]/.test(value));

export function invalid(message: string, status = 400): never {
  throw Object.assign(new Error(message), { status });
}

export function malformed(message = "站点媒体服务响应无效"): never {
  return invalid(message, 502);
}

export function failure(message: string, status: number, extra?: Record<string, unknown>): Error & { status: number } {
  return Object.assign(new Error(message), { status, ...extra });
}

export function safeReason(value: string, apiKey?: string): string {
  return (apiKey ? value.replaceAll(apiKey, "") : value).replace(/[\u0000-\u001f\u007f-\u009f]/g, " ")
    .replace(/\bsk-[A-Za-z0-9_-]+\b/g, "").replace(/Bearer\s+\S+/gi, "")
    .replace(/https?:\/\/\S+/gi, "").replace(/\b[A-Za-z0-9]{32,}\b/g, "").trim().slice(0, 200);
}

export function resultUrl(value: unknown): string {
  if (typeof value !== "string") malformed("生成结果缺少下载地址");
  try {
    const url = new URL(value);
    if (!["https:", "http:"].includes(url.protocol) || url.username || url.password) malformed("生成结果下载地址无效");
    return url.href;
  } catch (error) {
    if ((error as { status?: number }).status) throw error;
    return malformed("生成结果下载地址无效");
  }
}

/** 通用视频素材 content 项：首帧、尾帧、参考图、参考视频与参考音频按角色排列。 */
export function videoContentItems(request: VideoRequest) {
  return [
    ...(request.firstFrame ? [{ type: "image_url", image_url: { url: mediaInputToDataOrUrl(request.firstFrame, "image") }, role: "first_frame" }] : []),
    ...(request.lastFrame ? [{ type: "image_url", image_url: { url: mediaInputToDataOrUrl(request.lastFrame, "image") }, role: "last_frame" }] : []),
    ...(request.images ?? []).map(image => ({ type: "image_url", image_url: { url: mediaInputToDataOrUrl(image, "image") }, role: "reference_image" })),
    ...(request.videos ?? []).map(video => ({ type: "video_url", video_url: { url: mediaInputToDataOrUrl(video, "video") }, role: "reference_video" })),
    ...(request.audios ?? []).map(audio => ({ type: "audio_url", audio_url: { url: mediaInputToDataOrUrl(audio, "audio") }, role: "reference_audio" })),
  ];
}

export function mediaInputToDataOrUrl(input: MediaInput, expectedType: "image" | "audio" | "video"): string {
  if (input.type === "url") {
    let url: URL;
    try { url = new URL(input.url); } catch { return invalid("参考素材地址无效"); }
    if (!["http:", "https:"].includes(url.protocol) || url.username || url.password) invalid("参考素材地址无效");
    return url.href;
  }
  if (!input.mimeType.startsWith(`${expectedType}/`)) invalid("参考素材类型无效");
  const data = input.type === "binary" ? Buffer.from(input.data).toString("base64") : input.data;
  return expectedType === "image" && data.startsWith("data:") ? data : `data:${input.mimeType};base64,${data}`;
}

function escapeMultipartToken(value: string): string {
  return value.replace(/[\r\n"]/g, "");
}

export function isCompatMultipartBody(value: unknown): value is CompatMultipartBody {
  return Boolean(
    value &&
    typeof value === "object" &&
    (value as CompatMultipartBody).kind === "multipart" &&
    typeof (value as CompatMultipartBody).contentType === "string" &&
    (value as CompatMultipartBody).bytes instanceof Uint8Array,
  );
}

export function encodeCompatMultipart(
  fields: readonly [string, string][],
  files: readonly { name: string; filename: string; contentType: string; bytes: Uint8Array }[],
): CompatMultipartBody {
  const boundary = `----codaFormBoundary${randomUUID().replaceAll("-", "")}`;
  const chunks: Buffer[] = [];
  for (const [name, value] of fields) {
    chunks.push(Buffer.from(
      `--${boundary}\r\nContent-Disposition: form-data; name="${escapeMultipartToken(name)}"\r\n\r\n${value}\r\n`,
      "utf8",
    ));
  }
  for (const file of files) {
    chunks.push(
      Buffer.from(
        `--${boundary}\r\nContent-Disposition: form-data; name="${escapeMultipartToken(file.name)}"; filename="${escapeMultipartToken(file.filename)}"\r\nContent-Type: ${escapeMultipartToken(file.contentType)}\r\n\r\n`,
        "utf8",
      ),
      Buffer.from(file.bytes.buffer, file.bytes.byteOffset, file.bytes.byteLength),
      Buffer.from("\r\n", "utf8"),
    );
  }
  chunks.push(Buffer.from(`--${boundary}--\r\n`, "utf8"));
  return {
    kind: "multipart",
    contentType: `multipart/form-data; boundary=${boundary}`,
    bytes: Buffer.concat(chunks),
  };
}
