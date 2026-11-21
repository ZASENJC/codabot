import { z } from "zod";
import { kernelCommands, parseKernelInput } from "@coda/contracts/kernelEvent";

// 這些欄位在 C3 是自由審計資料，但在舊 pi 的投影與用量裡有既定形狀。
// 只檢查、不以 Zod 的輸出取代原件；額外的提供商資料交 C3 迭代檢查、原樣保留。
const name = kernelCommands.sessionHandle.shape.id;
const text = kernelCommands.runOptions.shape.systemPrompt;
const num = z.number();
const counts = { input: num, output: num, cacheRead: num, cacheWrite: num };
export const piUsage = z.object({ ...counts, totalTokens: num, cacheWrite1h: num.optional(), reasoning: num.optional(),
  cost: z.object({ ...counts, total: num, totalFromProvider: z.boolean().optional() }) });
const assistant = z.object({
  provider: name, model: name, api: name, responseModel: name.optional(), responseId: name.optional(),
  stopReason: z.enum(["pending", "stop", "length", "toolUse", "error", "aborted", "deferred"]), usage: piUsage,
});
const system = z.object({
  sections: z.record(z.string(), text.nullable()).optional(),
  toolsAdded: z.array(z.object(kernelCommands.toolDescriptor.shape)).optional(),
  toolsRemoved: z.array(z.object({ name })).optional(),
});
const result = z.object({ usage: piUsage.optional(), nestedCalls: z.object({
  complete: z.boolean(), calls: z.array(z.object({ id: name, name, status: z.enum(["ok", "error", "unfinished"]),
    arguments: kernelCommands.toolDescriptor.shape.parameters.optional(), argumentsBytes: num.optional(), durationMs: num.optional(), error: text.optional() })),
}).optional() });
export function validatePiMessage(role: unknown, extra: Record<string, unknown>) {
  parseKernelInput(num, extra.timestamp);
  if (role === "assistant") parseKernelInput(assistant, extra);
  else if (role === "system") parseKernelInput(system, extra);
  else if (role === "toolResult") parseKernelInput(result, extra);
}

export function validatePiSummary(extra: Record<string, unknown>, compaction: boolean) {
  if (extra.usage !== undefined) parseKernelInput(piUsage, extra.usage);
  if (extra.fromHook !== undefined) parseKernelInput(z.boolean(), extra.fromHook);
  if (compaction && extra.systemMessage !== undefined) {
    parseKernelInput(system.extend({ role: z.literal("system"), timestamp: num, content: z.union([
      text, z.array(z.object({ type: z.literal("text"), text })),
    ]) }), extra.systemMessage);
  }
}
