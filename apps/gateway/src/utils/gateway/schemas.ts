import { createHash } from "node:crypto";
import { z } from "zod";
import type { TenantId } from "@coda/identity/oidc";
import { maxMediaSize } from "@coda/media/assets";
import { musicInputForModelSchema, musicInputSchema, musicModelCapabilitiesSchema, musicOperations } from "@coda/music";
import type { MusicModelCapabilities, MusicOperation } from "@coda/music";
import { isValidDurationSeconds, isValidTokenCount, type RequestedMedia } from "@coda/billing";

export type ChannelRecord = {
  id: string;
  name: string;
  baseUrl: string;
  sealedApiKey: string | null;
  models: string[];
  weight: number;
  priority: number;
  downloadOrigins: string[];
  enabled: boolean;
};

export type SealedGatewayTask = {
  channelId: string | null;
  upstreamTaskId?: string;
  upstreamOrigin: string;
  upstreamSubmitPath?: string;
  tenant: TenantId;
  modelId: string;
  mediaType: "video" | "audio" | "music";
  musicAction?: string;
  downloadOrigins: string[];
  submitRequestId?: string;
  upstreamSubject?: string;
  channelApiKey?: string;
  queryCredentials?: {
    accessToken: string;
    expiresAt?: number;
  };
};

export const maxSafeInt32 = 2_147_483_647;
export const maxImageResponseBytes = Math.ceil(maxMediaSize / 3) * 4 + 2 * 1024 * 1024;

export const forbiddenMultipliersShape = {
  best_of: z.undefined().optional(),
  sample_count: z.undefined().optional(),
  num_outputs: z.undefined().optional(),
  num_images: z.undefined().optional(),
  samples: z.undefined().optional(),
  candidate_count: z.undefined().optional(),
  batch_size: z.undefined().optional(),
  count: z.undefined().optional(),
};

export const unpricedOptionShape = {
  service_tier: z.undefined({ error: "service_tier 会产生未计价费用，网关不支持" }).optional(),
  extra_body: z.undefined({ error: "extra_body 不受网关支持" }).optional(),
};

export const unpricedChatOptionShape = {
  ...unpricedOptionShape,
  modalities: z.undefined({ error: "modalities 会产生未计价费用，网关不支持" }).optional(),
  audio: z.undefined({ error: "audio 输出会产生未计价费用，网关不支持" }).optional(),
  web_search_options: z.undefined({ error: "web_search_options 会产生未计价费用，网关不支持" }).optional(),
  prediction: z.undefined({ error: "prediction 不受网关支持" }).optional(),
};

export const chatForwardKeys = new Set([
  "messages", "temperature", "top_p", "stop", "presence_penalty", "frequency_penalty", "logit_bias", "logprobs",
  "top_logprobs", "seed", "user", "tools", "tool_choice", "parallel_tool_calls", "functions", "function_call",
  "response_format", "reasoning_effort",
]);

export const forbiddenMetadataKeys = new Set([
  "duration",
  "seconds",
  "n",
  "best_of",
  "sample_count",
  "num_outputs",
  "num_images",
  "samples",
  "candidate_count",
  "batch_size",
  "count",
]);

export function hasForbiddenMetadata(metadata: unknown): boolean {
  if (!metadata || typeof metadata !== "object" || Array.isArray(metadata)) return false;
  for (const key of Object.keys(metadata as Record<string, unknown>)) {
    if (forbiddenMetadataKeys.has(key) && (metadata as Record<string, unknown>)[key] !== undefined) {
      return true;
    }
  }
  return false;
}

export const chatCompletionBodySchema = z.object({
  model: z.string().trim().min(1).max(256),
  messages: z.array(z.unknown()).min(1).max(4000),
  n: z.literal(1).optional(),
  max_tokens: z.number().int().positive().max(maxSafeInt32).optional(),
  max_completion_tokens: z.number().int().positive().max(maxSafeInt32).optional(),
  stream: z.boolean().optional(),
  request_id: z.string().optional(),
  requestId: z.string().optional(),
  ...forbiddenMultipliersShape,
  ...unpricedChatOptionShape,
}).passthrough().refine(
  data => !(data.max_tokens !== undefined && data.max_completion_tokens !== undefined),
  { message: "不能同时提供 max_tokens 和 max_completion_tokens" },
);

