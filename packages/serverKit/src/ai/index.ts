import { anthropicMessagesApi } from "@earendil-works/pi-ai/api/anthropic-messages.lazy";
import { openAICompletionsApi } from "@earendil-works/pi-ai/api/openai-completions.lazy";
import { openAIResponsesApi } from "@earendil-works/pi-ai/api/openai-responses.lazy";
import { DEEPSEEK_MODELS } from "@earendil-works/pi-ai/providers/deepseek.models";
import { MINIMAX_MODELS } from "@earendil-works/pi-ai/providers/minimax.models";
import { MOONSHOTAI_MODELS } from "@earendil-works/pi-ai/providers/moonshotai.models";
import { OPENAI_CODEX_MODELS } from "@earendil-works/pi-ai/providers/openai-codex.models";
import { OPENAI_MODELS } from "@earendil-works/pi-ai/providers/openai.models";
import { QWEN_TOKEN_PLAN_MODELS } from "@earendil-works/pi-ai/providers/qwen-token-plan.models";
import { XAI_MODELS } from "@earendil-works/pi-ai/providers/xai.models";
import { XIAOMI_MODELS } from "@earendil-works/pi-ai/providers/xiaomi.models";
import { ZAI_MODELS } from "@earendil-works/pi-ai/providers/zai.models";
import type { convertMessages } from "@earendil-works/pi-ai/api/openai-completions";
import {
  createAssistantMessageEventStream,
  normalizeContext,
  type AssistantMessage,
  type AssistantMessageEvent,
  type Context,
  type Message,
  type Model,
  type OpenAIResponsesCompat,
  type SimpleStreamOptions,
  type ThinkingLevel,
  type TranscriptContext,
} from "@earendil-works/pi-ai";
import { z } from "zod";
import { createModelRetry } from "./modelRetry";
export { createModelRetry, type ModelRetryUpdate } from "./modelRetry";
import { Readable } from "node:stream";
import type { Dispatcher } from "undici/index.js";
import { createFileTransport, FileRequestLimitError, getUnsupportedFileText, type FileProvider } from "./files";
import { getRequestFiles, getRequestFileReferences, type RequestFile } from "./requestFiles";

export { createFileTransport, FileRequestLimitError, getUnsupportedFileText, type FileProvider, getRequestFiles, getRequestFileReferences, type RequestFile };

export type AiConfiguration = {
  provider: { apiKey: string; maxRequestImageBytes?: number; maxRequestBytes?: number };
  // reasoning：本次请求选定的思考强度（off、low…max、ultra），不传则不带推理参数、由上游按模型默认处理；maxOutputTokens 即请求的 max_tokens。
  model: { id: string; label: string; contextWindow: number; maxOutputTokens: number; reasoning?: string };
  baseUrl: string;
};

export type OpenAiWireProtocol = "openai-completions" | "openai-responses";
export type OpenAiProtocolMode = "auto" | OpenAiWireProtocol;

export type ResolvedAiReference = { dataType: "STRING" | "IMAGE" | "VIDEO" | "FILE"; value: string };

// 显式协议兼容参数不依赖模型名称或内置目录；Responses 配置与 DeepSeek Harness 的 OpenAIResponsesCompat 对齐。
export const openAiCompat: Parameters<typeof convertMessages>[2] = {
  supportsStore: false,
  supportsDeveloperRole: true,
  supportsReasoningEffort: false,
  supportsUsageInStreaming: true,
  supportsFinishReason: true,
  maxTokensField: "max_tokens",
  requiresToolResultName: false,
  requiresAssistantAfterToolResult: false,
  requiresThinkingAsText: false,
  requiresReasoningContentOnAssistantMessages: false,
  thinkingFormat: "openai",
  openRouterRouting: {},
  vercelGatewayRouting: {},
  chatTemplateKwargs: {},
  chatTemplateArgs: {},
  zaiToolStream: false,
  supportsThinkingTokenBudget: false,
  thinkingTokenBudgetField: undefined,
  supportsStrictMode: false,
  supportsOpenAIGrammarTools: false,
  cacheControlFormat: undefined,
  sendSessionAffinityHeaders: false,
  sessionAffinityFormat: "openai",
  supportsLongCacheRetention: false,
  vllmPriority: undefined,
};

export const openAiResponsesCompat: OpenAIResponsesCompat = {
  supportsDeveloperRole: true,
  supportsMidConvoSystemMessages: false,
  sessionAffinityFormat: "openai",
  supportsLongCacheRetention: false,
  supportsStrictMode: false,
  supportsOpenAIGrammarTools: false,
  supportsAdditionalTools: false,
  supportsToolSearch: false,
  supportsExplicitPromptCacheMode: false,
  supportsMidConvoEffort: false,
  supportsMaxOutputTokens: true,
};

const protocolProbeTtlMs = 30 * 60 * 1000;
const maxProtocolProbeEntries = 2048;

// 只记录确认不支持的协议；成功记录不压过首选协议，首选（含 SSO 管理员设置）变更后下一次排序即按新首选。
type ProtocolProbeEntry = {
  unsupported: Set<OpenAiWireProtocol>;
  expiresAt: number;
};

