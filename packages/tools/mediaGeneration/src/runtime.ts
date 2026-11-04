import { z } from "zod";
import { audioGenerationSchema as audioSchema, imageGenerationSchema as imageSchema, videoGenerationSchema as videoSchema } from "@coda/media/validation";

export type { MediaModel, MediaReference, MediaGenerationRequest, GeneratedMedia, MediaContext } from "@coda/media/types";

export const imageGenerationSchema = z.object({ ...imageSchema.omit({ outputDirectory: true }).shape, requestId: z.uuid().optional() });
export const videoGenerationSchema = z.object({ ...videoSchema.omit({ outputDirectory: true }).shape, requestId: z.uuid().optional() });
export const audioGenerationSchema = z.object({ ...audioSchema.omit({ outputDirectory: true }).shape, requestId: z.uuid().optional() });
export const listMediaModelsSchema = z.object({});
export const musicGenerateSchema = z.strictObject({ requestId: z.string().uuid(), input: z.record(z.string(), z.unknown()) });
export const musicTaskSchema = z.strictObject({ requestId: z.string().uuid() });
export const musicConnectionSchema = z.strictObject({ siteId: z.enum(["coda", "siteA", "siteB"]).optional() });
export const musicSourceCreateSchema = z.strictObject({ requestId: z.uuid(), path: z.string().min(1).max(4096), siteId: z.enum(["coda", "siteA", "siteB"]).optional() });
export const musicBilibiliResolveSchema = z.strictObject({ input: z.string().min(1).max(4096) });
export const musicBilibiliExtractSchema = z.strictObject({ requestId: z.uuid(), id: z.string().min(1).max(256), page: z.number().int().positive() });