// 向量：只收文本输入与 float 编码；未计价的参数一律拒绝，不透传给上游。
export const embeddingLimits = { inputs: 256, inputChars: 32000, totalChars: 400000, dimensions: 8192 };
export const embeddingsBodySchema = z.strictObject({
  model: z.string().trim().min(1).max(256),
  input: z.union([
    z.string().min(1).max(embeddingLimits.inputChars),
    z.array(z.string().min(1).max(embeddingLimits.inputChars)).min(1).max(embeddingLimits.inputs),
  ]),
  encoding_format: z.literal("float").optional(),
  dimensions: z.number().int().positive().max(embeddingLimits.dimensions).optional(),
  request_id: z.string().optional(),
  requestId: z.string().optional(),
}).refine(
  data => (typeof data.input === "string" ? data.input.length : data.input.reduce((total, text) => total + text.length, 0)) <= embeddingLimits.totalChars,
  { message: `单次向量请求的输入合计不能超过 ${embeddingLimits.totalChars} 个字符` },
);

export function hasConflictingNestedImageSpecs(
  nested: unknown,
  rootSize: string | undefined,
  rootQuality: string | undefined,
): boolean {
  if (nested === undefined) return false;
  if (!nested || typeof nested !== "object" || Array.isArray(nested)) return true;
  const rec = nested as Record<string, unknown>;
  if (rec.size !== undefined) {
    if (typeof rec.size !== "string" || !rec.size.trim() || rec.size.trim().length > 64) return true;
    if (rootSize === undefined || rec.size.trim() !== rootSize) return true;
  }
  if (rec.quality !== undefined) {
    if (typeof rec.quality !== "string" || !rec.quality.trim() || rec.quality.trim().length > 64) return true;
    if (rootQuality === undefined || rec.quality.trim() !== rootQuality) return true;
  }
  return false;
}

export const imageGenerationBodySchema = z.object({
  model: z.string().trim().min(1).max(256),
  prompt: z.string().trim().min(1),
  n: z.number().int().min(1).max(10).default(1),
  size: z.string().trim().min(1).max(64).optional(),
  quality: z.string().trim().min(1).max(64).optional(),
  response_format: z.enum(["b64_json", "url"]).optional(),
  request_id: z.string().optional(),
  requestId: z.string().optional(),
  ...forbiddenMultipliersShape,
  ...unpricedOptionShape,
}).passthrough().refine(
  data => !hasForbiddenMetadata(data.metadata) && !hasForbiddenMetadata(data.options),
  { message: "metadata 和 options 中不能包含计费控制参数" },
).refine(
  data =>
    !hasConflictingNestedImageSpecs((data as Record<string, unknown>).metadata, data.size, data.quality) &&
    !hasConflictingNestedImageSpecs((data as Record<string, unknown>).options, data.size, data.quality),
  { message: "请求中包含不一致或非法的图片规格参数" },
);

export const audioSpeechBodySchema = z.object({
  model: z.string().trim().min(1).max(256),
  input: z.string().trim().min(1),
  n: z.literal(1).optional(),
  duration: z.number().finite().gt(0).lte(3600).optional(),
  request_id: z.string().optional(),
  requestId: z.string().optional(),
  ...forbiddenMultipliersShape,
  ...unpricedOptionShape,
}).passthrough();

export const seedAudioCreateBodySchema = z.object({
  model: z.string().trim().min(1).max(256),
  text: z.string().trim().min(1),
  format: z.enum(["mp3", "opus", "ogg_opus", "aac", "flac", "wav", "pcm"]).optional(),
  voice: z.string().trim().min(1).max(256).optional(),
  duration: z.number().finite().gt(0).lte(3600).optional(),
  sampleRate: z.number().int().positive().max(192000).optional(),
  speechRate: z.number().int().min(-100).max(200).optional(),
  loudnessRate: z.number().int().min(-100).max(200).optional(),
  pitchRate: z.number().finite().min(-12).max(12).optional(),
  image_url: z.string().trim().min(1).optional(),
  audio_url: z.string().trim().min(1).optional(),
  references: z.array(z.object({
    image_url: z.string().trim().min(1).optional(),
    audio_url: z.string().trim().min(1).optional(),
  }).strict()).max(10).optional(),
  request_id: z.string().optional(),
  requestId: z.string().optional(),
  ...forbiddenMultipliersShape,
}).strict();

export const seedAudioStatusBodySchema = z.object({
  taskICode: z.string().trim().min(1).max(128),
}).passthrough();

export const musicOpEnum = z.enum(musicOperations.map(item => item.op) as [string, ...string[]]);