const protocolProbeCache = new Map<string, ProtocolProbeEntry>();
let officialProtocolIndex: Map<string, OpenAiWireProtocol> | undefined;

// 依据 pi-ai 官方供应商目录识别模型原生协议偏好；未收录时仅对明确 codex 模型偏好 responses，其余默认 completions。
export function preferredOpenAiProtocol(modelId: string): OpenAiWireProtocol {
  if (!officialProtocolIndex) {
    officialProtocolIndex = new Map();
    const catalogs = [
      OPENAI_MODELS, OPENAI_CODEX_MODELS, XAI_MODELS, DEEPSEEK_MODELS,
      QWEN_TOKEN_PLAN_MODELS, MOONSHOTAI_MODELS, ZAI_MODELS, MINIMAX_MODELS, XIAOMI_MODELS,
    ] as unknown as Record<string, { id: string; api: string }>[];
    for (const catalog of catalogs) {
      for (const entry of Object.values(catalog)) {
        const key = entry.id.toLowerCase();
        if (officialProtocolIndex.has(key)) continue;
        if (entry.api.endsWith("responses")) {
          officialProtocolIndex.set(key, "openai-responses");
        } else if (entry.api === "openai-completions") {
          officialProtocolIndex.set(key, "openai-completions");
        }
      }
    }
  }
  const normalized = modelId.split("@")[0]!.trim().toLowerCase();
  const tail = normalized.slice(normalized.lastIndexOf("/") + 1);
  const matched = officialProtocolIndex.get(normalized) ?? officialProtocolIndex.get(tail);
  if (matched) return matched;
  if (/(?:^|\/|-)codex(?:$|\/|-)/i.test(normalized) || /^gpt-[56](?:[.-]|$)/i.test(tail)) {
    return "openai-responses";
  }
  return "openai-completions";
}

function readProtocolProbe(cacheKey: string): ProtocolProbeEntry | undefined {
  const entry = protocolProbeCache.get(cacheKey);
  if (!entry) return undefined;
  if (entry.expiresAt <= Date.now()) {
    protocolProbeCache.delete(cacheKey);
    return undefined;
  }
  return entry;
}

export function recordOpenAiProtocolOutcome(
  scopeKey: string,
  modelId: string,
  outcome: { verified?: OpenAiWireProtocol; unsupported?: OpenAiWireProtocol },
) {
  if (!scopeKey || !modelId) return;
  const cacheKey = `${scopeKey}\0${modelId}`;
  const now = Date.now();
  const current = readProtocolProbe(cacheKey) ?? {
    unsupported: new Set<OpenAiWireProtocol>(),
    expiresAt: now + protocolProbeTtlMs,
  };
  if (outcome.verified) current.unsupported.delete(outcome.verified);
  if (outcome.unsupported) current.unsupported.add(outcome.unsupported);
  current.expiresAt = now + protocolProbeTtlMs;
  protocolProbeCache.delete(cacheKey);
  if (protocolProbeCache.size >= maxProtocolProbeEntries) {
    const oldest = protocolProbeCache.keys().next().value;
    if (oldest !== undefined) protocolProbeCache.delete(oldest);
  }
  protocolProbeCache.set(cacheKey, current);
}

export function resolveOpenAiProtocolOrder(input: {
  scopeKey: string;
  modelId: string;
  protocol?: OpenAiProtocolMode;
  preferredProtocol?: OpenAiWireProtocol;
  supportedProtocols?: readonly OpenAiWireProtocol[];
}): OpenAiWireProtocol[] {
  const mode = input.protocol ?? "auto";
  if (mode !== "auto") return [mode];
  const declared = input.supportedProtocols?.filter(
    (item): item is OpenAiWireProtocol => item === "openai-completions" || item === "openai-responses",
  );
  const preferred = input.preferredProtocol ?? preferredOpenAiProtocol(input.modelId);
  const declaredPrimary = declared?.length
    ? (declared.includes(preferred) ? preferred : declared[0]!)
    : undefined;
  const basePrimary: OpenAiWireProtocol = declaredPrimary ?? preferred;
  const baseCandidates: OpenAiWireProtocol[] = declared?.length
    ? [basePrimary, ...declared.filter(item => item !== basePrimary)]
    : [basePrimary, basePrimary === "openai-responses" ? "openai-completions" : "openai-responses"];
  const cached = input.scopeKey && input.modelId ? readProtocolProbe(`${input.scopeKey}\0${input.modelId}`) : undefined;
  if (cached?.unsupported.has(basePrimary)) {
    const fallback = baseCandidates.slice(1).find(item => !cached.unsupported.has(item));
    if (fallback) return [fallback, ...baseCandidates.filter(item => item !== fallback)];
  }
  return baseCandidates;
}
export const aiReferenceSchema = z.discriminatedUnion("dataType", [
  z.object({ dataType: z.literal("STRING"), value: z.string().max(1000000) }),
  z.object({ dataType: z.literal("IMAGE"), value: z.object({ url: z.string().min(1).max(4096), mimeType: z.string().startsWith("image/") }) }),
  z.object({ dataType: z.literal("VIDEO"), value: z.object({ url: z.string().min(1).max(4096), mimeType: z.string().startsWith("video/") }) }),
  z.object({ dataType: z.literal("FILE"), value: z.object({ url: z.string().min(1).max(4096), mimeType: z.string().min(1).max(128) }) }),
]);

