import { z } from "zod";
import { wireJsonSchema } from "./wire.ts";
import { thinkingLevels } from "./modelReasoning.ts";

const obj = z.strictObject;
const id = z.string().min(1).max(1024);
export const kernelModelSchema = obj({ modelId: id, customProviderId: id.optional() }).meta({ id: "KernelModel" });
export const kernelContentSchema = z.discriminatedUnion("type", [
  obj({ type: z.literal("text"), text: z.string() }),
  obj({ type: z.literal("image"), data: z.base64(), mimeType: z.string() }),
]).meta({ id: "KernelContent" });
export const kernelToolResultSchema = obj({
  content: z.array(kernelContentSchema), details: wireJsonSchema, isError: z.boolean().optional(),
}).meta({ id: "KernelToolResult" });
const usage = obj({ input: z.int().nonnegative(), output: z.int().nonnegative(), cacheRead: z.int().nonnegative(), cacheWrite: z.int().nonnegative() });
export const kernelEventSchema = z.discriminatedUnion("type", [
  obj({ type: z.literal("start"), model: kernelModelSchema }),
  obj({ type: z.literal("text"), blockId: id, delta: z.string() }),
  obj({ type: z.literal("thinking"), blockId: id, delta: z.string() }),
  obj({ type: z.literal("toolCall"), callId: id, name: id, args: z.record(z.string(), wireJsonSchema) }),
  obj({ type: z.literal("toolUpdate"), callId: id, result: kernelToolResultSchema }),
  obj({ type: z.literal("toolResult"), callId: id, result: kernelToolResultSchema }),
  obj({ type: z.literal("compaction"), active: z.boolean() }),
  obj({ type: z.literal("retry"), attempt: z.int().positive(), code: id }),
  obj({ type: z.literal("usage"), usage }),
  obj({ type: z.literal("error"), code: id, message: z.string() }),
  obj({ type: z.literal("done"), reason: z.enum(["completed", "aborted", "failed"]) }),
]).meta({ id: "KernelEvent" });
export type KernelModel = z.infer<typeof kernelModelSchema>;
export type KernelEvent = z.infer<typeof kernelEventSchema>;
export type KernelContent = z.infer<typeof kernelContentSchema>;
export type KernelToolResult = z.infer<typeof kernelToolResultSchema>;

export const kernelCommands = {
  createSession: obj({ workspace: id, storage: z.enum(["memory", "file"]), parentSession: id.optional() }),
  resumeSession: obj({ workspace: id, file: id, leafId: id.optional() }),
  sessionHandle: obj({ id, file: id.optional() }),
  runOptions: obj({
    runId: id, model: kernelModelSchema, systemPrompt: z.string(), content: z.array(kernelContentSchema),
    thinkingLevel: z.enum(thinkingLevels).optional(), contextWindow: z.int().min(1).max(10485760).optional(),
    maxOutputTokens: z.int().min(1).max(1048576).optional(),
  }),
  toolDescriptor: obj({ name: id, description: z.string(), parameters: z.record(z.string(), wireJsonSchema) }),
  abortRun: obj({ sessionId: id, runId: id }),
  compactSession: obj({ sessionId: id, model: kernelModelSchema, instructions: z.string().optional() }),
  compactionResult: obj({ entryId: id }),
};
export type KernelCommand<K extends keyof typeof kernelCommands> = z.infer<(typeof kernelCommands)[K]>;
