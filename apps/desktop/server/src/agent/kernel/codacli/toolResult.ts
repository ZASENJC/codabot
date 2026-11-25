import { z } from "zod";
import { kernelJsonSchema, prepareKernelToolResult } from "@coda/contracts/kernelEvent";
import type { HostToolResult } from "@coda/agent-kernel";
import { piUsage } from "../pi/audit";

// C3 由 details 保存宿主扩展；插件自己的同名字段总是再包一层，回读时只解一层。
const extraResult = z.strictObject({ codaHostToolResult: z.literal(1), details: kernelJsonSchema,
  usage: piUsage.optional(), structuredContent: kernelJsonSchema.optional() });

export function packHostToolResult(result: HostToolResult) {
  const details = result.details ?? null;
  const extended = result.usage !== undefined || result.structuredContent !== undefined
    || typeof details === "object" && details !== null && Object.hasOwn(details, "codaHostToolResult");
  return prepareKernelToolResult({
    content: result.content.map(part => part.type === "text" ? { type: "text", text: part.text } : part),
    details: extended ? { codaHostToolResult: 1, details,
      ...(result.usage === undefined ? {} : { usage: piUsage.parse(result.usage) }),
      ...(result.structuredContent === undefined ? {} : { structuredContent: result.structuredContent }) } : details,
    ...(result.isError === undefined ? {} : { isError: result.isError }),
  });
}

export function unpackHostToolResult(details: unknown): Pick<HostToolResult, "details" | "usage" | "structuredContent"> {
  if (!details || typeof details !== "object" || !Object.hasOwn(details, "codaHostToolResult")) return { details };
  const parsed = extraResult.safeParse(details);
  if (!parsed.success) return { details };
  const { codaHostToolResult: _version, ...result } = parsed.data;
  return result;
}
