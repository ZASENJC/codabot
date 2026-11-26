import type { AiThinkingContent, AiToolCall } from "@coda/contracts/ai";

// 顺序也是增量同时带多个推理字段时的优先级。
export const reasoningFields = ["reasoning_content", "reasoning", "reasoning_text"] as const;

type ReasoningDetail = {
  id?: string | null;
  format?: string;
  index?: number;
} & (
  | { type: "reasoning.text"; text: string; signature?: string | null }
  | { type: "reasoning.summary"; summary: string }
  | { type: "reasoning.encrypted"; data: string }
);

export function isReasoningDetail(value: unknown): value is ReasoningDetail {
  if (!value || typeof value !== "object" || Array.isArray(value)) return false;
  const data = value as Record<string, unknown>;
  if (data.id != null && typeof data.id !== "string") return false;
  if (data.format !== undefined && typeof data.format !== "string") return false;
  if (data.index !== undefined && typeof data.index !== "number") return false;
  switch (data.type) {
    case "reasoning.text": return typeof data.text === "string" && (data.signature == null || typeof data.signature === "string");
    case "reasoning.summary": return typeof data.summary === "string";
    case "reasoning.encrypted": return typeof data.data === "string";
    default: return false;
  }
}

export function appendReasoningDetail(details: ReasoningDetail[], next: ReasoningDetail): void {
  const previous = details.at(-1);
  if (previous?.type === "reasoning.text" && next.type === "reasoning.text") {
    previous.text += next.text;
    previous.signature ||= next.signature;
  } else if (previous?.type === "reasoning.summary" && next.type === "reasoning.summary") {
    previous.summary += next.summary;
  } else {
    details.push({ ...next });
    return;
  }
  previous.id ??= next.id;
  previous.format ||= next.format;
  previous.index ??= next.index;
}

function readSignature(value?: string): unknown {
  if (!value || (value.trimStart()[0] !== "[" && value.trimStart()[0] !== "{")) return;
  try { return JSON.parse(value); } catch { return undefined; }
}

export function replayReasoning(thinking: AiThinkingContent[], calls: AiToolCall[]): Record<string, unknown> {
  for (const block of thinking) {
    const details = readSignature(block.thinkingSignature);
    if (Array.isArray(details) && details.length && details.every(isReasoningDetail)) return { reasoning_details: details };
  }
  const legacy = calls.map(call => readSignature(call.thoughtSignature)).filter(detail =>
    isReasoningDetail(detail) && detail.type === "reasoning.encrypted" && detail.id && detail.data);
  if (legacy.length) return { reasoning_details: legacy };
  const visible = thinking.filter(block => block.thinking.trim().length > 0);
  const key = reasoningFields.find(field => field === visible[0]?.thinkingSignature);
  return key ? { [key]: visible.map(block => block.thinking).join("\n") } : {};
}

export type { ReasoningDetail };
