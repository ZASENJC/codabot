import { z } from "zod";
import { kernelId as id, kernelKey, kernelPath, kernelText, kernelJsonSchema, kernelRecordSchema, parseKernelInput, prepareKernelWriteText } from "./kernelScalar.ts";
import { thinkingLevels } from "./modelReasoning.ts";
export { kernelJsonSchema, parseKernelInput, prepareKernelWriteText } from "./kernelScalar.ts";

const obj = z.strictObject;
export const kernelVersion = 2 as const;
export const kernelVersionSchema = z.literal(kernelVersion);
export const kernelModelSchema = obj({ modelId: id, customProviderId: id.optional() }).meta({ id: "KernelModel" });
// Audio, video and resource carry a workspace path only, never inline bytes (codaKernel/1.1).
const mediaFields = { path: kernelPath, bytes: z.int().nonnegative().optional(), sha256: id.optional(), name: kernelText.optional() };
export const kernelAudioBlockSchema = obj({ type: z.literal("audio"), ...mediaFields, mimeType: kernelKey.min(1), durationMs: z.int().nonnegative().optional() });
export const kernelVideoBlockSchema = obj({ type: z.literal("video"), ...mediaFields, mimeType: kernelKey.min(1), durationMs: z.int().nonnegative().optional() });
export const kernelResourceBlockSchema = obj({ type: z.literal("resource"), ...mediaFields, mimeType: kernelKey.min(1).optional() });
export const kernelContentSchema = z.discriminatedUnion("type", [
  obj({ type: z.literal("text"), text: kernelText }),
  obj({ type: z.literal("image"), data: z.base64(), mimeType: kernelKey }),
  kernelAudioBlockSchema,
  kernelVideoBlockSchema,
  kernelResourceBlockSchema,
]).meta({ id: "KernelContent" });
export type KernelMediaContent = z.infer<typeof kernelAudioBlockSchema | typeof kernelVideoBlockSchema | typeof kernelResourceBlockSchema>;
export const isKernelMediaContent = (part: { type: string }): part is KernelMediaContent =>
  part.type === "audio" || part.type === "video" || part.type === "resource";
export const kernelToolResultSchema = obj({
  content: z.array(kernelContentSchema), details: kernelJsonSchema, isError: z.boolean().optional(),
}).meta({ id: "KernelToolResult" });
const usage = obj({ input: z.int().nonnegative(), output: z.int().nonnegative(), cacheRead: z.int().nonnegative(), cacheWrite: z.int().nonnegative() });
export const kernelEventSchema = z.discriminatedUnion("type", [
  obj({ type: z.literal("start"), model: kernelModelSchema }),
  obj({ type: z.literal("text"), blockId: id, delta: kernelText }),
  obj({ type: z.literal("thinking"), blockId: id, delta: kernelText }),
  obj({ type: z.literal("toolCall"), callId: id, name: id, args: kernelRecordSchema }),
  obj({ type: z.literal("toolUpdate"), callId: id, result: kernelToolResultSchema }),
  obj({ type: z.literal("toolResult"), callId: id, result: kernelToolResultSchema }),
  obj({ type: z.literal("compaction"), active: z.boolean() }),
  obj({ type: z.literal("retry"), attempt: z.int().positive(), code: id }),
  obj({ type: z.literal("usage"), usage }),
  obj({ type: z.literal("error"), code: id, message: kernelText }),
  obj({ type: z.literal("done"), reason: z.enum(["completed", "aborted", "failed"]) }),
]).meta({ id: "KernelEvent" });
export type KernelModel = z.infer<typeof kernelModelSchema>;
export type KernelEvent = z.infer<typeof kernelEventSchema>;
export type KernelContent = z.infer<typeof kernelContentSchema>;
export type KernelToolResult = z.infer<typeof kernelToolResultSchema>;

/** Convert newly produced tool prose before strict validation. Structured details are never rewritten. */
export function prepareKernelToolResult(input: { content: readonly KernelContent[]; details: unknown; isError?: boolean }): KernelToolResult {
  let prepared: unknown;
  try {
    prepared = { ...input, content: input.content.map(part => part.type === "text"
      ? { ...part, text: prepareKernelWriteText(part.text) } : part) };
  } catch {
    throw new Error("C3_INVALID_JSON");
  }
  return parseKernelInput(kernelToolResultSchema, prepared);
}
export const kernelCommands = {
  createSession: obj({ workspace: id, storage: z.enum(["memory", "file"]), parentSession: id.optional() }),
  resumeSession: obj({ workspace: id, file: id, leafId: id.optional() }),
  sessionHandle: obj({ id, file: id.optional() }),
  runOptions: obj({
    runId: id, model: kernelModelSchema, systemPrompt: kernelText, content: z.array(kernelContentSchema),
    thinkingLevel: z.enum(thinkingLevels).optional(), contextWindow: z.int().min(1).max(10485760).optional(),
    maxOutputTokens: z.int().min(1).max(1048576).optional(),
  }),
  toolDescriptor: obj({ name: id, description: kernelText, parameters: kernelRecordSchema }),
  abortRun: obj({ sessionId: id, runId: id }),
  compactSession: obj({ sessionId: id, model: kernelModelSchema, instructions: kernelText.optional() }),
  compactionResult: obj({ entryId: id }),
};
export type KernelCommand<K extends keyof typeof kernelCommands> = z.infer<(typeof kernelCommands)[K]>;