const textPart = z.object({ type: z.literal("text"), text: z.string(), textSignature: z.string().optional() });
const imagePart = z.object({ type: z.literal("image"), data: z.string(), mimeType: z.string().startsWith("image/") });
const messageSchema: z.ZodType<Message> = z.discriminatedUnion("role", [
  z.object({
    role: z.literal("user"), content: z.union([z.string(), z.array(z.union([textPart, imagePart])).max(1000)]),
    timestamp: z.number().nonnegative(),
  }),
  z.looseObject({
    role: z.literal("assistant"),
    content: z.array(z.discriminatedUnion("type", [
      textPart,
      z.object({ type: z.literal("thinking"), thinking: z.string(), thinkingSignature: z.string().optional(), redacted: z.boolean().optional() }),
      z.object({
        type: z.literal("toolCall"), id: z.string().min(1), name: z.string().min(1), arguments: z.record(z.string(), z.json()),
        thoughtSignature: z.string().optional(), namespace: z.string().optional(),
      }),
    ])).max(1000),
    api: z.string().min(1), provider: z.string().min(1), model: z.string().min(1), timestamp: z.number().nonnegative(),
    stopReason: z.enum(["pending", "stop", "length", "toolUse", "error", "aborted", "deferred"]),
    usage: z.looseObject({
      input: z.number().nonnegative(), output: z.number().nonnegative(), cacheRead: z.number().nonnegative(), cacheWrite: z.number().nonnegative(),
      totalTokens: z.number().nonnegative(),
      cost: z.object({ input: z.number(), output: z.number(), cacheRead: z.number(), cacheWrite: z.number(), total: z.number() }),
    }),
  }),
  z.looseObject({
    role: z.literal("toolResult"), toolCallId: z.string().min(1), toolName: z.string().min(1),
    content: z.array(z.union([textPart, imagePart])).max(1000), isError: z.boolean(), timestamp: z.number().nonnegative(),
  }),
]);

export const aiContextSchema: z.ZodType<Context> = z.object({
  systemPrompt: z.string().max(100000).optional(),
  messages: z.array(messageSchema).min(1).max(2000),
  tools: z.array(z.object({
    name: z.string().regex(/^[a-zA-Z0-9_-]{1,64}$/),
    description: z.string().min(1).max(10000),
    parameters: z.record(z.string(), z.json()).refine(value => value.type === "object" && JSON.stringify(value).length <= 100000, "工具参数必须是 JSON 对象结构，且不超过 100 KB"),
    constrainedSampling: z.union([
      z.literal(false),
      z.object({ type: z.literal("json_schema"), strict: z.enum(["prefer", "require"]) }),
      z.object({ type: z.literal("grammar"), variants: z.object({ openai_lark: z.string().optional(), openai_regex: z.string().optional() }) }),
    ]).optional(),
  })).max(128).refine(tools => new Set(tools.map(tool => tool.name)).size === tools.length, "工具名称不能重复").optional(),
}).refine(context => Buffer.byteLength(JSON.stringify(context)) <= 8000000, "模型上下文不能超过 8 MB");

export function referenceContent(protocol: string, prompt: string, references: ResolvedAiReference[], referenceOffset = 0) {
  const textPart = (text: string) => ({ type: protocol === "openai-responses" ? "input_text" : "text", text });
  const content: object[] = [textPart(prompt)];
  references.forEach((item, index) => {
    content.push(textPart(`{{ref ${referenceOffset + index + 1}}}${item.dataType === "STRING" ? `\n${item.value}` : ""}`));
    if (item.dataType === "STRING") return;
    if (protocol === "openai-completions") {
      content.push(item.dataType === "IMAGE"
        ? { type: "image_url", image_url: { url: item.value } }
        : { type: "video_url", video_url: { url: item.value } });
    } else if (protocol === "openai-responses") {
      const extension = item.value.slice(11, item.value.indexOf(";")).replace("quicktime", "mov");
      content.push(item.dataType === "IMAGE"
        ? { type: "input_image", image_url: item.value, detail: "auto" }
        : { type: "input_file", filename: `reference${referenceOffset + index + 1}.${extension}`, file_data: item.value });
    } else {
      const separator = item.value.indexOf(",");
      content.push({
        type: item.dataType === "IMAGE" ? "image" : "document",
        source: { type: "base64", media_type: item.value.slice(5, item.value.indexOf(";")), data: item.value.slice(separator + 1) },
      });
    }
  });
  return content;
}