export const musicTaskBodySchema = z.object({
  model: z.string().trim().min(1).max(256),
  action: musicOpEnum.optional(),
  params: z.record(z.string(), z.unknown()).optional(),
  prompt: z.string().optional(),
  source_upload: z.unknown().optional(),
  source_uploads: z.unknown().optional(),
  source_artifact: z.unknown().optional(),
  source_artifacts: z.unknown().optional(),
  request_id: z.string().optional(),
  requestId: z.string().optional(),
  ...forbiddenMultipliersShape,
}).strict().refine(
  data =>
    data.source_upload === undefined &&
    data.source_uploads === undefined &&
    data.source_artifact === undefined &&
    data.source_artifacts === undefined,
  { message: "当前网关音乐接口暂不支持上传音频或历史作品引用" },
);

export const musicTaskUpstreamResultSchema = z.object({
  text: z.string().nullish(),
  lyrics: z.array(z.object({
    title: z.string().nullish(),
    text: z.string().nullish(),
  })).optional(),
  clips: z.array(z.object({
    index: z.number().int().nonnegative().safe(),
    audio_artifact: z.string().nullish(),
    image_artifact: z.string().nullish(),
    title: z.string().nullish(),
    lyrics: z.string().nullish(),
    tags: z.string().nullish(),
    duration: z.number().finite().nonnegative().nullish(),
  })).optional(),
  files: z.array(z.object({
    artifact: z.string().trim().min(1),
    type: z.string().nullish(),
    label: z.string().nullish(),
  })).optional(),
  metadata: z.object({
    title: z.string().nullish(),
  }).optional(),
});

// 读取上游 usage 中的缓存分项（与上游 dto.Usage 同名字段）；缺失或无效按 0，缓存写入取各别名的最大值。
export function readCacheUsage(rawUsage: unknown): { cachedTokens?: number; cacheCreationTokens?: number; cacheCreation1hTokens?: number } {
  if (!rawUsage || typeof rawUsage !== "object") return {};
  const usage = rawUsage as Record<string, unknown>;
  const details = (usage.prompt_tokens_details && typeof usage.prompt_tokens_details === "object" ? usage.prompt_tokens_details : {}) as Record<string, unknown>;
  const count = (value: unknown) => (isValidTokenCount(value) ? value : 0);
  const cachedTokens = Math.max(count(details.cached_tokens), count(usage.prompt_cache_hit_tokens));
  const cacheCreationTokens = Math.max(
    count(details.cached_creation_tokens), count(details.cache_write_tokens), count(details.cache_creation_tokens), count(details.cache_creation_input_tokens),
  );
  const cacheCreation1hTokens = count(usage.claude_cache_creation_1_h_tokens);
  return {
    ...(cachedTokens > 0 ? { cachedTokens } : {}),
    ...(cacheCreationTokens > 0 ? { cacheCreationTokens } : {}),
    ...(cacheCreation1hTokens > 0 ? { cacheCreation1hTokens } : {}),
  };
}

export function mapMusicArtifactKey(usageId: string, upstreamArtifactKey: string): string {
  return createHash("sha256").update(`${usageId}:${upstreamArtifactKey}`, "utf8").digest("hex");
}

export const varietyNumberByLabel: Record<string, 0 | 1 | 2 | 3 | 4> = {
  off: 0,
  low: 1,
  normal: 2,
  high: 3,
  max: 4,
};

