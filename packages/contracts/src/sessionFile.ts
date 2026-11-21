import { z } from "zod";
import { kernelId as id, kernelKey, kernelText, kernelJsonSchema, kernelRecordSchema } from "./kernelScalar.ts";
import { kernelContentSchema, kernelModelSchema } from "./kernelEvent.ts";

const obj = z.strictObject;
export const sessionFileVersion = 2 as const;
export const sessionFileVersionSchema = z.literal(sessionFileVersion);
// Dispatch only; recognizing a v1 header does not validate it or commit a migration.
const formatHeader = z.object({ type: z.literal("session"), format: z.literal("codaSession"), version: z.union([z.literal(1), z.literal(sessionFileVersion)]) });
export function getSessionFileVersion(header: unknown): 1 | 2 { return formatHeader.parse(header).version; }
const timestamp = z.iso.datetime({ offset: true });
const block = z.union([
  kernelContentSchema, obj({ type: z.literal("thinking"), text: kernelText }),
  obj({ type: z.literal("toolCall"), callId: id, name: id, args: kernelRecordSchema }),
]).meta({ id: "SessionBlock" });
const base = { id, parentId: id.nullable(), timestamp, metadata: kernelRecordSchema.optional() };
// Missing and explicitly present JSON null must round-trip in both languages.
const customValue = obj({ value: kernelJsonSchema }).meta({ id: "CustomValue" });
export const sessionHeaderSchema = obj({
  type: z.literal("session"), format: z.literal("codaSession"), version: sessionFileVersionSchema, id, timestamp,
  workspace: kernelKey, parentSession: kernelKey.optional(),
}).meta({ id: "SessionHeader" });
export const sessionEntrySchema = z.discriminatedUnion("type", [
  obj({ ...base, type: z.literal("message"), role: z.enum(["system", "user", "assistant"]), content: z.array(block) }),
  obj({ ...base, type: z.literal("toolResult"), callId: id, name: id, content: z.array(kernelContentSchema), isError: z.boolean() }),
  obj({ ...base, type: z.literal("model"), model: kernelModelSchema }),
  obj({ ...base, type: z.literal("thinkingLevel"), level: id }),
  obj({ ...base, type: z.literal("usage"), category: id, model: kernelModelSchema, usage: kernelRecordSchema }),
  obj({ ...base, type: z.literal("compaction"), summary: kernelText, firstKeptEntryId: id, tokensBefore: z.int().nonnegative() }),
  obj({ ...base, type: z.literal("branchSummary"), fromId: id, summary: kernelText }),
  obj({ ...base, type: z.literal("contextEdit"), targetId: id, replacement: z.array(block).nullable() }),
  obj({ ...base, type: z.literal("label"), targetId: id, label: kernelText.optional() }),
  obj({ ...base, type: z.literal("sessionInfo"), name: kernelText.optional() }),
  obj({ ...base, type: z.literal("custom"), name: id, data: customValue.optional() }),
  obj({ ...base, type: z.literal("customMessage"), name: id, content: z.array(kernelContentSchema), display: z.boolean(), details: customValue.optional() }),
]).meta({ id: "SessionEntry" });
export type SessionHeader = z.infer<typeof sessionHeaderSchema>;
export type SessionEntry = z.infer<typeof sessionEntrySchema>;