function parseUpstreamErrorDetail(text: string, apiKey?: string): { reason: string; code?: string; noCharge?: boolean } {
  let code: string | undefined;
  let noCharge: boolean | undefined;
  try {
    const parsed = JSON.parse(text);
    const err = parsed?.error && typeof parsed.error === "object" ? parsed.error : undefined;
    const rawCode = err?.code ?? parsed?.code;
    if (typeof rawCode === "string" && /^[a-zA-Z0-9_.-]{2,64}$/.test(rawCode.trim())) {
      code = rawCode.trim().toLowerCase();
    }
    if (err?.no_charge === true || parsed?.no_charge === true) {
      noCharge = true;
    }
    text = typeof parsed?.error?.message === "string" ? parsed.error.message : typeof parsed?.message === "string" ? parsed.message : "";
  } catch {
    if (text.startsWith("<") || text.startsWith("{")) return { reason: "" };
  }
  if (apiKey) text = text.replaceAll(apiKey, "[已隐藏]");
  const reason = text.replace(/[\x00-\x1f\x7f-\x9f]/g, " ")
    .replace(/\bsk-[A-Za-z0-9_-]+\b/g, "[已隐藏]")
    .replace(/Bearer\s+\S+/gi, "[已隐藏]")
    .replace(/https?:\/\/\S+/gi, "[已隐藏]")
    .replace(/\b[A-Za-z0-9]{32,}\b/g, "[已隐藏]")
    .trim().slice(0, 200);
  return {
    reason,
    ...(code ? { code } : {}),
    ...(noCharge ? { noCharge: true } : {}),
  };
}

export type StreamAiResponseDetail = {
  status: number;
  reason?: string;
  code?: string;
  noCharge?: boolean;
};

export type StreamAiOptions = {
  modelRetry?: ReturnType<typeof createModelRetry>;
  requestId?: string;
  messages?: unknown[];
  protocol?: OpenAiProtocolMode;
  preferredProtocol?: OpenAiWireProtocol;
  supportedProtocols?: readonly OpenAiWireProtocol[];
  scopeKey?: string;
  viaGateway?: boolean;
  onPayload?: SimpleStreamOptions["onPayload"];
  onDispatch?: () => void;
  onFallback?: (detail: { from: OpenAiWireProtocol; to: OpenAiWireProtocol; requestId?: string }) => void;
  onResponse?: (response: StreamAiResponseDetail) => void;
  headers?: Record<string, string>;
  // 与 DSH 的会话与压缩头一致：同一会话的请求带同一 ID，便于网关做会话粘连与缓存路由。
  sessionId?: string;
  purpose?: AiRequestPurpose;
};

export type AiRequestPurpose = "chat" | "compaction";

// 所有模型请求统一以 Coda 身份发出，覆盖 pi-ai 默认的 `pi/<版本>`。
// Anthropic OAuth 令牌（sk-ant-oat）由上游强制校验 claude-cli 标识，保留 pi-ai 的设置，否则请求会被拒绝。
export const codaUserAgent = "coda (+https://codabot.app)";
const isAnthropicOAuthKey = (apiKey: string) => apiKey.includes("sk-ant-oat");

// pi-ai 在 Key 为空时直接报错；免 Key 供应商（如本机代理）传占位值通过检查，trackedFetch 发出前删掉 SDK 据此生成的鉴权头。
const keylessApiKey = "keyless";

function httpProxy(protocol: "http" | "https") {
  const value = process.env[`${protocol}_proxy`] ?? process.env[`${protocol.toUpperCase()}_PROXY`]
    ?? process.env.all_proxy ?? process.env.ALL_PROXY ?? "";
  return /^https?:\/\//i.test(value) ? value : "";
}

// ACT: Windows Bun 1.4.0 会在 SSE 已返回 200 后丢失响应并报 ECONNRESET。
// 按需加载 npm 实现，避免裸 undici 被 Bun 映射回原生 fetch，也避免 Linux 容器（Bun 1.3.14）在模块求值时触发 undici CacheStorage 报错。
// 显式禁用 HTTP/2（Bun node:http2 流定时器收到 DATA 帧不续期且超时探针会阻塞同源后续请求），直连与代理隧道统一走 HTTP/1.1。
type WindowsBunHttp = { request: typeof import("undici/index.js").request; agent: Dispatcher };
let windowsBunHttp: Promise<WindowsBunHttp> | undefined;
function isWindowsBunAtLeast14() {
  if (process.platform !== "win32" || !process.versions.bun) return false;
  const [major, minor] = process.versions.bun.split(".", 2).map(part => Number.parseInt(part, 10));
  return major > 1 || (major === 1 && minor >= 4);
}
function getWindowsBunHttp() {
  if (!isWindowsBunAtLeast14()) return undefined;
  return windowsBunHttp ??= import("undici/index.js").then(({ EnvHttpProxyAgent, interceptors, request }) => ({
    request,
    agent: new EnvHttpProxyAgent({
      httpProxy: httpProxy("http"),
      httpsProxy: httpProxy("https"),
      allowH2: false,
      requestTls: { allowH2: false },
      proxyTls: { allowH2: false },
      headersTimeout: 600_000,
      bodyTimeout: 300_000,
      keepAliveTimeout: 4_000,
      keepAliveMaxTimeout: 15_000,
      autoSelectFamily: true,
      autoSelectFamilyAttemptTimeout: 3_000,
    })
      .compose(interceptors.decompress({ skipErrorResponses: false })),
  }));
}

