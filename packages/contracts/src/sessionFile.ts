import { z } from "zod";
import { wireJsonSchema } from "./wire.ts";
import { kernelContentSchema, kernelModelSchema } from "./kernelEvent.ts";

const obj = z.strictObject;
const id = z.string().min(1).max(1024);
const timestamp = z.iso.datetime({ offset: true });
const block = z.union([
  kernelContentSchema, obj({ type: z.literal("thinking"), text: z.string() }),
  obj({ type: z.literal("toolCall"), callId: id, name: id, args: z.record(z.string(), wireJsonSchema) }),
]).meta({ id: "SessionBlock" });
const base = { id, parentId: id.nullable(), timestamp, metadata: z.record(z.string(), wireJsonSchema).optional() };
// Missing and explicitly present JSON null must round-trip in both languages.
const customValue = obj({ value: wireJsonSchema }).meta({ id: "CustomValue" });
export const sessionHeaderSchema = obj({
  type: z.literal("session"), format: z.literal("codaSession"), version: z.literal(1), id, timestamp,
  workspace: z.string(), parentSession: z.string().optional(),
}).meta({ id: "SessionHeader" });
export const sessionEntrySchema = z.discriminatedUnion("type", [
  obj({ ...base, type: z.literal("message"), role: z.enum(["system", "user", "assistant"]), content: z.array(block) }),
  obj({ ...base, type: z.literal("toolResult"), callId: id, name: id, content: z.array(kernelContentSchema), isError: z.boolean() }),
  obj({ ...base, type: z.literal("model"), model: kernelModelSchema }),
  obj({ ...base, type: z.literal("thinkingLevel"), level: id }),
  obj({ ...base, type: z.literal("usage"), category: id, model: kernelModelSchema, usage: z.record(z.string(), wireJsonSchema) }),
  obj({ ...base, type: z.literal("compaction"), summary: z.string(), firstKeptEntryId: id, tokensBefore: z.int().nonnegative() }),
  obj({ ...base, type: z.literal("branchSummary"), fromId: id, summary: z.string() }),
  obj({ ...base, type: z.literal("contextEdit"), targetId: id, replacement: z.array(block).nullable() }),
  obj({ ...base, type: z.literal("label"), targetId: id, label: z.string().optional() }),
  obj({ ...base, type: z.literal("sessionInfo"), name: z.string().optional() }),
  obj({ ...base, type: z.literal("custom"), name: id, data: customValue.optional() }),
  obj({ ...base, type: z.literal("customMessage"), name: id, content: z.array(kernelContentSchema), display: z.boolean(), details: customValue.optional() }),
]).meta({ id: "SessionEntry" });
export type SessionHeader = z.infer<typeof sessionHeaderSchema>;
export type SessionEntry = z.infer<typeof sessionEntrySchema>;
