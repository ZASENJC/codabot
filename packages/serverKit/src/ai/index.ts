import { anthropicMessagesApi } from "@earendil-works/pi-ai/api/anthropic-messages.lazy";
import { openAICompletionsApi } from "@earendil-works/pi-ai/api/openai-completions.lazy";
import type { convertMessages } from "@earendil-works/pi-ai/api/openai-completions";
import { normalizeContext, type Context, type Message, type Model, type ThinkingLevel, type TranscriptContext } from "@earendil-works/pi-ai";
import { z } from "zod";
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

export type ResolvedAiReference = { dataType: "STRING" | "IMAGE" | "VIDEO" | "FILE"; value: string };

// 云端只暴露 OpenAI Completions；显式协议参数不依赖模型名称或内置目录。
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
  supportsStrictMode: true,
  supportsOpenAIGrammarTools: false,
  cacheControlFormat: undefined,
  sendSessionAffinityHeaders: false,
  sessionAffinityFormat: "openai",
  supportsLongCacheRetention: false,
  vllmPriority: undefined,
};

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

function summarizeUpstreamError(text: string, apiKey?: string): string {
  try {
    const parsed = JSON.parse(text);
    text = typeof parsed?.error?.message === "string" ? parsed.error.message : typeof parsed?.message === "string" ? parsed.message : "";
  } catch {
    if (text.startsWith("<") || text.startsWith("{")) return "";
  }
  if (apiKey) text = text.replaceAll(apiKey, "[已隐藏]");
  return text.replace(/[\x00-\x1f\x7f-\x9f]/g, " ")
    .replace(/\bsk-[A-Za-z0-9_-]+\b/g, "[已隐藏]")
    .replace(/Bearer\s+\S+/gi, "[已隐藏]")
    .replace(/https?:\/\/\S+/gi, "[已隐藏]")
    .replace(/\b[A-Za-z0-9]{32,}\b/g, "[已隐藏]")
    .trim().slice(0, 200);
}

type StreamAiOptions = { requestId?: string; messages?: unknown[]; onDispatch?: () => void; onResponse?: (response: { status: number; reason?: string }) => void };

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
    options.onDispatch?.();
    const isStreamingCall = streaming && !(init?.body instanceof FormData);
    const headers = new Headers(input instanceof Request ? input.headers : undefined);
    new Headers(init?.headers).forEach((value, key) => headers.set(key, value));
    if (!apiKey) {
      headers.delete("authorization");
      headers.delete("x-api-key");
    }
    if (isStreamingCall && !headers.has("accept-encoding")) {
      headers.set("accept-encoding", "identity");
    }
    if (options.requestId) headers.set("Idempotency-Key", options.requestId);
    const response = await fetchModel(input, { ...init, headers }, isStreamingCall);
    let reason = "";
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
              reason = summarizeUpstreamError(summaryText, apiKey);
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
    options.onResponse?.({ status: response.status, ...(reason ? { reason } : {}) });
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
    fetch: trackedFetch(configured.provider.apiKey, options, true),
    maxRetries: 0,
  });
}

export function streamAi(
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
    onPayload: async (payload) => {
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
