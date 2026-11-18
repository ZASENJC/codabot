import { createHash, randomUUID } from "node:crypto";
import type { Request } from "express";
import type { z } from "zod";
import { readResponseTextLimited } from "@coda/identity/oidc";
import { isValidTokenCount } from "@coda/billing";
import { maxSafeInt32 } from "./schemas";

// 上游错误原文只写服务端日志、不返回客户端：去掉控制字符，遮蔽疑似密钥与长令牌，截断到 300 字符。
function redactUpstreamMessage(raw: unknown) {
  if (typeof raw !== "string") return undefined;
  const text = raw
    .replace(/[\u0000-\u001f\u007f]+/g, " ")
    .replace(/\bBearer\s+[^\s"',;]+/gi, "Bearer ***")
    .replace(/\b(sk|pk|rk)-[A-Za-z0-9_-]{6,}/g, "$1-***")
    .replace(/([?&](?:key|token|api_key|access_token)=)[^&\s"']+/gi, "$1***")
    .replace(/[A-Za-z0-9_+/=-]{40,}/g, "***")
    .trim();
  return text ? text.slice(0, 300) : undefined;
}

export async function readUpstreamRejection(response: Response) {
  let body: Record<string, unknown> = {};
  try {
    const parsed = JSON.parse(await readResponseTextLimited(response)) as unknown;
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) body = parsed as Record<string, unknown>;
  } catch {
    await response.body?.cancel().catch(() => {});
  }
  const error = body.error && typeof body.error === "object" && !Array.isArray(body.error) ? body.error as Record<string, unknown> : body;
  const rawCode = error.code ?? body.code;
  const code = typeof rawCode === "string" && /^[a-z][a-z0-9_]{2,63}$/.test(rawCode) ? rawCode : undefined;
  const messageByCode: Record<string, string> = {
    invalid_request: "上游拒绝了请求参数",
    invalid_request_error: "上游拒绝了请求参数",
    task_plugin_hook_failed: "上游视频插件无法处理请求参数",
    model_not_found: "上游模型暂不可用",
    insufficient_quota: "上游账户额度不足",
  };
  const message = code ? messageByCode[code] : undefined;
  const upstreamMessage = redactUpstreamMessage(error.message ?? body.message);
  const noCharge = typeof error.no_charge === "boolean" ? error.no_charge
    : response.headers.get("x-partner-no-charge") === "true" ? true : undefined;
  const headerId = response.headers.get("x-oneapi-request-id")?.trim();
  const reasoningParameter = error.param === "reasoning_effort" || error.param === "reasoning.effort";
  const reasoningRejected = [400, 422].includes(response.status) && (code === "unsupported_reasoning_effort"
    || (reasoningParameter && ["unsupported_value", "unsupported_parameter", "invalid_value", "invalid_request_error"].includes(code ?? "")));
  return {
    ...(reasoningRejected ? { reasoningRejected: true } : {}),
    upstreamStatus: response.status,
    ...(noCharge !== undefined ? { noCharge } : {}),
    ...(code ? { code } : {}),
    ...(message ? { message } : {}),
    ...(upstreamMessage ? { upstreamMessage } : {}),
    ...(headerId && /^[A-Za-z0-9_.:-]{1,128}$/.test(headerId) ? { upstreamRequestId: headerId } : {}),
  };
}

export function parseRetryAfterHeader(raw?: string | null): number {
  const trimmed = raw?.trim() ?? "";
  if (/^\d+$/.test(trimmed)) return Math.min(Number(trimmed), Number.MAX_SAFE_INTEGER);
  const date = Date.parse(trimmed);
  return Number.isFinite(date) ? Math.max(0, Math.ceil((date - Date.now()) / 1000)) : 5;
}

export function upstreamUnavailable(status = 503, retryAfterHeader?: string | null) {
  return Object.assign(new Error("服务暂时不可用，请稍后再试"), {
    status,
    code: status === 429 ? "rate_limited" : "upstream_unavailable",
    upstreamNotAccepted: true,
    ...(status === 429 || retryAfterHeader ? { retryAfterSeconds: parseRetryAfterHeader(retryAfterHeader) } : {}),
  });
}

export function upstreamResponseError(status: number, rejectedMessage: string, retryAfterHeader?: string | null) {
  if (status === 401) return Object.assign(new Error("上游账号登录状态已失效，请重新登录"), { status: 401, code: "invalid_api_key" });
  if (status === 403) return Object.assign(new Error("上游账号无权执行该请求"), { status: 403, code: "upstream_forbidden" });
  if (status === 429) {
    return Object.assign(new Error("上游请求过于频繁，请稍后再试"), {
      status: 429,
      code: "rate_limited",
      retryAfterSeconds: parseRetryAfterHeader(retryAfterHeader),
    });
  }
  if (status >= 400 && status < 500) return Object.assign(new Error(rejectedMessage), { status: 400, code: "upstream_rejected" });
  // 上游明确返回 5xx 属于上游不可用，用 503；502 只留给上游响应无法解析，且 Cloudflare 会把源站 502/504 换成自己的错误页。
  return Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, code: "upstream_error", ...(retryAfterHeader ? { retryAfterSeconds: parseRetryAfterHeader(retryAfterHeader) } : {}) });
}

export function parseBodyOrThrow<T>(schema: z.ZodType<T>, rawBody: unknown, message = "请求参数格式无效"): T {
  const parsed = schema.safeParse(rawBody ?? {});
  if (!parsed.success) {
    throw Object.assign(new Error(parsed.error.issues[0]?.message || message), {
      status: 400,
      code: "invalid_request",
    });
  }
  return parsed.data;
}

export function canonicalizeValue(value: unknown): unknown {
  if (value === null || typeof value !== "object") return value;
  if (Array.isArray(value)) return value.map(canonicalizeValue);
  const rec = value as Record<string, unknown>;
  const sorted: Record<string, unknown> = {};
  for (const key of Object.keys(rec).sort()) {
    if (rec[key] !== undefined) {
      sorted[key] = canonicalizeValue(rec[key]);
    }
  }
  return sorted;
}

export function computeRequestHash(req: Request, modelId: string, body: Record<string, unknown>): string {
  const rawPath = (req.originalUrl || req.baseUrl || req.path || "").split("?")[0] || "";
  const normalizedBody: Record<string, unknown> = { ...body };
  delete normalizedBody.request_id;
  delete normalizedBody.requestId;
  delete normalizedBody.modelId;
  normalizedBody.model = modelId;
  const payload = canonicalizeValue({
    path: rawPath,
    modelId,
    body: normalizedBody,
  });
  return createHash("sha256").update(JSON.stringify(payload), "utf8").digest("hex");
}

export function containsHttpUrl(value: unknown): boolean {
  if (typeof value === "string") {
    const trimmed = value.trim().toLowerCase();
    return trimmed.startsWith("http://") || trimmed.startsWith("https://");
  }
  if (!value || typeof value !== "object") return false;
  if (Array.isArray(value)) return value.some(containsHttpUrl);
  return Object.values(value as Record<string, unknown>).some(containsHttpUrl);
}

export function hasRemoteMultimodalInput(value: unknown): boolean {
  if (!value || typeof value !== "object") return false;
  if (Array.isArray(value)) return value.some(hasRemoteMultimodalInput);
  const rec = value as Record<string, unknown>;
  const partType = typeof rec.type === "string" ? rec.type.trim().toLowerCase() : "";
  if (
    (partType && !["text", "input_text", "output_text", "function", "message", "reasoning", "function_call", "custom_tool_call", "function_call_output", "custom_tool_call_output"].includes(partType) && containsHttpUrl(rec)) ||
    containsHttpUrl(rec.image_url) ||
    containsHttpUrl(rec.video_url) ||
    containsHttpUrl(rec.audio_url) ||
    containsHttpUrl(rec.file_url) ||
    containsHttpUrl(rec.input_audio) ||
    containsHttpUrl(rec.input_video) ||
    containsHttpUrl(rec.input_image) ||
    containsHttpUrl(rec.file)
  ) {
    return true;
  }
  return Object.values(rec).some(hasRemoteMultimodalInput);
}

export function estimatePromptTokens(body: Record<string, unknown>, contextBudgetTokens = 32768, contextDeclared = false): number {
  const clone: Record<string, unknown> = { ...body };
  delete clone.model;
  delete clone.modelId;
  delete clone.max_tokens;
  delete clone.max_completion_tokens;
  delete clone.max_output_tokens;
  delete clone.stream;
  delete clone.stream_options;
  delete clone.store;
  delete clone.include;
  delete clone.truncation;
  delete clone.request_id;
  delete clone.requestId;
  delete clone.n;
  const rawBytes = Buffer.byteLength(JSON.stringify(clone), "utf8");
  const estimate = hasRemoteMultimodalInput(clone.messages ?? clone.input) ? Math.max(rawBytes, contextBudgetTokens) : Math.max(1, rawBytes);
  return Math.min(maxSafeInt32, contextDeclared ? Math.min(estimate, contextBudgetTokens) : estimate);
}

export function isUpstreamEndpointUnsupported(
  status: number,
  rejection: { code?: string; upstreamMessage?: string },
): boolean {
  const code = rejection.code ?? "";
  const msg = rejection.upstreamMessage ?? "";
  if (["endpoint_not_supported", "unsupported_endpoint", "not_implemented"].includes(code)) return true;
  if (code === "model_not_found" || code === "insufficient_quota" || code === "invalid_api_key") return false;
  if (status === 405 || status === 501) return true;
  if (status === 404) {
    return !/\bmodel\b.{0,32}\bnot\s+found\b/i.test(msg);
  }
  if (status === 400 || status === 422) {
    if (/\b(?:context_length|maximum\s+context|too\s+many\s+tokens|content_policy|safety)\b/i.test(`${code} ${msg}`)) return false;
    return /\b(?:responses?|chat\/completions|v1\/chat|v1\/responses|unsupported[_\s-]*(?:endpoint|protocol|api)|only\s+support(?:ed|s)?\s+(?:in|on|by)|not\s+supported\s+in\s+the\s+v1\/)\b/i.test(msg);
  }
  return false;
}

export function sanitizeResponsesReceipt(parsed: Record<string, unknown>): Record<string, unknown> {
  const rawOutput = Array.isArray(parsed.output) ? parsed.output : [];
  const output = rawOutput.flatMap<Record<string, unknown>>(item => {
    if (!item || typeof item !== "object" || Array.isArray(item)) return [];
    const entry = item as Record<string, unknown>;
    const type = typeof entry.type === "string" ? entry.type : "";
    if (type === "message") {
      const rawContent = Array.isArray(entry.content) ? entry.content : [];
      return [{
        ...(typeof entry.id === "string" ? { id: entry.id } : {}),
        type: "message",
        role: typeof entry.role === "string" ? entry.role : "assistant",
        status: typeof entry.status === "string" ? entry.status : "completed",
        ...(typeof entry.phase === "string" ? { phase: entry.phase } : {}),
        content: rawContent.flatMap<Record<string, unknown>>(part => {
          if (!part || typeof part !== "object" || Array.isArray(part)) return [];
          const p = part as Record<string, unknown>;
          const pType = typeof p.type === "string" ? p.type : "output_text";
          if (pType === "output_text" || pType === "text") {
            return [{ type: "output_text", text: typeof p.text === "string" ? p.text : "", annotations: [] }];
          }
          if (pType === "refusal") {
            return [{ type: "refusal", refusal: typeof p.refusal === "string" ? p.refusal : "" }];
          }
          return [];
        }),
      }];
    }
    if (type === "function_call" || type === "custom_tool_call") {
      return [{
        ...(typeof entry.id === "string" ? { id: entry.id } : {}),
        type,
        call_id: typeof entry.call_id === "string" ? entry.call_id : "",
        name: typeof entry.name === "string" ? entry.name : "",
        ...(type === "function_call"
          ? { arguments: typeof entry.arguments === "string" ? entry.arguments : "{}" }
          : { input: typeof entry.input === "string" ? entry.input : "" }),
        ...(typeof entry.namespace === "string" ? { namespace: entry.namespace } : {}),
        status: typeof entry.status === "string" ? entry.status : "completed",
      }];
    }
    if (type === "reasoning") {
      const summary = Array.isArray(entry.summary)
        ? entry.summary.flatMap(s => s && typeof s === "object" && typeof (s as { text?: unknown }).text === "string"
            ? [{ type: "summary_text", text: (s as { text: string }).text }]
            : [])
        : [];
      return [{
        ...(typeof entry.id === "string" ? { id: entry.id } : {}),
        type: "reasoning",
        summary,
        ...(typeof entry.encrypted_content === "string" ? { encrypted_content: entry.encrypted_content } : {}),
      }];
    }
    return [];
  });
  const rawUsage = (parsed.usage && typeof parsed.usage === "object" ? parsed.usage : undefined) as Record<string, unknown> | undefined;
  const usage = rawUsage && isValidTokenCount(rawUsage.input_tokens) && isValidTokenCount(rawUsage.output_tokens)
    ? {
        input_tokens: rawUsage.input_tokens,
        output_tokens: rawUsage.output_tokens,
        total_tokens: isValidTokenCount(rawUsage.total_tokens)
          ? rawUsage.total_tokens
          : (rawUsage.input_tokens as number) + (rawUsage.output_tokens as number),
        ...(rawUsage.input_tokens_details && typeof rawUsage.input_tokens_details === "object"
          ? { input_tokens_details: rawUsage.input_tokens_details }
          : {}),
        ...(rawUsage.output_tokens_details && typeof rawUsage.output_tokens_details === "object"
          ? { output_tokens_details: rawUsage.output_tokens_details }
          : {}),
      }
    : undefined;
  return {
    id: typeof parsed.id === "string" && parsed.id.trim() ? parsed.id.trim() : `resp_${randomUUID().replaceAll("-", "")}`,
    object: "response",
    created_at: typeof parsed.created_at === "number" && Number.isSafeInteger(parsed.created_at) ? parsed.created_at : Math.floor(Date.now() / 1000),
    model: typeof parsed.model === "string" ? parsed.model : "",
    status: typeof parsed.status === "string" ? parsed.status : "completed",
    ...(parsed.incomplete_details && typeof parsed.incomplete_details === "object" ? { incomplete_details: parsed.incomplete_details } : {}),
    output,
    ...(usage ? { usage } : {}),
  };
}

export function sanitizeChatCompletionReceipt(parsed: Record<string, unknown>): Record<string, unknown> {
  const rawChoices = Array.isArray(parsed.choices) ? parsed.choices : [];
  const choices = rawChoices.map((c, idx) => {
    const choice = (c && typeof c === "object" ? c : {}) as Record<string, unknown>;
    const msg = (choice.message && typeof choice.message === "object" ? choice.message : {}) as Record<string, unknown>;
    const cleanMsg: Record<string, unknown> = {
      role: typeof msg.role === "string" ? msg.role : "assistant",
      content: typeof msg.content === "string" || msg.content === null ? msg.content : "",
    };
    if (typeof msg.reasoning_content === "string") {
      cleanMsg.reasoning_content = msg.reasoning_content;
    }
    if (typeof msg.reasoning === "string") {
      cleanMsg.reasoning = msg.reasoning;
    }
    if (typeof msg.refusal === "string" || msg.refusal === null) {
      cleanMsg.refusal = msg.refusal;
    }
    if (Array.isArray(msg.tool_calls)) {
      cleanMsg.tool_calls = msg.tool_calls.map(tc => {
        const t = (tc && typeof tc === "object" ? tc : {}) as Record<string, unknown>;
        const fn = (t.function && typeof t.function === "object" ? t.function : {}) as Record<string, unknown>;
        return {
          ...(typeof t.id === "string" ? { id: t.id } : {}),
          type: typeof t.type === "string" ? t.type : "function",
          function: {
            name: typeof fn.name === "string" ? fn.name : "",
            arguments: typeof fn.arguments === "string" ? fn.arguments : "",
          },
        };
      });
    }
    return {
      index: typeof choice.index === "number" && Number.isSafeInteger(choice.index) ? choice.index : idx,
      message: cleanMsg,
      finish_reason: typeof choice.finish_reason === "string" ? choice.finish_reason : "stop",
    };
  });
  const rawUsage = (parsed.usage && typeof parsed.usage === "object" ? parsed.usage : undefined) as Record<string, unknown> | undefined;
  const usage = rawUsage && isValidTokenCount(rawUsage.prompt_tokens) && isValidTokenCount(rawUsage.completion_tokens)
    ? {
        prompt_tokens: rawUsage.prompt_tokens,
        completion_tokens: rawUsage.completion_tokens,
        total_tokens: isValidTokenCount(rawUsage.total_tokens)
          ? rawUsage.total_tokens
          : (rawUsage.prompt_tokens as number) + (rawUsage.completion_tokens as number),
      }
    : undefined;
  return {
    id: typeof parsed.id === "string" && parsed.id.trim() ? parsed.id.trim() : `chatcmpl-${randomUUID()}`,
    object: "chat.completion",
    created: typeof parsed.created === "number" && Number.isSafeInteger(parsed.created) ? parsed.created : Math.floor(Date.now() / 1000),
    model: typeof parsed.model === "string" ? parsed.model : "",
    choices,
    ...(usage ? { usage } : {}),
  };
}

export function normalizeRequestId(req: Request, bodyRequestId?: unknown): string {
  const headerId = req.get("idempotency-key") || req.get("x-request-id");
  const candidate = typeof headerId === "string" && headerId.trim()
    ? headerId.trim()
    : typeof bodyRequestId === "string" && bodyRequestId.trim()
      ? bodyRequestId.trim()
      : randomUUID();
  if (candidate.length > 128 || !/^[A-Za-z0-9_.:-]+$/.test(candidate)) {
    throw Object.assign(new Error("requestId 格式无效"), { status: 400, code: "invalid_request_id" });
  }
  return candidate;
}
