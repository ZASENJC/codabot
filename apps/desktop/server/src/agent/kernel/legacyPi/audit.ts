import { usageSchema } from "../usage";
import { z } from "zod";
import type { SessionEntry } from "@coda/contracts/sessionFile";
import { kernelCommands, parseKernelInput } from "@coda/contracts/kernelEvent";

// 這些欄位在 C3 是自由審計資料，但在舊 pi 的投影與用量裡有既定形狀。
// 只檢查、不以 Zod 的輸出取代原件；額外的提供商資料交 C3 迭代檢查、原樣保留。
const name = kernelCommands.sessionHandle.shape.id;
const text = kernelCommands.runOptions.shape.systemPrompt;
const num = z.number();
const assistant = z.object({
  provider: name, model: name, api: name, responseModel: name.optional(), responseId: name.optional(),
  stopReason: z.enum(["pending", "stop", "length", "toolUse", "error", "aborted", "deferred"]), usage: usageSchema,
});
const system = z.object({
  sections: z.record(z.string(), text.nullable()).optional(),
  toolsAdded: z.array(z.object(kernelCommands.toolDescriptor.shape)).optional(),
  toolsRemoved: z.array(z.object({ name })).optional(),
});
const savedSystem = system.extend({ role: z.literal("system"), timestamp: num, content: z.union([
  text, z.array(z.object({ type: z.literal("text"), text })),
]) });
function checkSystem(schema: typeof system | typeof savedSystem, value: unknown): void {
  try { parseKernelInput(schema, value); }
  catch (error) {
    if (error instanceof Error && error.message.startsWith("C3_")) throw error;
    throw new Error("UNSUPPORTED_SYSTEM_HISTORY");
  }
}
const result = z.object({ usage: usageSchema.optional(), nestedCalls: z.object({
  complete: z.boolean(), calls: z.array(z.object({ id: name, name, status: z.enum(["ok", "error", "unfinished"]),
    arguments: kernelCommands.toolDescriptor.shape.parameters.optional(), argumentsBytes: num.optional(), durationMs: num.optional(), error: text.optional() })),
}).optional() });
export function validatePiMessage(role: unknown, extra: Record<string, unknown>) {
  parseKernelInput(num, extra.timestamp);
  if (role === "assistant") parseKernelInput(assistant, extra);
  else if (role === "system") checkSystem(system, extra);
  else if (role === "toolResult") parseKernelInput(result, extra);
}

export function validatePiSummary(extra: Record<string, unknown>, compaction: boolean) {
  if (extra.usage !== undefined) parseKernelInput(usageSchema, extra.usage);
  if (extra.fromHook !== undefined) parseKernelInput(z.boolean(), extra.fromHook);
  if (compaction && extra.systemMessage !== undefined) {
    checkSystem(savedSystem, extra.systemMessage);
  }
}

function record(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("invalid_format");
  return value as Record<string, unknown>;
}

// 逐项核验全部分支，保证标为可写的档案在选回旧分支时仍能使用。
// 有效 pi 系统行和压缩快照留在归档。pi 发送前使用当轮宿主提示词与工具集，原生内核也如此。
export function checkReplayableEntry(entry: SessionEntry): void {
  if (entry.type === "custom" && entry.name === "codaImageAttachment") throw new Error("UNSUPPORTED_HOST_PROJECTION");
  if (entry.metadata?.pi === undefined) return;
  const pi = record(entry.metadata.pi);
  if (entry.type !== "toolResult" && pi.blocks !== undefined &&
    Object.values(record(pi.blocks)).some(extra => Object.hasOwn(record(extra), "codaImage"))) {
    throw new Error("UNSUPPORTED_IMAGE_REFERENCE");
  }
  if (entry.type === "compaction" && pi.entry !== undefined) {
    const snapshot = record(pi.entry).systemMessage;
    if (snapshot !== undefined) checkSystem(savedSystem, snapshot);
  }
  if (entry.type !== "message" || pi.message === undefined) return;
  const message = record(pi.message);
  if (entry.role === "system") checkSystem(system, message);
  if (entry.role === "assistant" && (typeof message.stopReason !== "string" ||
    !["stop", "length", "toolUse", "aborted", "error"].includes(message.stopReason))) {
    throw new Error("unsupported_assistant_state");
  }
}
