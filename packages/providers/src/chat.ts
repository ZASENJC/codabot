import { z } from "zod";

export type ChatMessage = { role: "user" | "assistant"; content: string };
export type ChatWireProtocol = "openai-completions" | "openai-responses" | "anthropic-messages" | "google-generative-ai";

const probeTtlMs = 30 * 60 * 1000;
const maxProbeEntries = 1024;
// 只记录确认不支持的协议；成功记录不压过首选协议，首选变更后下一次排序即按新首选。
const chatProbeCache = new Map<string, {
  unsupported: Set<ChatWireProtocol>;
  expiresAt: number;
}>();

function readProbeEntry(key: string) {
  const entry = chatProbeCache.get(key);
  if (!entry) return undefined;
  if (entry.expiresAt <= Date.now()) {
    chatProbeCache.delete(key);
    return undefined;
  }
  return entry;
}

function writeProbeState(key: string, update: { verified?: ChatWireProtocol; unsupported?: ChatWireProtocol }) {
  const now = Date.now();
  const current = readProbeEntry(key) ?? { unsupported: new Set<ChatWireProtocol>(), expiresAt: now + probeTtlMs };
  if (update.verified) current.unsupported.delete(update.verified);
  if (update.unsupported) current.unsupported.add(update.unsupported);
  current.expiresAt = now + probeTtlMs;
  chatProbeCache.delete(key);
  if (chatProbeCache.size >= maxProbeEntries) {
    const oldest = chatProbeCache.keys().next().value;
    if (oldest !== undefined) chatProbeCache.delete(oldest);
  }
  chatProbeCache.set(key, current);
}

function resolveOrder(
  key: string,
  protocol: "auto" | ChatWireProtocol,
  preferredProtocol?: ChatWireProtocol,
  supportedProtocols?: readonly ChatWireProtocol[],
): ChatWireProtocol[] {
  if (protocol !== "auto") return [protocol];
  const preferred = preferredProtocol ?? "openai-completions";
  const declaredPrimary = supportedProtocols?.length
    ? (supportedProtocols.includes(preferred) ? preferred : supportedProtocols[0]!)
    : undefined;
  const basePrimary: ChatWireProtocol = declaredPrimary ?? preferred;
  const baseCandidates: ChatWireProtocol[] = supportedProtocols?.length
    ? [basePrimary, ...supportedProtocols.filter(item => item !== basePrimary)]
    : [basePrimary, basePrimary === "openai-responses" ? "openai-completions" : "openai-responses"];
  const cached = readProbeEntry(key);
  if (cached?.unsupported.has(basePrimary)) {
    const fallback = baseCandidates.slice(1).find(item => !cached.unsupported.has(item));
    if (fallback) return [fallback, ...baseCandidates.filter(item => item !== fallback)];
  }
  return baseCandidates;
}

async function readBoundedBytes(response: Response, limitBytes: number): Promise<Uint8Array> {
  const reader = response.body?.getReader();
  if (!reader) throw new Error("对话响应为空");
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (true) {
      const next = await reader.read();
      if (next.done) break;
      size += next.value.byteLength;
      if (size > limitBytes) throw new Error("对话响应过大");
      chunks.push(next.value);
    }
  } finally {
    await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
  const bytes = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return bytes;
}

function isTruthyHeader(value: string | null | undefined): boolean {
  const normalized = value?.trim().toLowerCase();
  return normalized === "1" || normalized === "true";
}

