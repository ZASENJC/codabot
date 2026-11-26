import type { AiAssistantMessage, AiContext, AiMessage, AiModel, AiSystemMessage, AiToolCall, AiTranscriptContext } from "@coda/contracts/ai";
import { getCurrentAiTools, type AiDriverRequest } from "@coda/server-kit/ai";

export type DriverProtocol = "openai-completions" | "openai-responses" | "anthropic-messages";
export type DriverModel = AiModel<DriverProtocol>;

export function normalizeModelContext(input: AiContext): AiTranscriptContext {
  if (!input.systemPrompt && !input.tools?.length) return { messages: input.messages };
  return { messages: [{ role: "system", content: input.systemPrompt ?? "", timestamp: 0,
    ...(input.tools?.length ? { toolsAdded: input.tools } : {}) }, ...input.messages] };
}

function systemContent(message: AiSystemMessage): string {
  return typeof message.content === "string" ? message.content : message.content.map(block => block.text).join("\n");
}

function systemText(message: AiSystemMessage): string {
  return [systemContent(message), ...Object.values(message.sections ?? {})].filter(Boolean).join("\n\n");
}

function messageTokens(message: AiMessage): number {
  const estimate = (chars: number) => Math.ceil(chars / 3.5);
  if (message.role === "system") return estimate(systemText(message).length)
    + (message.toolsAdded?.length ? estimate(JSON.stringify(message.toolsAdded).length) : 0)
    + (message.toolsRemoved?.length ? estimate(JSON.stringify(message.toolsRemoved).length) : 0);
  if (typeof message.content === "string") return estimate(message.content.length);
  let chars = 0;
  for (const part of message.content) {
    switch (part.type) {
      case "text": chars += part.text.length; break;
      case "image": chars += 4800; break;
      case "thinking": chars += part.thinking.length; break;
      case "toolCall": chars += part.name.length + JSON.stringify(part.arguments).length; break;
    }
  }
  return estimate(chars);
}

// 传输输出上限按原始 transcript 估算。系统段落折叠、外部签名剔除及补全工具结果均发生在其后。
export function outputLimit(request: AiDriverRequest, _projected?: AiTranscriptContext): number {
  const { contextWindow, maxOutputTokens } = request.configured.model;
  if (contextWindow <= 0) return Math.max(1, maxOutputTokens);
  const { messages } = normalizeModelContext(request.context);
  let latest = -Infinity;
  let start = 0;
  let tokens = 0;
  for (const [i, message] of messages.entries()) {
    if (message.role === "assistant" && message.timestamp >= latest && !["aborted", "error"].includes(message.stopReason)) {
      const u = message.usage;
      const used = u.totalTokens || u.input + u.output + u.cacheRead + u.cacheWrite;
      if (used > 0) { start = i + 1; tokens = used; }
    }
    latest = Math.max(latest, message.timestamp);
  }
  for (let i = start; i < messages.length; i++) tokens += messageTokens(messages[i]!);
  return Math.min(maxOutputTokens, Math.max(1, contextWindow - tokens - 4096));
}

export function cleanText(text: string): string {
  return text.replace(/[\ud800-\udfff]/gu, "");
}

// 历史里存有按此散列缩短的调用 ID，重放时必须得到相同标识。
export function shortId(text: string): string {
  let a = 0xdeadbeef, b = 0x41c6ce57;
  for (let i = 0; i < text.length; i++) {
    const ch = text.charCodeAt(i);
    a = Math.imul(a ^ ch, 2654435761);
    b = Math.imul(b ^ ch, 1597334677);
  }
  const mix = (x: number, y: number) => Math.imul(x ^ (x >>> 16), 2246822507) ^ Math.imul(y ^ (y >>> 13), 3266489909);
  a = mix(a, b); b = mix(b, a);
  return (b >>> 0).toString(36) + (a >>> 0).toString(36);
}