export function validateMusicBodyAgainstCapabilities(body: z.infer<typeof musicTaskBodySchema>, rawCapability?: unknown): MusicOperation {
  let cap: MusicModelCapabilities | undefined;
  if (rawCapability !== undefined) {
    const parsedCap = musicModelCapabilitiesSchema.safeParse(rawCapability);
    if (!parsedCap.success) {
      throw Object.assign(new Error("当前音乐模型能力配置无效"), {
        status: 403,
        code: "model_not_available",
        upstreamNotAccepted: true,
      });
    }
    cap = parsedCap.data as MusicModelCapabilities;
  }
  const rawParams = body.params ?? {};
  const effectiveAction = (body.action ?? "generate") as MusicOperation;
  const allowedParamKeys = new Set([
    "version",
    "route_preference",
    "custom_mode",
    "variety",
    "title",
    "style",
    "tags",
    "lyrics",
    "full_lyrics",
    "instrumental",
    "negative_tags",
    "vocal_gender",
    "style_weight",
    "weirdness_constraint",
    "audio_weight",
    "duration",
    "continue_at",
    "start_s",
    "end_s",
    "stem_name",
    "sound_loop",
    "sound_tempo",
    "sound_key",
    "grab_lyrics",
    "background_music",
  ]);
  for (const key of Object.keys(rawParams)) {
    if (!allowedParamKeys.has(key)) {
      throw Object.assign(new Error(`不支持的音乐参数 ${key}`), {
        status: 400,
        code: "invalid_request",
        upstreamNotAccepted: true,
      });
    }
  }
  if (rawParams.route_preference !== undefined) {
    if (typeof rawParams.route_preference !== "string" || !rawParams.route_preference.trim() || rawParams.route_preference.length > 64 || (cap && rawParams.route_preference !== cap.routePreference)) {
      throw Object.assign(new Error("音乐路由偏好参数无效"), {
        status: 400,
        code: "invalid_request",
        upstreamNotAccepted: true,
      });
    }
  }
  let variantId: string | undefined;
  if (rawParams.version !== undefined) {
    if (typeof rawParams.version !== "string" || !rawParams.version.trim() || rawParams.version.length > 64) {
      throw Object.assign(new Error("音乐版本参数无效"), {
        status: 400,
        code: "invalid_request",
        upstreamNotAccepted: true,
      });
    }
    if (cap?.variants?.length) {
      const matched = cap.variants.find(item => item.version === rawParams.version);
      if (!matched) {
        throw Object.assign(new Error("所选模型版本档位无效"), {
          status: 400,
          code: "invalid_request",
          upstreamNotAccepted: true,
        });
      }
      variantId = matched.id;
    } else if (cap && rawParams.version !== cap.version) {
      throw Object.assign(new Error("所选模型版本与模型能力不匹配"), {
        status: 400,
        code: "invalid_request",
        upstreamNotAccepted: true,
      });
    }
  }
  let mappedVariety: unknown = rawParams.variety;
  if (typeof rawParams.variety === "string" && Object.hasOwn(varietyNumberByLabel, rawParams.variety)) {
    mappedVariety = varietyNumberByLabel[rawParams.variety];
  }
  if (rawParams.custom_mode !== undefined && typeof rawParams.custom_mode !== "boolean") {
    throw Object.assign(new Error("custom_mode 参数必须为布尔值"), {
      status: 400,
      code: "invalid_request",
      upstreamNotAccepted: true,
    });
  }
  if (effectiveAction !== "speech" && rawParams.tags !== undefined) {
    throw Object.assign(new Error("非语音音乐操作不支持 tags 参数"), {
      status: 400,
      code: "invalid_request",
      upstreamNotAccepted: true,
    });
  }
  if (effectiveAction === "speech" && rawParams.tags !== undefined && rawParams.style !== undefined && rawParams.tags !== rawParams.style) {
    throw Object.assign(new Error("tags 与 style 参数不能同时指定不同值"), {
      status: 400,
      code: "invalid_request",
      upstreamNotAccepted: true,
    });
  }
  const styleVal = effectiveAction === "speech"
    ? (rawParams.tags !== undefined ? rawParams.tags : rawParams.style)
    : rawParams.style;
  const reconstructed: Record<string, unknown> = {
    op: effectiveAction,
    modelId: body.model,
    ...(variantId !== undefined ? { variantId } : {}),
    ...(rawParams.custom_mode !== undefined
      ? { mode: rawParams.custom_mode ? "custom" : "simple" }
      : effectiveAction === "generate"
        ? { mode: body.prompt !== undefined ? "simple" : "custom" }
        : {}),
    ...(body.prompt !== undefined ? { prompt: body.prompt } : {}),
    ...(rawParams.title !== undefined ? { title: rawParams.title } : {}),
    ...(styleVal !== undefined ? { style: styleVal } : {}),
    ...(rawParams.lyrics !== undefined ? { lyrics: rawParams.lyrics } : {}),
    ...(rawParams.full_lyrics !== undefined ? { fullLyrics: rawParams.full_lyrics } : {}),
    ...(rawParams.instrumental !== undefined ? { instrumental: rawParams.instrumental } : {}),
    ...(rawParams.negative_tags !== undefined ? { negativeTags: rawParams.negative_tags } : {}),
    ...(rawParams.vocal_gender !== undefined ? { vocalGender: rawParams.vocal_gender } : {}),
    ...(rawParams.style_weight !== undefined ? { styleWeight: rawParams.style_weight } : {}),
    ...(rawParams.weirdness_constraint !== undefined ? { weirdnessConstraint: rawParams.weirdness_constraint } : {}),
    ...(rawParams.audio_weight !== undefined ? { audioWeight: rawParams.audio_weight } : {}),
    ...(rawParams.duration !== undefined ? { duration: rawParams.duration } : {}),
    ...(mappedVariety !== undefined ? { variety: mappedVariety } : {}),
    ...(rawParams.continue_at !== undefined ? { continueAt: rawParams.continue_at } : {}),
    ...(rawParams.start_s !== undefined ? { infillStartS: rawParams.start_s } : {}),
    ...(rawParams.end_s !== undefined ? { infillEndS: rawParams.end_s } : {}),
    ...(rawParams.stem_name !== undefined ? { stemName: rawParams.stem_name } : {}),
    ...(rawParams.sound_loop !== undefined ? { soundLoop: rawParams.sound_loop } : {}),
    ...(rawParams.sound_tempo !== undefined ? { soundTempo: rawParams.sound_tempo } : {}),
    ...(rawParams.sound_key !== undefined ? { soundKey: rawParams.sound_key } : {}),
    ...(rawParams.grab_lyrics !== undefined ? { grabLyrics: rawParams.grab_lyrics } : {}),
    ...(rawParams.background_music !== undefined ? { backgroundMusic: rawParams.background_music } : {}),
  };
  const check = (cap ? musicInputForModelSchema(cap) : musicInputSchema).safeParse(reconstructed);
  if (!check.success) {
    throw Object.assign(new Error(check.error.issues[0]?.message || "音乐请求协议参数无效"), {
      status: 400,
      code: "invalid_request",
      upstreamNotAccepted: true,
    });
  }
  return effectiveAction;
}