function parseGatewayError(rawBody: string, responseHeaders: Headers): {
  code: string;
  message: string;
  noCharge: boolean;
  retryAfterSeconds?: number;
} {
  let code = "";
  let message = "";
  let noCharge = isTruthyHeader(responseHeaders.get("x-coda-no-charge"))
    || isTruthyHeader(responseHeaders.get("x-partner-no-charge"));
  const rawRetryAfter = responseHeaders.get("retry-after")?.trim();
  const parsedRetryAfter = rawRetryAfter && /^\d{1,6}$/.test(rawRetryAfter) ? Number(rawRetryAfter) : undefined;
  const retryAfterSeconds = parsedRetryAfter !== undefined && Number.isSafeInteger(parsedRetryAfter) && parsedRetryAfter > 0
    ? parsedRetryAfter
    : undefined;
  try {
    const parsed = JSON.parse(rawBody) as {
      code?: unknown;
      message?: unknown;
      no_charge?: unknown;
      error?: {
        code?: unknown;
        message?: unknown;
        no_charge?: unknown;
        details?: Array<{ reason?: unknown; metadata?: Record<string, unknown> }>;
      };
    };
    const err = parsed?.error && typeof parsed.error === "object" ? parsed.error : undefined;
    if (typeof err?.code === "string") code = err.code.trim().toLowerCase();
    else if (typeof parsed?.code === "string") code = parsed.code.trim().toLowerCase();
    else if (Array.isArray(err?.details)) {
      const reason = err.details.find(item => typeof item?.reason === "string" && item.reason.trim())?.reason;
      if (typeof reason === "string") code = reason.trim().toLowerCase();
    }
    if (typeof err?.message === "string") message = err.message;
    else if (typeof parsed?.message === "string") message = parsed.message;
    if (err?.no_charge === true || parsed?.no_charge === true) noCharge = true;
    else if (Array.isArray(err?.details)) {
      if (err.details.some(item => item?.metadata?.no_charge === true || item?.metadata?.no_charge === "true" || item?.metadata?.no_charge === "1")) {
        noCharge = true;
      }
    }
  } catch {}
  const safeMessage = message
    .replace(/[\x00-\x1f\x7f-\x9f]/g, " ")
    .replace(/\bsk-[A-Za-z0-9_-]+\b/g, "[已隐藏]")
    .replace(/Bearer\s+\S+/gi, "[已隐藏]")
    .trim()
    .slice(0, 200);
  return { code, message: safeMessage, noCharge, ...(retryAfterSeconds ? { retryAfterSeconds } : {}) };
}

function isFallbackEligibleFailure(status: number, rawBody: string, responseHeaders: Headers, viaGateway: boolean): boolean {
  const { code, message, noCharge } = parseGatewayError(rawBody, responseHeaders);

  if (viaGateway) {
    if (code === "endpoint_not_supported" && noCharge) return true;
    if (status === 404 && code === "not_found") return true;
    return false;
  }
  if ([404, 405, 501].includes(status)) return true;
  if (status !== 400 && status !== 422) return false;
  if (code === "endpoint_not_supported" || code === "unsupported_endpoint") return true;
  if (/\b(?:context_length|maximum\s+context|too\s+many\s+tokens|content_policy|safety)\b/i.test(`${code} ${message}`)) return false;
  return /\b(?:responses?|chat\/completions|v1\/chat|v1\/responses|unsupported[_\s-]*(?:endpoint|protocol|api|parameter)|only\s+support(?:ed|s)?\s+(?:in|on|by)|unknown\s+(?:field|parameter)|unrecognized\s+request\s+argument|messages\s+is\s+required|input\s+is\s+required)\b/i.test(message);
}

function parseResponsesReply(rawJson: unknown): string {
  const parsed = z.object({
    output_text: z.string().max(500000).optional(),
    output: z.array(z.looseObject({
      type: z.string().optional(),
      content: z.array(z.looseObject({
        type: z.string().optional(),
        text: z.string().max(500000).optional(),
      })).optional(),
    })).optional(),
  }).parse(rawJson);
  if (parsed.output_text?.trim()) return parsed.output_text;
  const parts = (parsed.output ?? [])
    .filter(item => item.type === "message" || item.type === undefined)
    .flatMap(item => item.content ?? [])
    .filter(part => (part.type === "output_text" || part.type === "text") && typeof part.text === "string")
    .map(part => part.text!)
    .join("");
  return parts;
}

function parseAnthropicReply(rawJson: unknown): string {
  const parsed = z.object({
    content: z.array(z.looseObject({
      type: z.string().optional(),
      text: z.string().max(500000).optional(),
    })),
  }).parse(rawJson);
  return parsed.content
    .filter(part => part.type === "text" && typeof part.text === "string")
    .map(part => part.text!)
    .join("");
}

function parseGeminiReply(rawJson: unknown): string {
  const parsed = z.object({
    candidates: z.array(z.looseObject({
      content: z.looseObject({
        parts: z.array(z.looseObject({
          text: z.string().max(500000).optional(),
          thought: z.boolean().optional(),
        })).optional(),
      }).optional(),
    })).min(1),
  }).parse(rawJson);
  return (parsed.candidates[0]?.content?.parts ?? [])
    .filter(part => !part.thought && typeof part.text === "string")
    .map(part => part.text!)
    .join("");
}

