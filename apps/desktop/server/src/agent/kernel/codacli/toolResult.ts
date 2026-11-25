import { z } from "zod";
import { kernelJsonSchema, prepareKernelToolResult } from "@coda/contracts/kernelEvent";
import type { HostToolResult } from "@coda/agent-kernel";
import { redactSecrets, redactToolOutput } from "@/utils/mcp/redaction";
import { piUsage } from "../pi/audit";

// C3 由 details 保存宿主扩展；插件自己的同名字段总是再包一层，回读时只解一层。
const extraResult = z.strictObject({ codaHostToolResult: z.literal(1), details: kernelJsonSchema,
  usage: piUsage.optional(), structuredContent: kernelJsonSchema.optional() });

export class InvalidHostToolResult extends Error {}

/** 对齐 pi 写盘时的 JSON 表示。先取快照，避免脱敏递归把 Date 等带 toJSON 的对象拆空。 */
export function prepareHostToolResult(result: HostToolResult): HostToolResult {
  try {
    const data = JSON.parse(JSON.stringify({ details: result.details, structuredContent: result.structuredContent })) as
      Pick<HostToolResult, "details" | "structuredContent">;
    if ((result.details !== undefined && !Object.hasOwn(data, "details"))
      || (result.structuredContent !== undefined && !Object.hasOwn(data, "structuredContent"))) throw new TypeError();
    const redacted = redactToolOutput({ ...result, details: data.details ?? null });
    return { ...redacted, structuredContent: data.structuredContent === undefined ? undefined
      : redactSecrets(data.structuredContent) as HostToolResult["structuredContent"] };
  } catch {
    throw new InvalidHostToolResult("工具返回的结构化数据无法保存为 JSON，请检查是否包含循环引用、BigInt 或无法序列化的属性。");
  }
}

export function packHostToolResult(value: HostToolResult) {
  const result = prepareHostToolResult(value);
  const details = result.details;
  const extended = result.usage !== undefined || result.structuredContent !== undefined
    || typeof details === "object" && details !== null && Object.hasOwn(details, "codaHostToolResult");
  try {
    return prepareKernelToolResult({
      content: result.content.map(part => part.type === "text" ? { type: "text", text: part.text } : part),
      details: extended ? { codaHostToolResult: 1, details,
        ...(result.usage === undefined ? {} : { usage: piUsage.parse(result.usage) }),
        ...(result.structuredContent === undefined ? {} : { structuredContent: result.structuredContent }) } : details,
      ...(result.isError === undefined ? {} : { isError: result.isError }),
    });
  } catch {
    throw new InvalidHostToolResult("工具结果格式无效，请检查返回的内容块、用量和结构化数据是否符合工具契约。");
  }
}

export function unpackHostToolResult(details: unknown): Pick<HostToolResult, "details" | "usage" | "structuredContent"> {
  if (!details || typeof details !== "object" || !Object.hasOwn(details, "codaHostToolResult")) return { details };
  const parsed = extraResult.safeParse(details);
  if (!parsed.success) return { details };
  const { codaHostToolResult: _version, ...result } = parsed.data;
  return result;
}
