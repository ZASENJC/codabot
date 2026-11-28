import { randomUUID } from "node:crypto";
import { getAgentImageReference, saveAgentImage, type AgentImageReference } from "@/agent/runtime/imageAttachments";
import { z } from "zod";
import { kernelJsonSchema, prepareKernelToolResult } from "@coda/contracts/kernelEvent";
import type { HostToolResult } from "@coda/agent-kernel";
import { redactSecrets, redactToolOutput } from "@/utils/mcp/redaction";
import { usageSchema } from "../usage";

// C3 由 details 保存宿主扩展；插件自己的同名字段总是再包一层，回读时只解一层。
const extraResult = z.strictObject({ codaHostToolResult: z.literal(1), details: kernelJsonSchema,
  usage: usageSchema.optional(), structuredContent: kernelJsonSchema.optional(),
  images: z.array(z.strictObject({ index: z.int().nonnegative(), reference: z.unknown() })).max(1024).optional() });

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

type SavedImage = { index: number; reference: AgentImageReference };

export async function packFinalToolResult(cwd: string, value: HostToolResult, signal: AbortSignal) {
  if (!value.content.some(part => part.type === "image")) return packHostToolResult(value);
  const content: HostToolResult["content"] = [];
  const images: SavedImage[] = [];
  const observation = randomUUID();
  for (const [index, part] of value.content.entries()) {
    // 只有图片要存为附件；文字与 codaKernel/1.1 媒体引用（只含工作区路径）原样交给内核核对。
    if (part.type !== "image") { content.push(part); continue; }
    const saved = await saveAgentImage(cwd, part, `tool:${observation}:${index}`, signal);
    content.push({ type: "text", text: saved.text });
    images.push({ index, reference: saved.codaImage });
  }
  // 与 pi 的 afterToolCall 一致：正文已改成附件引用，原 structuredContent 仍可能携带整张图。
  return packResult({ ...value, content, structuredContent: undefined }, images);
}

export function packHostToolResult(value: HostToolResult) { return packResult(value); }

function packResult(value: HostToolResult, images?: SavedImage[]) {
  const result = prepareHostToolResult(value);
  const details = result.details;
  const extended = images !== undefined || result.usage !== undefined
    || typeof details === "object" && details !== null && Object.hasOwn(details, "codaHostToolResult");
  try {
    // pi 的 afterToolCall 替换正文后只保存 content。旧信封仍按原格式解包。
    if (result.structuredContent !== undefined) kernelJsonSchema.parse(result.structuredContent);
    return prepareKernelToolResult({
      content: result.content.map(part => part.type === "text" ? { type: "text", text: part.text } : part),
      details: extended ? { codaHostToolResult: 1, details, ...(images ? { images } : {}),
        ...(result.usage === undefined ? {} : { usage: usageSchema.parse(result.usage) }) } : details,
      ...(result.isError === undefined ? {} : { isError: result.isError }),
    });
  } catch {
    throw new InvalidHostToolResult("工具结果格式无效，请检查返回的内容块、用量和结构化数据是否符合工具契约。");
  }
}

export function unpackHostToolResult(details: unknown, content?: HostToolResult["content"]): Partial<HostToolResult> {
  if (!details || typeof details !== "object" || !Object.hasOwn(details, "codaHostToolResult")) return { details };
  const parsed = extraResult.safeParse(details);
  if (!parsed.success) return { details };
  const { codaHostToolResult: _version, images, ...result } = parsed.data;
  if (!images || !content) return result;
  const restored = [...content];
  for (const { index, reference } of images) {
    const part = restored[index];
    if (part?.type !== "text" || "codaImage" in part) throw new Error("历史工具图片引用位置无效");
    const saved = { ...part, codaImage: reference };
    if (!getAgentImageReference(saved)) throw new Error("历史工具图片附件引用无效");
    restored[index] = saved;
  }
  return { ...result, content: restored };
}
