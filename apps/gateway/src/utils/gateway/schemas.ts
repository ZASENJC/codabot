import { createHash } from "node:crypto";
import { z } from "zod";
import type { TenantId } from "@coda/identity/oidc";
import { maxMediaSize } from "@coda/media/assets";
import { matchStemName, musicInputForModelSchema, musicInputSchema, musicModelCapabilitiesSchema, musicOperations, musicProfiles, resolveDirectMusicUpload } from "@coda/music";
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
export const maxImageEditRequestBytes = 50 * 1024 * 1024;
export const maxImageEditFileBytes = 25 * 1024 * 1024;
export const maxImageEditFiles = 16;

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

export const responsesForwardKeys = new Set([
  "input", "instructions", "tools", "tool_choice", "parallel_tool_calls", "temperature", "top_p",
  "reasoning", "text", "truncation", "include", "prompt_cache_key", "user", "metadata",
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

export const responsesBodySchema = z.object({
  model: z.string().trim().min(1).max(256),
  input: z.union([
    z.string().min(1).max(4_000_000),
    z.array(z.unknown()).min(1).max(4000),
  ]),
  instructions: z.string().max(500_000).optional(),
  max_output_tokens: z.number().int().min(16).max(maxSafeInt32).optional(),
  stream: z.boolean().optional(),
  store: z.literal(false, { error: "网关仅支持无状态 store:false 请求" }).optional(),
  previous_response_id: z.undefined({ error: "网关不支持 previous_response_id 状态引用" }).optional(),
  conversation: z.undefined({ error: "网关不支持服务端会话存储" }).optional(),
  background: z.literal(false, { error: "网关不支持后台驻留生成" }).optional(),
  prompt: z.undefined({ error: "网关不支持托管提示词模板引用" }).optional(),
  include: z.array(z.literal("reasoning.encrypted_content")).max(4).optional(),
  metadata: z.unknown().optional(),
  request_id: z.string().optional(),
  requestId: z.string().optional(),
  ...forbiddenMultipliersShape,
  ...unpricedChatOptionShape,
}).passthrough().refine(
  data => !hasForbiddenMetadata(data.metadata),
  { message: "metadata 包含不允许的计费倍率字段" },
);

const inlineDataUriPattern = /^data:[a-zA-Z0-9.+-]+\/[a-zA-Z0-9.+-]+;base64,[A-Za-z0-9+/=\s]+$/;
const allowedInputRoles = new Set(["user", "assistant", "system", "developer"]);
const allowedMessageContentTypes = new Set([
  "input_text", "output_text", "text", "refusal", "input_image", "input_file", "input_audio", "summary_text",
]);

function assertSafeResponsesTools(rawTools: unknown): void {
  if (!Array.isArray(rawTools) || rawTools.length > 512) {
    throw Object.assign(new Error("Responses tools 参数格式无效或数量超限"), { status: 400, code: "invalid_request" });
  }
  for (const tool of rawTools) {
    if (!tool || typeof tool !== "object" || Array.isArray(tool)) {
      throw Object.assign(new Error("Responses 工具声明格式无效"), { status: 400, code: "invalid_request" });
    }
    const toolType = typeof (tool as { type?: unknown }).type === "string" ? (tool as { type: string }).type.trim() : "";
    if (toolType !== "function" && toolType !== "custom") {
      throw Object.assign(new Error(`网关不支持未计价的服务端内置工具类型 ${toolType || "unknown"}`), { status: 400, code: "invalid_request" });
    }
  }
}

function assertAllowedResponsesInputItem(item: unknown): void {
  if (!item || typeof item !== "object" || Array.isArray(item)) {
    throw Object.assign(new Error("Responses 输入项必须是对象"), { status: 400, code: "invalid_request" });
  }
  const rec = item as Record<string, unknown>;
  const rawType = rec.type === undefined ? undefined : typeof rec.type === "string" ? rec.type.trim() : "";
  if (rawType === "") {
    throw Object.assign(new Error("Responses 输入项 type 字段无效"), { status: 400, code: "invalid_request" });
  }
  if (rawType === undefined || rawType === "message") {
    const role = typeof rec.role === "string" ? rec.role.trim() : "";
    if (!allowedInputRoles.has(role)) {
      throw Object.assign(new Error("Responses 消息项缺少有效 role，不允许隐式服务端条目引用"), { status: 400, code: "invalid_request" });
    }
    if (typeof rec.content !== "string" && !Array.isArray(rec.content)) {
      throw Object.assign(new Error("Responses 消息项必须包含内联 content，不允许仅按 ID 引用历史条目"), { status: 400, code: "invalid_request" });
    }
    if (Array.isArray(rec.content)) {
      if (rec.content.length > 1000) {
        throw Object.assign(new Error("Responses 单条消息内容分块过多"), { status: 400, code: "invalid_request" });
      }
      for (const part of rec.content) {
        if (!part || typeof part !== "object" || Array.isArray(part)) {
          throw Object.assign(new Error("Responses 消息内容块格式无效"), { status: 400, code: "invalid_request" });
        }
        const partType = typeof (part as { type?: unknown }).type === "string" ? (part as { type: string }).type.trim() : "";
        if (!allowedMessageContentTypes.has(partType)) {
          throw Object.assign(new Error(`Responses 不支持消息内容块类型 ${partType || "unknown"}`), { status: 400, code: "invalid_request" });
        }
      }
    }
    return;
  }
  if (rawType === "reasoning") {
    const hasSummary = Array.isArray(rec.summary);
    const hasEncrypted = typeof rec.encrypted_content === "string" && rec.encrypted_content.length > 0;
    if (!hasSummary && !hasEncrypted) {
      throw Object.assign(new Error("Responses reasoning 项必须携带内联 summary 或 encrypted_content"), { status: 400, code: "invalid_request" });
    }
    return;
  }
  if (rawType === "function_call" || rawType === "custom_tool_call") {
    if (typeof rec.call_id !== "string" || !rec.call_id.trim() || typeof rec.name !== "string" || !rec.name.trim()) {
      throw Object.assign(new Error(`Responses ${rawType} 项缺少有效的 call_id 或 name`), { status: 400, code: "invalid_request" });
    }
    if (rawType === "function_call" && typeof rec.arguments !== "string") {
      throw Object.assign(new Error("Responses function_call 项必须携带字符串 arguments"), { status: 400, code: "invalid_request" });
    }
    if (rawType === "custom_tool_call" && typeof rec.input !== "string") {
      throw Object.assign(new Error("Responses custom_tool_call 项必须携带字符串 input"), { status: 400, code: "invalid_request" });
    }
    return;
  }
  if (rawType === "function_call_output" || rawType === "custom_tool_call_output") {
    if (typeof rec.call_id !== "string" || !rec.call_id.trim()) {
      throw Object.assign(new Error(`Responses ${rawType} 项缺少有效的 call_id`), { status: 400, code: "invalid_request" });
    }
    if (typeof rec.output !== "string" && !Array.isArray(rec.output)) {
      throw Object.assign(new Error(`Responses ${rawType} 项必须携带内联 output`), { status: 400, code: "invalid_request" });
    }
    if (Array.isArray(rec.output)) {
      for (const part of rec.output) {
        if (!part || typeof part !== "object" || Array.isArray(part)) {
          throw Object.assign(new Error(`Responses ${rawType} 输出块格式无效`), { status: 400, code: "invalid_request" });
        }
        const partType = typeof (part as { type?: unknown }).type === "string" ? (part as { type: string }).type.trim() : "";
        if (!allowedMessageContentTypes.has(partType)) {
          throw Object.assign(new Error(`Responses 工具输出不支持内容块类型 ${partType || "unknown"}`), { status: 400, code: "invalid_request" });
        }
      }
    }
    return;
  }
  throw Object.assign(new Error(`网关不支持 Responses 输入项类型 ${rawType}`), { status: 400, code: "invalid_request" });
}

function assertSafeResponsesNode(node: unknown, depth = 0): void {
  if (depth > 24) {
    throw Object.assign(new Error("Responses 输入嵌套层级过深"), { status: 400, code: "invalid_request" });
  }
  if (node === null || typeof node !== "object") return;
  if (Array.isArray(node)) {
    if (node.length > 4000) {
      throw Object.assign(new Error("Responses 输入数组项过多"), { status: 400, code: "invalid_request" });
    }
    for (const item of node) assertSafeResponsesNode(item, depth + 1);
    return;
  }
  const rec = node as Record<string, unknown>;
  const itemType = typeof rec.type === "string" ? rec.type.trim().toLowerCase() : "";
  if (itemType === "item_reference") {
    throw Object.assign(new Error("网关不支持跨请求 item_reference 引用"), { status: 400, code: "invalid_request" });
  }
  if (rec.tools !== undefined) {
    assertSafeResponsesTools(rec.tools);
  }
  for (const forbiddenRef of ["file_id", "vector_store_ids", "container_id", "previous_response_id", "prompt_id"]) {
    if (rec[forbiddenRef] !== undefined && rec[forbiddenRef] !== null) {
      throw Object.assign(new Error(`网关不支持服务端资源引用字段 ${forbiddenRef}`), { status: 400, code: "invalid_request" });
    }
  }
  if (["input_image", "input_file", "input_audio", "image_url", "video_url", "audio_url", "file"].includes(itemType)) {
    let hasValidInlineData = false;
    for (const urlKey of ["image_url", "file_url", "video_url", "audio_url", "file_data", "url"]) {
      const rawVal = rec[urlKey];
      const candidate = typeof rawVal === "string"
        ? rawVal
        : rawVal && typeof rawVal === "object" && !Array.isArray(rawVal) && typeof (rawVal as Record<string, unknown>).url === "string"
          ? ((rawVal as Record<string, unknown>).url as string)
          : undefined;
      if (candidate !== undefined) {
        if (!inlineDataUriPattern.test(candidate.trim())) {
          throw Object.assign(new Error("网关多模态输入仅允许 Base64 data URI，不支持远程 URL 或文件引用"), { status: 400, code: "invalid_request" });
        }
        hasValidInlineData = true;
      }
    }
    if (!hasValidInlineData) {
      throw Object.assign(new Error("网关多模态输入必须提供内联 Base64 data URI"), { status: 400, code: "invalid_request" });
    }
  }
  for (const value of Object.values(rec)) {
    if (value && typeof value === "object") assertSafeResponsesNode(value, depth + 1);
  }
}

export function assertSafeResponsesBody(body: Record<string, unknown>): void {
  if (body.tools !== undefined) {
    assertSafeResponsesTools(body.tools);
  }
  if (Array.isArray(body.input)) {
    for (const item of body.input) assertAllowedResponsesInputItem(item);
  }
  assertSafeResponsesNode(body.input, 0);
}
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

export const imageEditFieldsSchema = z.strictObject({
  model: z.string().trim().min(1).max(256),
  prompt: z.string().trim().min(1),
  n: z.union([
    z.number().int().min(1).max(10),
    z.string().trim().regex(/^(?:[1-9]|10)$/).transform(Number),
  ]).default(1),
  size: z.string().trim().min(1).max(64).optional(),
  quality: z.string().trim().min(1).max(64).optional(),
  response_format: z.enum(["b64_json", "url"]).optional(),
  output_format: z.enum(["png", "jpeg", "webp"]).optional(),
  background: z.string().trim().min(1).max(32).optional(),
  input_fidelity: z.string().trim().min(1).max(32).optional(),
  user: z.string().trim().min(1).max(256).optional(),
  request_id: z.string().optional(),
  requestId: z.string().optional(),
});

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

const directSourceRefSchema = z.strictObject({
  source_id: z.string().regex(/^msrc_[0-9a-f]{32}$/, "直连来源标识格式无效"),
});

export const musicTaskBodySchema = z.object({
  model: z.string().trim().min(1).max(256),
  action: musicOpEnum.optional(),
  params: z.record(z.string(), z.unknown()).optional(),
  prompt: z.string().optional(),
  direct_source: directSourceRefSchema.optional(),
  direct_sources: z.array(directSourceRefSchema).min(1).max(5).optional(),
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
  { message: "伙伴专用的来源上传与历史作品引用暂不对新任务开放，请改用网关直连来源" },
).refine(
  data => !(data.direct_source !== undefined && data.direct_sources !== undefined),
  { message: "direct_source 与 direct_sources 不能同时提供" },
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
  const promptDetails = (usage.prompt_tokens_details && typeof usage.prompt_tokens_details === "object" ? usage.prompt_tokens_details : {}) as Record<string, unknown>;
  const inputDetails = (usage.input_tokens_details && typeof usage.input_tokens_details === "object" ? usage.input_tokens_details : {}) as Record<string, unknown>;
  const count = (value: unknown) => (isValidTokenCount(value) ? value : 0);
  const cachedTokens = Math.max(count(promptDetails.cached_tokens), count(inputDetails.cached_tokens), count(usage.prompt_cache_hit_tokens));
  const cacheCreationTokens = Math.max(
    count(promptDetails.cached_creation_tokens),
    count(promptDetails.cache_write_tokens),
    count(promptDetails.cache_creation_tokens),
    count(promptDetails.cache_creation_input_tokens),
    count(inputDetails.cached_creation_tokens),
    count(inputDetails.cache_write_tokens),
    count(inputDetails.cache_creation_tokens),
    count(inputDetails.cache_creation_input_tokens),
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

export type ValidatedMusicSubmit = {
  action: MusicOperation;
  upstreamParams: Record<string, unknown>;
  upstreamPrompt?: string;
};

export function validateMusicBodyAgainstCapabilities(
  body: z.infer<typeof musicTaskBodySchema>,
  rawCapability?: unknown,
  options?: { directSourceEnabled?: boolean; upstreamModelId?: string },
): ValidatedMusicSubmit {
  let cap: MusicModelCapabilities | undefined;
  const profileKey = options?.upstreamModelId ?? body.model;
  const codeProfile = musicProfiles[profileKey];
  if (rawCapability !== undefined) {
    const parsedCap = musicModelCapabilitiesSchema.safeParse(rawCapability);
    if (!parsedCap.success) {
      throw Object.assign(new Error("当前音乐模型能力配置无效"), {
        status: 403,
        code: "model_not_available",
        upstreamNotAccepted: true,
      });
    }
    const baseCap = parsedCap.data as MusicModelCapabilities;
    const effectiveMax = codeProfile?.maxSources !== undefined
      ? Math.max(baseCap.sources.max, codeProfile.maxSources)
      : baseCap.sources.max;
    cap = {
      ...baseCap,
      sources: {
        ...baseCap.sources,
        max: effectiveMax,
        upload: resolveDirectMusicUpload(
          options?.upstreamModelId ?? baseCap.modelId,
          { sources: { ...baseCap.sources, max: effectiveMax } },
          options?.directSourceEnabled === true,
        ),
        work: false,
      },
    };
  }
  const rawParams = body.params ?? {};
  const effectiveAction = (body.action ?? (cap?.operations.length === 1 ? cap.operations[0] : undefined) ?? "generate") as MusicOperation;
  const directSourceIds = body.direct_source
    ? [body.direct_source.source_id]
    : body.direct_sources
      ? body.direct_sources.map(item => item.source_id)
      : [];
  const inferredGenerateSimple = effectiveAction === "generate" && (
    rawParams.custom_mode === false
    || (rawParams.custom_mode === undefined && (body.prompt !== undefined || directSourceIds.length > 0))
  );
  const multiSourceAction = effectiveAction === "mashup" || effectiveAction === "inspire" || inferredGenerateSimple;
  const singleSourceAction = !["generate", "lyrics", "boost_style", "sounds", "speech", "mashup", "inspire"].includes(effectiveAction) || inferredGenerateSimple;
  if (body.direct_source !== undefined && !singleSourceAction) {
    throw Object.assign(new Error("当前操作不支持单个 direct_source 参数"), {
      status: 400,
      code: "invalid_request",
      upstreamNotAccepted: true,
    });
  }
  if (body.direct_sources !== undefined && !multiSourceAction) {
    throw Object.assign(new Error("当前操作不支持多来源 direct_sources 参数"), {
      status: 400,
      code: "invalid_request",
      upstreamNotAccepted: true,
    });
  }
  // 未登记精确能力声明或直连上传未开放的模型，严禁携 direct_source(s) 进入预扣与派发。
  if (directSourceIds.length > 0 && (!cap || cap.sources.upload !== true)) {
    throw Object.assign(new Error("当前模型不支持上传音频来源"), {
      status: 400,
      code: "invalid_request",
      upstreamNotAccepted: true,
    });
  }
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
  const tagsAllowedAction = ["speech", "add_vocals", "add_instrumental", "replace_section", "boost_style"].includes(effectiveAction);
  if (!tagsAllowedAction && rawParams.tags !== undefined) {
    throw Object.assign(new Error("当前音乐操作不支持 tags 参数"), {
      status: 400,
      code: "invalid_request",
      upstreamNotAccepted: true,
    });
  }
  if (
    tagsAllowedAction
    && rawParams.tags !== undefined
    && rawParams.style !== undefined
    && String(rawParams.tags).trim() !== String(rawParams.style).trim()
  ) {
    throw Object.assign(new Error("tags 与 style 参数不能同时指定不同值"), {
      status: 400,
      code: "invalid_request",
      upstreamNotAccepted: true,
    });
  }
  let styleVal: unknown = tagsAllowedAction
    ? (rawParams.tags !== undefined ? rawParams.tags : rawParams.style)
    : rawParams.style;
  let promptVal: unknown = body.prompt;
  let lyricsVal: unknown = rawParams.lyrics;
  if (effectiveAction === "boost_style" && promptVal !== undefined) {
    if (styleVal !== undefined && String(styleVal).trim() !== String(promptVal).trim()) {
      throw Object.assign(new Error("prompt 与 style/tags 参数不能同时指定不同值"), {
        status: 400,
        code: "invalid_request",
        upstreamNotAccepted: true,
      });
    }
    styleVal = promptVal;
    promptVal = undefined;
  } else if (effectiveAction === "speech") {
    if (rawParams.custom_mode === false) {
      if (lyricsVal !== undefined && (typeof lyricsVal !== "string" || lyricsVal.trim() !== "")) {
        throw Object.assign(new Error("简单语音模式不支持 lyrics 参数"), {
          status: 400,
          code: "invalid_request",
          upstreamNotAccepted: true,
        });
      }
      lyricsVal = undefined;
    } else if (lyricsVal !== undefined) {
      if (typeof lyricsVal !== "string") {
        throw Object.assign(new Error("lyrics 参数格式无效"), {
          status: 400,
          code: "invalid_request",
          upstreamNotAccepted: true,
        });
      }
      if (typeof promptVal === "string" && promptVal.trim() && lyricsVal.trim() && promptVal.trim() !== lyricsVal.trim()) {
        throw Object.assign(new Error("prompt 与 lyrics 参数不能同时指定不同值"), {
          status: 400,
          code: "invalid_request",
          upstreamNotAccepted: true,
        });
      }
      if (lyricsVal.trim()) promptVal = lyricsVal;
      lyricsVal = undefined;
    }
  } else if (effectiveAction === "replace_section") {
    if (lyricsVal !== undefined) {
      if (typeof lyricsVal !== "string") {
        throw Object.assign(new Error("lyrics 参数格式无效"), {
          status: 400,
          code: "invalid_request",
          upstreamNotAccepted: true,
        });
      }
      if (typeof promptVal === "string" && promptVal.trim() && lyricsVal.trim() && promptVal.trim() !== lyricsVal.trim()) {
        throw Object.assign(new Error("prompt 与 lyrics 参数不能同时指定不同值"), {
          status: 400,
          code: "invalid_request",
          upstreamNotAccepted: true,
        });
      }
      if ((promptVal === undefined || (typeof promptVal === "string" && !promptVal.trim())) && lyricsVal.trim()) {
        promptVal = lyricsVal;
      }
      lyricsVal = undefined;
    }
  } else if (
    (effectiveAction === "generate" && !inferredGenerateSimple)
    || ["cover", "extend", "add_vocals", "mashup"].includes(effectiveAction)
  ) {
    if (typeof promptVal === "string") {
      if (typeof lyricsVal === "string" && lyricsVal.trim() && promptVal.trim() && lyricsVal.trim() !== promptVal.trim()) {
        throw Object.assign(new Error("prompt 与 lyrics 参数不能同时指定不同值"), {
          status: 400,
          code: "invalid_request",
          upstreamNotAccepted: true,
        });
      }
      if (promptVal.trim() && (lyricsVal === undefined || (typeof lyricsVal === "string" && !lyricsVal.trim()))) {
        lyricsVal = promptVal;
      }
      promptVal = undefined;
    }
  }
  const normalizedStemName = typeof rawParams.stem_name === "string"
    ? (matchStemName(rawParams.stem_name) ?? rawParams.stem_name)
    : rawParams.stem_name;
  let canonicalSoundKey: unknown = rawParams.sound_key;
  if (typeof rawParams.sound_key === "string") {
    const trimmedKey = rawParams.sound_key.trim();
    if (!trimmedKey || trimmedKey.toLowerCase() === "any") {
      canonicalSoundKey = undefined;
    } else {
      const matchedKey = cap?.soundKeys?.find(item => item.toLowerCase() === trimmedKey.toLowerCase());
      canonicalSoundKey = matchedKey ?? trimmedKey;
    }
  }
  const reconstructed: Record<string, unknown> = {
    op: effectiveAction,
    modelId: body.model,
    ...(variantId !== undefined ? { variantId } : {}),
    ...(rawParams.custom_mode !== undefined
      ? { mode: rawParams.custom_mode ? "custom" : "simple" }
      : effectiveAction === "generate"
        ? { mode: inferredGenerateSimple ? "simple" : "custom" }
        : {}),
    ...(promptVal !== undefined ? { prompt: promptVal } : {}),
    ...(rawParams.title !== undefined ? { title: rawParams.title } : {}),
    ...(styleVal !== undefined ? { style: styleVal } : {}),
    ...(lyricsVal !== undefined ? { lyrics: lyricsVal } : {}),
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
    ...(normalizedStemName !== undefined ? { stemName: normalizedStemName } : {}),
    ...(rawParams.sound_loop !== undefined ? { soundLoop: rawParams.sound_loop } : {}),
    ...(rawParams.sound_tempo !== undefined ? { soundTempo: rawParams.sound_tempo } : {}),
    ...(canonicalSoundKey !== undefined ? { soundKey: canonicalSoundKey } : {}),
    ...(rawParams.grab_lyrics !== undefined ? { grabLyrics: rawParams.grab_lyrics } : {}),
    ...(rawParams.background_music !== undefined ? { backgroundMusic: rawParams.background_music } : {}),
    ...(directSourceIds.length ? { sources: directSourceIds.map(uploadId => ({ kind: "upload" as const, uploadId })) } : {}),
  };
  const check = (cap ? musicInputForModelSchema(cap) : musicInputSchema).safeParse(reconstructed);
  if (!check.success) {
    throw Object.assign(new Error(check.error.issues[0]?.message || "音乐请求协议参数无效"), {
      status: 400,
      code: "invalid_request",
      upstreamNotAccepted: true,
    });
  }
  const validated = check.data;
  // 按已校验的规范字段重建上游参数，消除未声明别名、大小写、隐式 custom_mode 或双字段遮蔽导致的预扣后拒绝。
  const upstreamParams: Record<string, unknown> = {};
  if (rawParams.version !== undefined) upstreamParams.version = rawParams.version;
  if (rawParams.route_preference !== undefined) upstreamParams.route_preference = rawParams.route_preference;
  if (effectiveAction === "generate") upstreamParams.custom_mode = validated.mode === "custom";
  else if (effectiveAction === "speech" && validated.mode !== undefined) upstreamParams.custom_mode = validated.mode === "custom";
  if (validated.title !== undefined) upstreamParams.title = validated.title;
  if (validated.style !== undefined) upstreamParams[effectiveAction === "speech" ? "tags" : "style"] = validated.style;
  if (validated.lyrics !== undefined) upstreamParams.lyrics = validated.lyrics;
  if (validated.fullLyrics !== undefined) upstreamParams.full_lyrics = validated.fullLyrics;
  if (validated.instrumental !== undefined) upstreamParams.instrumental = validated.instrumental;
  if (validated.negativeTags !== undefined) upstreamParams.negative_tags = validated.negativeTags;
  if (validated.vocalGender !== undefined) upstreamParams.vocal_gender = validated.vocalGender;
  if (validated.styleWeight !== undefined) upstreamParams.style_weight = validated.styleWeight;
  if (validated.weirdnessConstraint !== undefined) upstreamParams.weirdness_constraint = validated.weirdnessConstraint;
  if (validated.audioWeight !== undefined) upstreamParams.audio_weight = validated.audioWeight;
  if (validated.duration !== undefined) upstreamParams.duration = validated.duration;
  if (validated.variety !== undefined) upstreamParams.variety = ["off", "low", "normal", "high", "max"][validated.variety];
  if (validated.continueAt !== undefined) upstreamParams.continue_at = validated.continueAt;
  if (validated.infillStartS !== undefined) upstreamParams.start_s = Math.round(validated.infillStartS * 100) / 100;
  if (validated.infillEndS !== undefined) upstreamParams.end_s = Math.round(validated.infillEndS * 100) / 100;
  if (validated.stemName !== undefined) upstreamParams.stem_name = matchStemName(validated.stemName) ?? validated.stemName;
  if (validated.soundLoop !== undefined) upstreamParams.sound_loop = validated.soundLoop;
  if (validated.soundTempo !== undefined) upstreamParams.sound_tempo = validated.soundTempo;
  if (validated.soundKey !== undefined) upstreamParams.sound_key = validated.soundKey;
  if (validated.grabLyrics !== undefined) upstreamParams.grab_lyrics = validated.grabLyrics;
  if (validated.backgroundMusic !== undefined) upstreamParams.background_music = validated.backgroundMusic;
  const upstreamPrompt = effectiveAction === "boost_style"
    ? validated.style
    : validated.prompt;
  return {
    action: effectiveAction,
    upstreamParams,
    ...(upstreamPrompt !== undefined ? { upstreamPrompt } : {}),
  };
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