async function fetchModel(input: Parameters<typeof fetch>[0], init?: Parameters<typeof fetch>[1], streaming = false): Promise<Response> {
  const http = await getWindowsBunHttp();
  if (!http) return fetch(input, init);
  const request = input instanceof Request ? new Request(input, init) : new Request(String(input), init);
  const acceptsEventStream = streaming || (request.headers.get("accept") ?? "").toLowerCase().includes("text/event-stream");
  if (!request.headers.has("accept-encoding")) {
    request.headers.set("accept-encoding", acceptsEventStream ? "identity" : "gzip, deflate, br");
  }
  const response = await http.request(request.url, {
    method: request.method as Dispatcher.HttpMethod,
    headers: Object.fromEntries(request.headers),
    body: typeof init?.body === "string" ? init.body : request.body
      ? Readable.fromWeb(request.body as unknown as Parameters<typeof Readable.fromWeb>[0]) : null,
    signal: request.signal,
    dispatcher: http.agent,
  });
  const headers = new Headers();
  for (const [name, value] of Object.entries(response.headers)) {
    if (value !== undefined) for (const item of Array.isArray(value) ? value : [value]) headers.append(name, item);
  }
  // 模型传输不跟随重定向，不向新地址转发鉴权或重发可能已计费的请求。
  if ([301, 302, 303, 307, 308].includes(response.statusCode) && request.redirect !== "manual") {
    response.body.on("error", () => {}).destroy();
    throw new TypeError("模型接口不允许重定向，请配置最终接口地址");
  }
  const empty = request.method === "HEAD" || [204, 205, 304].includes(response.statusCode);
  if (empty) response.body.on("error", () => {}).resume();
  // Bun 1.4.0 下 Undici fetch 的响应流会吞掉中止/断连通知；使用 Node 流标准适配保留错误与背压。
  // 桌面宿主同时包含 DOM 与 Node 类型；两份 WHATWG 流声明不一致，但运行时使用同一标准接口。
  return new Response(empty ? null : Readable.toWeb(response.body) as unknown as ReadableStream<Uint8Array>, {
    status: response.statusCode, statusText: response.statusText, headers,
  });
}

const errorSummaryTimeoutMs = 5_000;

function trackedFetch(apiKey: string, options: StreamAiOptions, streaming = false) {
  return Object.assign(async (input: Parameters<typeof fetch>[0], init?: Parameters<typeof fetch>[1]) => {
    const rawUrl = input instanceof Request ? input.url : String(input);
    let pathname = "";
    try { pathname = new URL(rawUrl).pathname; } catch {}
    const isFileUpload = init?.body instanceof FormData || /\/files\/?$/i.test(pathname);
    const isStreamingCall = streaming && !isFileUpload;
    if (!isFileUpload) options.onDispatch?.();
    const headers = new Headers(input instanceof Request ? input.headers : undefined);
    new Headers(init?.headers).forEach((value, key) => headers.set(key, value));
    // 覆盖 SDK 默认的 pi 标识；调用方显式给的 User-Agent（如 Magpie 桥接按产品名归集用量）在下面合并时优先。
    if (!isAnthropicOAuthKey(apiKey)) headers.set("user-agent", codaUserAgent);
    if (options.headers) {
      for (const [key, value] of Object.entries(options.headers)) {
        if (value) headers.set(key, value);
      }
    }
    if (!apiKey) {
      headers.delete("authorization");
      headers.delete("x-api-key");
    }
    if (options.sessionId) headers.set("x-coda-session-id", options.sessionId);
    if (options.purpose === "compaction") headers.set("x-coda-compact", "1");
    if (isStreamingCall && !headers.has("accept-encoding")) {
      headers.set("accept-encoding", "identity");
    }
    if (!isFileUpload && options.requestId) headers.set("Idempotency-Key", options.requestId);
    const dispatch = (renewKey: boolean) => {
      if (renewKey && options.requestId) headers.set("Idempotency-Key", crypto.randomUUID());
      return fetchModel(input, { ...init, headers }, isStreamingCall);
    };
    const response = isStreamingCall && options.modelRetry && typeof init?.body === "string"
      ? await options.modelRetry(dispatch, init.signal ?? (input instanceof Request ? input.signal : undefined))
      : await dispatch(false);
    let reason = "";
    let code: string | undefined;
    let noCharge = response.headers.get("x-coda-no-charge") === "true" || response.headers.get("x-partner-no-charge") === "true";
    if (!response.ok) {
      try {
        const reader = response.clone().body?.getReader();
        if (reader) {
          let timer: ReturnType<typeof setTimeout> | undefined;
          let timedOut = false;
          try {
            const readSummary = (async () => {
              const decoder = new TextDecoder();
              let text = "";
              let bytes = 0;
              while (bytes < 8192) {
                const chunk = await reader.read();
                if (chunk.done) break;
                const part = chunk.value.subarray(0, 8192 - bytes);
                bytes += part.byteLength;
                text += decoder.decode(part, { stream: true });
              }
              text += decoder.decode();
              return text;
            })();
            void readSummary.catch(() => {});
            const summaryText = await Promise.race([
              readSummary,
              new Promise<null>(resolve => {
                timer = setTimeout(() => {
                  timedOut = true;
                  resolve(null);
                }, errorSummaryTimeoutMs);
              }),
            ]);
            if (summaryText !== null) {
              const detail = parseUpstreamErrorDetail(summaryText, apiKey);
              reason = detail.reason;
              code = detail.code;
              if (detail.noCharge) noCharge = true;
            }
          } finally {
            if (timer !== undefined) clearTimeout(timer);
            void reader.cancel().catch(() => {});
            if (!timedOut) {
              try { reader.releaseLock(); } catch {}
            }
          }
        }
      } catch {}
    }
    if (!isFileUpload) {
      options.onResponse?.({
        status: response.status,
        ...(reason ? { reason } : {}),
        ...(code ? { code } : {}),
        ...(noCharge ? { noCharge: true } : {}),
      });
    }
    return response;
  }, fetch);
}

