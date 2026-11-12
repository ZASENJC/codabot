import { z } from "zod";
import { musicModelCapabilitiesSchema } from "@coda/music";

const idSchema = z.string().min(1).max(256).regex(/^[^,\s]+$/);
const labelSchema = z.string().trim().min(1).max(128);
const vendorSchema = z.enum(["seedance", "hailuo", "suno", "minimaxMusic", "lyria", "seedAudio", "openaiSpeech", "openaiImages"]);
const endpointStyleSchema = z.enum(["auto", "unified", "official"]);
const imageModesSchema = z.array(z.enum(["text", "singleImage", "multiReference"])).min(1).max(3);
const videoModeSchema = z.enum(["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional"]);
const videoModesSchema = z.array(z.union([
  videoModeSchema,
  z.array(z.string().regex(/^(image|video|audio)Reference:[1-9]\d*$/)).min(1).max(3),
])).min(1).max(6);
// 文本模型声明支持的思考强度，取值与 @coda/contracts/modelReasoning 的 thinkingLevels 一致；不声明时客户端用通用档位。
// ACT: providers 不依赖 contracts，档位名在此重复一份；两边改动须同步。
export const reasoningLevelNames = ["off", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"] as const;
export type ReasoningLevelName = typeof reasoningLevelNames[number];
export type UpstreamOpenAiProtocol = "openai-completions" | "openai-responses";
export const reasoningLevelsSchema = z.array(z.enum(reasoningLevelNames))
  .min(1).max(reasoningLevelNames.length).refine(levels => new Set(levels).size === levels.length, "思考强度档位不能重复");

// 上游档位的常见别名；不认识的取值直接丢掉。
const reasoningAliases: Record<string, ReasoningLevelName> = { none: "off", disabled: "off", "extra-high": "xhigh", extra_high: "xhigh", "x-high": "xhigh" };

function readLevelList(value: unknown) {
  if (!Array.isArray(value)) return undefined;
  return value.map(item => typeof item === "string" ? item
    : item && typeof item === "object" ? (item as { effort?: unknown; id?: unknown; level?: unknown }).effort ?? (item as { level?: unknown }).level ?? (item as { id?: unknown }).id : undefined);
}

// 从上游模型列表的单个条目里读出声明的思考强度：兼容 reasoning_levels、supported_reasoning_levels（字符串或 {effort}）、
// supported_reasoning_efforts 等写法；只声明 reasoning:false 时视为不支持思考（["off"]）。没有任何声明时返回 undefined，由调用方继续回退。
export function parseUpstreamReasoningLevels(entry: unknown): ReasoningLevelName[] | undefined {
  if (!entry || typeof entry !== "object") return undefined;
  const item = entry as Record<string, unknown>;
  const raw = ["reasoning_levels", "reasoningLevels", "supported_reasoning_levels", "supported_reasoning_efforts", "reasoning_efforts", "thinking_levels"]
    .map(key => readLevelList(item[key])).find(list => list?.length);
  if (raw) {
    const known = new Set(raw.flatMap(value => {
      if (typeof value !== "string") return [];
      const name = value.trim().toLowerCase();
      const level = reasoningAliases[name] ?? name;
      return (reasoningLevelNames as readonly string[]).includes(level) ? [level as ReasoningLevelName] : [];
    }));
    const levels = reasoningLevelNames.filter(level => known.has(level));
    if (levels.length) return levels;
  }
  return item.reasoning === false ? ["off"] : undefined;
}

// 从上游模型条目解析声明支持的 OpenAI 协议（兼容 supported_endpoint_types、endpoints、wire_api、api 等字段）；未声明返回 undefined。
export function parseUpstreamSupportedProtocols(entry: unknown): UpstreamOpenAiProtocol[] | undefined {
  if (!entry || typeof entry !== "object") return undefined;
  const item = entry as Record<string, unknown>;
  const rawList = ["supported_endpoint_types", "supportedEndpointTypes", "supported_endpoints", "endpoints"]
    .map(key => item[key])
    .find(value => Array.isArray(value)) as unknown[] | undefined;
  const tokens = rawList
    ? rawList.filter((value): value is string => typeof value === "string")
    : [item.wire_api, item.wireApi, item.api].filter((value): value is string => typeof value === "string");
  if (!tokens.length) return undefined;
  const found = new Set<UpstreamOpenAiProtocol>();
  for (const raw of tokens) {
    // 端点类型同时存在短横线与下划线写法（如 openai-response、openai_responses），统一成短横线再匹配。
    const token = raw.trim().toLowerCase().replaceAll("_", "-");
    if (["openai", "openai-chat", "openai-completions", "chat", "chat/completions", "/v1/chat/completions"].includes(token)) {
      found.add("openai-completions");
    } else if (["openai-response", "openai-responses", "responses", "response", "/v1/responses"].includes(token)) {
      found.add("openai-responses");
    }
  }
  if (!found.size) return undefined;
  return (["openai-completions", "openai-responses"] as const).filter(protocol => found.has(protocol));
}

export const modelCatalogEntrySchema = z.discriminatedUnion("protocol", [
  z.strictObject({
    id: idSchema, label: labelSchema, type: z.literal("text"), protocol: z.literal("openaiChatCompletions"),
    streaming: z.boolean().optional(), toolCalls: z.boolean().optional(),
    contextWindow: z.number().int().positive().optional(), maxOutputTokens: z.number().int().positive().optional(),
    reasoningLevels: reasoningLevelsSchema.optional(),
  }),
  z.strictObject({
    id: idSchema, label: labelSchema, type: z.literal("image"), protocol: z.literal("openaiImages"),
    vendor: vendorSchema.optional(), endpointStyle: endpointStyleSchema.optional(),
    modes: imageModesSchema.optional(),
    imageSizes: z.array(z.string().trim().min(1).max(64)).min(1).max(64).optional(),
    imageRatios: z.array(z.string().regex(/^[1-9]\d{0,3}:[1-9]\d{0,3}$/)).min(1).max(64).optional(),
    qualities: z.array(z.string().trim().min(1).max(64)).min(1).max(32).optional(),
    outputFormats: z.array(z.string().trim().min(1).max(64)).min(1).max(16).optional(),
    maxReferences: z.number().int().nonnegative().max(64).optional(),
    supportsMask: z.boolean().optional(),
  }),
  z.strictObject({
    id: idSchema, label: labelSchema, type: z.literal("video"), protocol: z.literal("newApiVideoAsync"),
    vendor: vendorSchema.optional(), endpointStyle: endpointStyleSchema.optional(),
    modes: videoModesSchema.optional(),
    durationResolutionMap: z.array(z.strictObject({
      duration: z.array(z.number().int().positive().max(3600)).min(1).max(32),
      resolution: z.array(z.string().trim().min(1).max(32)).max(16),
      modes: z.array(videoModeSchema).min(1).max(5).optional(),
    })).min(1).max(32).optional(),
    audio: z.union([z.boolean(), z.literal("optional")]).optional(),
  }),
  z.strictObject({
    id: idSchema, label: labelSchema, type: z.literal("audio"), protocol: z.enum(["openaiSpeech", "newApiMusicAsync"]),
    vendor: vendorSchema.optional(), endpointStyle: endpointStyleSchema.optional(),
    voices: z.array(z.strictObject({ title: labelSchema, voice: z.string().trim().min(1).max(128) })).min(1).max(128).optional(),
    formats: z.array(z.string().trim().min(1).max(32)).min(1).max(16).optional(),
    sampleRates: z.array(z.number().int().positive()).min(1).max(16).optional(),
    maxReferences: z.number().int().nonnegative().max(16).optional(),
    music: musicModelCapabilitiesSchema.optional(),
  }).refine(model => !model.music || (model.protocol === "newApiMusicAsync" && model.music.modelId === model.id), "音乐能力与模型不匹配"),
]);

export type ModelCatalogEntry = z.infer<typeof modelCatalogEntrySchema>;