function foreignCallId(id: string, protocol: string): string {
  const safe = (s: string) => s.replace(/[^a-zA-Z0-9_-]/g, "_");
  if (protocol === "anthropic-messages") return safe(id).slice(0, 64);
  if (protocol === "openai-responses") return safe(id).slice(0, 64).replace(/_+$/, "");
  const split = id.indexOf("|");
  if (split < 0) return id;
  const call = safe(id.slice(0, split)), item = safe(id.slice(split + 1));
  const joined = item ? `${call}_${item}` : call;
  if (joined.length <= 40) return joined;
  const hash = shortId(id).slice(0, 8);
  return `${call.slice(0, 39 - hash.length)}_${hash}`;
}

function assistantContent(message: AiAssistantMessage, model: DriverModel, ids: Map<string, string>): AiAssistantMessage["content"] {
  const same = message.api === model.api && message.provider === model.provider && message.model === model.id;
  const content: AiAssistantMessage["content"] = [];
  for (const part of message.content ?? []) {
    if (part.type === "thinking") {
      if (same && (part.thinking.trim() || part.redacted || part.thinkingSignature)) content.push(part);
    } else if (same) content.push(part);
    else if (part.type === "text") content.push({ type: "text", text: part.text });
    else {
      const { thoughtSignature, ...call } = part;
      const id = foreignCallId(call.id, model.api);
      if (id !== call.id) ids.set(call.id, id);
      content.push({ ...call, id });
    }
  }
  return content;
}

export function projectContext(input: AiContext, model: DriverModel): AiTranscriptContext {
  const { messages } = normalizeModelContext(input);
  const system = messages.filter(m => m.role === "system");
  const result: AiMessage[] = [];
  if (system.length) {
    const sections = new Map<string, string>();
    for (const row of system) for (const [key, value] of Object.entries(row.sections ?? {})) {
      if (value === null) sections.delete(key); else sections.set(key, value);
    }
    const tools = getCurrentAiTools(messages);
    result.push({ role: "system", timestamp: system[0]!.timestamp,
      content: [...system.map(systemContent), ...sections.values()].filter(Boolean).join("\n\n"), ...(tools.length ? { toolsAdded: tools } : {}) });
  }
  const ids = new Map<string, string>();
  let pending: AiToolCall[] = [];
  const answered = new Set<string>();
  function finishTools() {
    for (const call of pending) if (!answered.has(call.id)) result.push({ role: "toolResult", toolName: call.name, toolCallId: call.id,
      isError: true, content: [{ type: "text", text: "No result provided" }], timestamp: Date.now() });
    pending = []; answered.clear();
  }
  for (const row of messages) {
    if (row.role === "system") continue;
    if (row.role === "toolResult") {
      const id = ids.get(row.toolCallId) ?? row.toolCallId;
      answered.add(id); result.push({ ...row, toolCallId: id, content: row.content ?? [] });
      continue;
    }
    finishTools();
    if (row.role === "user") result.push({ ...row, content: row.content ?? [] });
    else if (row.stopReason !== "error" && row.stopReason !== "aborted") {
      const content = assistantContent(row, model, ids);
      pending = content.filter(part => part.type === "toolCall");
      result.push({ ...row, content });
    }
  }
  finishTools();
  return { messages: result };
}

export function repairStrings(text: string): string {
  // 仅修复字符串内部的控制字符和无效反斜杠。完整参数仍须解析成 JSON 对象。
  return text.replace(/"(?:\\[\s\S]|[^"\\])*"/g, token => token.replace(/\\(?:u[\da-fA-F]{4}|["\\/bfnrt])|\\|[\u0000-\u001f]/g,
    part => part.length > 1 ? part : JSON.stringify(part).slice(1, -1)));
}

export function finalArgs(text: string): Pick<AiToolCall, "arguments" | "argumentsError"> {
  if (!text.trim()) return { arguments: {} };
  try {
    const value = JSON.parse(repairStrings(text));
    if (!value || Array.isArray(value) || typeof value !== "object") throw new Error("Tool arguments must be a JSON object");
    return { arguments: value };
  } catch (error) {
    return { arguments: {}, argumentsError: `${error instanceof Error ? error.message : String(error)}\n\nReceived arguments:\n${text}` };
  }
}