function modelBase(configured: AiConfiguration) {
  const { model, baseUrl } = configured;
  return {
    id: model.id, name: model.label, provider: "coda", baseUrl, reasoning: false, input: ["text", "image"] as ("text" | "image")[],
    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }, contextWindow: model.contextWindow, maxTokens: model.maxOutputTokens,
  };
}

// Anthropic 的思考强度交给 pi-ai 换算成预算：它没有 ultra，按 max 处理；“关闭”即不开启思考。
function anthropicThinkingLevel(level?: string): ThinkingLevel | undefined {
  if (!level || level === "off") return undefined;
  return (level === "ultra" ? "max" : level) as ThinkingLevel;
}

// 参考资料并入首条用户消息；Anthropic Messages 不接收视频，只告知模型未发送。
function contextWithReferences<T extends Context | TranscriptContext>(context: T, references: ResolvedAiReference[]): T {
  if (!references.length) return context;
  const firstUser = context.messages.findIndex(message => message.role === "user");
  if (firstUser < 0) throw new Error("模型上下文缺少可附加参考资料的用户消息");
  const parts = references.flatMap((item, index) => {
    const label = `{{ref ${index + 1}}}`;
    if (item.dataType === "STRING") return [{ type: "text" as const, text: `${label}\n${item.value}` }];
    if (item.dataType === "VIDEO") return [{ type: "text" as const, text: `${label}\n当前接口不接收视频输入，本次未发送视频内容。` }];
    const separator = item.value.indexOf(",");
    return [{ type: "text" as const, text: label }, { type: "image" as const, mimeType: item.value.slice(5, item.value.indexOf(";")), data: item.value.slice(separator + 1) }];
  });
  return {
    ...context,
    messages: context.messages.map((message, index) => {
      if (index !== firstUser || message.role !== "user") return message;
      const content = typeof message.content === "string" ? [{ type: "text" as const, text: message.content }] : message.content;
      return { ...message, content: [...content, ...parts] };
    }),
  };
}

export function streamAnthropicAi(
  configured: AiConfiguration,
  context: Context | TranscriptContext,
  signal: AbortSignal,
  references: ResolvedAiReference[] = [],
  options: StreamAiOptions = {},
) {
  const reasoning = anthropicThinkingLevel(configured.model.reasoning);
  const model: Model<"anthropic-messages"> = { ...modelBase(configured), reasoning: Boolean(reasoning), api: "anthropic-messages" };
  return anthropicMessagesApi().streamSimple(model, normalizeContext(contextWithReferences(context, references)), {
    apiKey: configured.provider.apiKey || keylessApiKey,
    reasoning,
    signal,
    onPayload: options.onPayload,
    fetch: trackedFetch(configured.provider.apiKey, options, true),
    maxRetries: 0,
  });
}

export function streamCompletionsAi(
  configured: AiConfiguration,
  context: Context | TranscriptContext,
  signal: AbortSignal,
  references: ResolvedAiReference[] = [],
  options: StreamAiOptions = {},
) {
  const { provider, baseUrl } = configured;
  const model: Model<"openai-completions"> = { ...modelBase(configured), api: "openai-completions", compat: openAiCompat };
  // 选了思考强度时按 OpenAI 的 reasoning_effort 原样发送档位名（包括上游自定义的 ultra），“关闭”发送 none；默认不带。
  const reasoningEffort = configured.model.reasoning && (configured.model.reasoning === "off" ? "none" : configured.model.reasoning);
  const request = trackedFetch(provider.apiKey, options, true);
  const files = createFileTransport({ ...provider, protocol: "openai-completions", apiUrl: baseUrl }, { signal, fetch: request });
  return openAICompletionsApi().streamSimple(model, normalizeContext(context), {
    apiKey: provider.apiKey || keylessApiKey,
    signal,
    fetch: files.fetch,
    maxRetries: 0,
    onPayload: async (payload, requestModel) => {
      let body = (options.messages ? { ...payload as Record<string, unknown>, messages: options.messages } : payload) as Record<string, unknown>;
      if (reasoningEffort) body = { ...body, reasoning_effort: reasoningEffort };
      if (references.length) {
        const messages = body.messages as { role: string; content: unknown }[];
        const firstUser = messages.findIndex(message => message.role === "user");
        if (firstUser < 0) throw new Error("模型上下文缺少可附加参考资料的用户消息");
        const attachmentContent = referenceContent("openai-completions", "", references).slice(1);
        body = { ...body, messages: messages.map((message, index) => index === firstUser
          ? { ...message, content: [
            ...(Array.isArray(message.content) ? message.content : referenceContent("openai-completions", String(message.content ?? ""), [])),
            ...attachmentContent,
          ] }
          : message) };
      }
      if (options.onPayload) {
        const updated = await options.onPayload(body, requestModel);
        if (updated !== undefined) body = updated as Record<string, unknown>;
      }
      await files.prepare(body);
      const imageBytes = getRequestFiles(body).filter(file => file.mimeType.toLowerCase().startsWith("image/")).reduce((sum, file) => sum + file.inlineBytes, 0);
      if (imageBytes > (provider.maxRequestImageBytes ?? 20 * 1024 * 1024)
        || Buffer.byteLength(JSON.stringify(body), "utf8") > (provider.maxRequestBytes ?? 32 * 1024 * 1024)) {
        throw new Error("模型请求超过附件或请求体字节预算，请减少附件或上下文后重试");
      }
      return body;
    },
  });
}