export function validateAsyncMediaResolution(rootResolution: string | undefined, metadata: unknown): boolean {
  if (!metadata || typeof metadata !== "object" || Array.isArray(metadata)) return true;
  const rec = metadata as Record<string, unknown>;
  if (rec.resolution === undefined) return true;
  if (typeof rec.resolution !== "string") return false;
  const trimmed = rec.resolution.trim();
  if (!trimmed || trimmed.length > 64) return false;
  if (rootResolution !== undefined && rootResolution !== trimmed) return false;
  return true;
}

export const asyncMediaBodySchema = z.object({
  model: z.string().trim().min(1).max(256).optional(),
  modelId: z.string().trim().min(1).max(256).optional(),
  n: z.literal(1).optional(),
  duration: z.number().finite().gt(0).lte(3600).optional(),
  seconds: z.union([
    z.number().finite().gt(0).lte(3600),
    z.string().trim().regex(/^(?:0|[1-9]\d*)(?:\.\d+)?$/).transform(Number).refine(v => Number.isFinite(v) && v > 0 && v <= 3600),
  ]).optional(),
  resolution: z.string().trim().min(1).max(64).optional(),
  metadata: z.unknown().optional(),
  request_id: z.string().optional(),
  requestId: z.string().optional(),
  ...forbiddenMultipliersShape,
}).passthrough().refine(
  data => Boolean(data.model || data.modelId),
  { message: "缺少 model 参数" },
).refine(
  data => !(data.model && data.modelId && data.model !== data.modelId),
  { message: "model 与 modelId 参数不一致" },
).refine(
  data => !(data.duration !== undefined && data.seconds !== undefined && Math.ceil(data.duration) !== Math.ceil(data.seconds)),
  { message: "duration 与 seconds 参数不一致" },
).refine(
  data => !hasForbiddenMetadata(data.metadata),
  { message: "metadata 中不能包含计费控制参数" },
).refine(
  data => validateAsyncMediaResolution(data.resolution, data.metadata),
  { message: "resolution 与 metadata.resolution 参数格式无效或不一致" },
);

export const requestedMediaFields = {
  image: ["image", "images", "input_reference", "reference_images", "image_urls", "first_frame", "first_frame_image", "last_frame", "last_frame_image", "end_image"],
  video: ["video", "videos", "video_url", "video_urls", "reference_videos"],
  audio: ["audio", "audios", "audio_urls", "reference_audios"],
} as const;

/** 从实际转发给上游的请求体提取分辨率与输入素材类型，写入预扣价格快照供审计（上游可能按参考视频等另行计价）。 */
export function requestedMediaOf(body: Record<string, unknown>, resolution?: string): RequestedMedia {
  const found = new Set<string>();
  for (const record of [body, body.metadata]) {
    if (!record || typeof record !== "object" || Array.isArray(record)) continue;
    const fields = record as Record<string, unknown>;
    for (const [kind, keys] of Object.entries(requestedMediaFields)) {
      if (keys.some(key => fields[key] !== undefined && fields[key] !== null && fields[key] !== "" && !(Array.isArray(fields[key]) && !(fields[key] as unknown[]).length))) found.add(kind);
    }
    if (Array.isArray(fields.content)) {
      for (const item of fields.content) {
        const type = item && typeof item === "object" ? (item as { type?: unknown }).type : undefined;
        if (type === "image_url" || type === "video_url" || type === "audio_url") found.add(type.slice(0, -4));
      }
    }
  }
  return { ...(resolution ? { resolution } : {}), inputMedia: (["image", "video", "audio"] as const).filter(kind => found.has(kind)) };
}

