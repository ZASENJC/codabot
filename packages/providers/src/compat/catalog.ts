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

export const modelCatalogEntrySchema = z.discriminatedUnion("protocol", [
  z.strictObject({
    id: idSchema, label: labelSchema, type: z.literal("text"), protocol: z.literal("openaiChatCompletions"),
    streaming: z.boolean().optional(), toolCalls: z.boolean().optional(),
    contextWindow: z.number().int().positive().optional(), maxOutputTokens: z.number().int().positive().optional(),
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