export function streamResponsesAi(
  configured: AiConfiguration,
  context: Context | TranscriptContext,
  signal: AbortSignal,
  references: ResolvedAiReference[] = [],
  options: StreamAiOptions = {},
) {
  const { provider, baseUrl } = configured;
  const rawReasoning = configured.model.reasoning;
  const hasReasoning = Boolean(rawReasoning);
  const sdkReasoning = !rawReasoning || rawReasoning === "off"
    ? undefined
    : (rawReasoning === "ultra" ? "max" : rawReasoning) as ThinkingLevel;
  const model: Model<"openai-responses"> = {
    ...modelBase(configured),
    api: "openai-responses",
    reasoning: hasReasoning,
    ...(hasReasoning ? {
      thinkingLevelMap: {
        off: "none",
        minimal: "minimal",
        low: "low",
        medium: "medium",
        high: "high",
        xhigh: "xhigh",
        max: rawReasoning === "ultra" ? "ultra" : "max",
      },
    } : {}),
    compat: openAiResponsesCompat,
  };
  const request = trackedFetch(provider.apiKey, options, true);
  const files = createFileTransport({ ...provider, protocol: "openai-responses", apiUrl: baseUrl }, { signal, fetch: request });
  return openAIResponsesApi().streamSimple(model, normalizeContext(context), {
    apiKey: provider.apiKey || keylessApiKey,
    ...(sdkReasoning ? { reasoning: sdkReasoning } : {}),
    // 会话 ID 交给 SDK 生成 prompt_cache_key：上游据此固定缓存路由，部分上游也以它作为必需的会话跟踪。
    ...(options.sessionId ? { sessionId: options.sessionId } : {}),
    signal,
    fetch: files.fetch,
    maxRetries: 0,
    onPayload: async (payload, requestModel) => {
      let body = { ...(payload as Record<string, unknown>), store: false } as Record<string, unknown>;
      if (!rawReasoning) {
        delete body.reasoning;
        delete body.include;
      } else if (rawReasoning === "off") {
        body.reasoning = { effort: "none" };
        delete body.include;
      } else {
        body.reasoning = { effort: rawReasoning, summary: "auto" };
        body.include = ["reasoning.encrypted_content"];
      }
      if (references.length) {
        const items = Array.isArray(body.input) ? (body.input as { role?: string; content?: unknown }[]) : [];
        const firstUser = items.findIndex(item => item?.role === "user");
        if (firstUser < 0) throw new Error("模型上下文缺少可附加参考资料的用户消息");
        const attachmentContent = referenceContent("openai-responses", "", references).slice(1);
        body = {
          ...body,
          input: items.map((item, index) => index === firstUser
            ? {
                ...item,
                content: [
                  ...(Array.isArray(item.content) ? item.content : referenceContent("openai-responses", String(item.content ?? ""), [])),
                  ...attachmentContent,
                ],
              }
            : item),
        };
      }
      if (options.onPayload) {
        const updated = await options.onPayload(body, requestModel);
        if (updated !== undefined) body = updated as Record<string, unknown>;
      }
      await files.prepare(body);
      const imageBytes = getRequestFiles(body).filter(file => file.mimeType.toLowerCase().startsWith("image/")).reduce((sum, file) => sum + file.inlineBytes, 0);
      if (imageBytes > (provider.maxRequestImageBytes ?? 20 * 1024 * 1024)
        || Buffer.byteLength(JSON.stringify(body), "utf8") > (provider.maxRequestBytes ?? 32 * 1024 * 1024)) {
        throw new Error("模型请求超过附件或请求体字节预算，请减少附件或上下文后重试");
      }
      return body;
    },
  });
}