// ACT: 轻量端先提供纯文本非流式协议；不启用 SDK 自动重试，未知结果由宿主持久记录。
export async function completeChat({
  apiUrl,
  apiKey,
  modelId,
  messages,
  requestId,
  protocol = "auto",
  preferredProtocol,
  supportedProtocols,
  scopeKey,
  viaGateway = true,
  onBeforeAttempt,
}: {
  apiUrl: string;
  apiKey: string;
  modelId: string;
  messages: ChatMessage[];
  requestId?: string;
  protocol?: "auto" | ChatWireProtocol;
  preferredProtocol?: ChatWireProtocol;
  supportedProtocols?: readonly ChatWireProtocol[];
  scopeKey?: string;
  viaGateway?: boolean;
  onBeforeAttempt?: (attempt: { protocol: ChatWireProtocol; requestId?: string; fallback: boolean }) => void;
}, signal: AbortSignal) {
  const cacheKey = `${scopeKey ?? new URL(apiUrl).origin}\0${modelId}`;
  const candidates = resolveOrder(cacheKey, protocol, preferredProtocol, supportedProtocols);

  for (let index = 0; index < candidates.length; index += 1) {
    signal.throwIfAborted();
    const current = candidates[index]!;
    const isFallback = index > 0;
    const attemptRequestId = requestId
      ? (isFallback ? `${requestId}:${current}` : requestId)
      : undefined;
    onBeforeAttempt?.({ protocol: current, requestId: attemptRequestId, fallback: isFallback });
    const path = current === "openai-responses"
      ? "/v1/responses"
      : current === "anthropic-messages"
        ? "/v1/messages"
        : current === "google-generative-ai"
          ? `/v1beta/models/${encodeURIComponent(modelId)}:generateContent`
          : "/v1/chat/completions";
    const body = current === "openai-responses"
      ? {
          model: modelId,
          input: messages.map(item => ({
            role: item.role,
            content: [{ type: item.role === "assistant" ? "output_text" : "input_text", text: item.content }],
          })),
          stream: false,
          store: false,
          max_output_tokens: 4096,
        }
      : current === "anthropic-messages"
        ? {
            model: modelId,
            messages: messages.map(item => ({ role: item.role, content: item.content })),
            stream: false,
            max_tokens: 4096,
          }
        : current === "google-generative-ai"
          ? {
              contents: messages.map(item => ({
                role: item.role === "assistant" ? "model" : "user",
                parts: [{ text: item.content }],
              })),
              generationConfig: { maxOutputTokens: 4096 },
            }
          : { model: modelId, messages, stream: false, max_tokens: 4096 };
    const headers: Record<string, string> = {
      "Content-Type": "application/json",
      ...(attemptRequestId ? { "Idempotency-Key": attemptRequestId } : {}),
    };
    if (current === "anthropic-messages") {
      headers["anthropic-version"] = "2023-06-01";
      headers["x-api-key"] = apiKey;
    } else if (current === "google-generative-ai") {
      headers["x-goog-api-key"] = apiKey;
    } else {
      headers.Authorization = `Bearer ${apiKey}`;
    }
    const response = await fetch(new URL(path, apiUrl), {
      method: "POST",
      headers,
      body: JSON.stringify(body),
      signal,
      redirect: "error",
    });
    if (!response.ok) {
      let rawErr = "";
      try {
        const errBytes = await readBoundedBytes(response, 16 * 1024);
        rawErr = new TextDecoder().decode(errBytes);
      } catch {
        await response.body?.cancel().catch(() => {});
      }
      if (index + 1 < candidates.length && !signal.aborted && isFallbackEligibleFailure(response.status, rawErr, response.headers, viaGateway)) {
        writeProbeState(cacheKey, { unsupported: current });
        continue;
      }
      const detail = parseGatewayError(rawErr, response.headers);
      throw Object.assign(new Error("对话请求未完成，请查询原记录；请勿重复发送"), {
        status: response.status,
        ...(detail.code ? { code: detail.code } : {}),
        ...(detail.message ? { upstreamMessage: detail.message } : {}),
        noCharge: detail.noCharge,
        ...(detail.retryAfterSeconds ? { retryAfterSeconds: detail.retryAfterSeconds } : {}),
      });
    }
    const bytes = await readBoundedBytes(response, 2 * 1024 * 1024);
    const decoded = JSON.parse(new TextDecoder().decode(bytes)) as unknown;
    const reply = current === "openai-responses"
      ? parseResponsesReply(decoded)
      : current === "anthropic-messages"
        ? parseAnthropicReply(decoded)
        : current === "google-generative-ai"
          ? parseGeminiReply(decoded)
          : z.object({ choices: z.array(z.object({ message: z.object({ content: z.string().max(500000) }) })).min(1) })
              .parse(decoded).choices[0]!.message.content;
    if (!reply.trim()) throw new Error("对话响应没有文本内容");
    writeProbeState(cacheKey, { verified: current });
    return reply;
  }

  throw new Error("对话请求未完成，请查询原记录；请勿重复发送");
}