export function isOpenAiEndpointFallbackEligible(
  response: StreamAiResponseDetail | undefined,
  errorMessage: string | undefined,
  viaGateway: boolean,
): boolean {
  if (!response) return false;
  const { status, reason = "", code = "", noCharge = false } = response;
  const combined = `${code} ${reason} ${errorMessage ?? ""}`;
  if (viaGateway) {
    if (code === "endpoint_not_supported" && noCharge) return true;
    if (status === 404 && code === "not_found") return true;
    return false;
  }
  if ([404, 405, 501].includes(status)) return true;
  if (status !== 400 && status !== 422) return false;
  if (code === "endpoint_not_supported" || code === "unsupported_endpoint") return true;
  if (/\b(?:context_length|maximum\s+context|too\s+many\s+tokens|content_policy|safety)\b/i.test(combined)) return false;
  return /\b(?:responses?|chat\/completions|v1\/chat|v1\/responses|unsupported[_\s-]*(?:endpoint|protocol|api|parameter)|only\s+support(?:ed|s)?\s+(?:in|on|by)|unknown\s+(?:field|parameter)|unrecognized\s+request\s+argument|messages\s+is\s+required|input\s+is\s+required)\b/i.test(combined);
}

export function streamAi(
  configured: AiConfiguration,
  context: Context | TranscriptContext,
  signal: AbortSignal,
  references: ResolvedAiReference[] = [],
  options: StreamAiOptions = {},
) {
  const mode = options.protocol ?? "auto";
  if (mode === "openai-completions") {
    return streamCompletionsAi(configured, context, signal, references, options);
  }
  if (mode === "openai-responses") {
    return streamResponsesAi(configured, context, signal, references, options);
  }

  const scopeKey = options.scopeKey ?? configured.baseUrl;
  const candidates = resolveOpenAiProtocolOrder({
    scopeKey,
    modelId: configured.model.id,
    protocol: "auto",
    preferredProtocol: options.preferredProtocol,
    supportedProtocols: options.supportedProtocols,
  });
  const viaGateway = options.viaGateway === true;
  const output = createAssistantMessageEventStream();

  void (async () => {
    for (let index = 0; index < candidates.length; index += 1) {
      const current = candidates[index]!;
      const isFallback = index > 0;
      const attemptRequestId = options.requestId
        ? (isFallback ? `${options.requestId}:${current === "openai-responses" ? "responses" : "chat"}` : options.requestId)
        : undefined;
      if (isFallback) {
        options.onFallback?.({ from: candidates[index - 1]!, to: current, requestId: attemptRequestId });
      }
      let lastResponse: StreamAiResponseDetail | undefined;
      const attemptOptions: StreamAiOptions = {
        ...options,
        requestId: attemptRequestId,
        // 调用方若显式传了预构建的 OpenAI Chat messages，仅在 completions 分支生效。
        messages: current === "openai-completions" ? options.messages : undefined,
        onResponse: detail => {
          lastResponse = detail;
          options.onResponse?.(detail);
        },
      };
      const inner = current === "openai-responses"
        ? streamResponsesAi(configured, context, signal, references, attemptOptions)
        : streamCompletionsAi(configured, context, signal, references, attemptOptions);
      let pendingStart: Extract<AssistantMessageEvent, { type: "start" }> | undefined;
      let emittedVisible = false;
      let fallbackTriggered = false;

      try {
        for await (const event of inner) {
          if (event.type === "start") {
            pendingStart = event;
            continue;
          }
          if (event.type === "error") {
            if (
              !emittedVisible &&
              !signal.aborted &&
              index + 1 < candidates.length &&
              isOpenAiEndpointFallbackEligible(lastResponse, event.error.errorMessage, viaGateway)
            ) {
              recordOpenAiProtocolOutcome(scopeKey, configured.model.id, { unsupported: current });
              fallbackTriggered = true;
              break;
            }
            if (pendingStart) {
              output.push(pendingStart);
              pendingStart = undefined;
            }
            output.push(event);
            return;
          }
          if (pendingStart) {
            output.push(pendingStart);
            pendingStart = undefined;
          }
          emittedVisible = true;
          output.push(event);
          if (event.type === "done") {
            recordOpenAiProtocolOutcome(scopeKey, configured.model.id, { verified: current });
            return;
          }
        }
        if (fallbackTriggered) continue;
        const finalMessage = await inner.result();
        if (pendingStart) output.push(pendingStart);
        if (finalMessage.stopReason === "error" || finalMessage.stopReason === "aborted") {
          output.push({ type: "error", reason: finalMessage.stopReason, error: finalMessage });
        } else {
          recordOpenAiProtocolOutcome(scopeKey, configured.model.id, { verified: current });
          output.push({ type: "done", reason: finalMessage.stopReason as "stop" | "length" | "toolUse" | "deferred", message: finalMessage });
        }
        return;
      } catch (error) {
        const message = error instanceof Error ? error.message : "模型请求失败";
        if (
          !emittedVisible &&
          !signal.aborted &&
          index + 1 < candidates.length &&
          isOpenAiEndpointFallbackEligible(lastResponse, message, viaGateway)
        ) {
          recordOpenAiProtocolOutcome(scopeKey, configured.model.id, { unsupported: current });
          continue;
        }
        const reason = signal.aborted ? "aborted" : "error";
        const failed: AssistantMessage = {
          role: "assistant",
          content: [],
          api: current,
          provider: "coda",
          model: configured.model.id,
          timestamp: Date.now(),
          stopReason: reason,
          errorMessage: message,
          usage: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } },
        };
        if (pendingStart) output.push(pendingStart);
        output.push({ type: "error", reason, error: failed });
        return;
      }
    }
  })().finally(() => {
    output.end();
  });

  return output;
}
