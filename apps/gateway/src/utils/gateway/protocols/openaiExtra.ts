import type { Request, Response as ExpressResponse } from "express";
import { z } from "zod";
import { createHash } from "node:crypto";
import type { EndpointType } from "@coda/identity/types";
import { encodeCompatMultipart } from "@coda/providers/compat";
import { assertSafeResponsesBody, forbiddenMultipliersShape, maxSafeInt32, readCacheUsage, unpricedOptionShape } from "../schemas";
import { computeRequestHash, estimatePromptTokens, normalizeRequestId, parseBodyOrThrow } from "../helpers";
import { badMultipartRequest, extractMultipartBoundary, readMultipartRequestBuffer, splitMultipart } from "../multipart";
import type { GatewayContext } from "../context";
import type { GatewayAuth } from "../auth";
import { approximateTokens, parseJsonObject, tokenCount, type GatewayRelay, type StreamTracker, type TokenUsage } from "./relay";

// OpenAI 兼容的其余端点（设计文档 §7.1、G8）：Responses compact、旧版 Completions、语音识别与翻译、重排、审核。

const modelField = z.string().trim().min(1).max(256);
const requestIdFields = { request_id: z.string().optional(), requestId: z.string().optional() };

const completionsBodySchema = z.object({
  model: modelField,
  prompt: z.union([z.string().min(1).max(4_000_000), z.array(z.string().max(4_000_000)).min(1).max(1)]),
  max_tokens: z.number().int().positive().max(maxSafeInt32).optional(),
  stream: z.boolean().optional(),
  n: z.literal(1).optional(),
  ...requestIdFields,
  ...forbiddenMultipliersShape,
  ...unpricedOptionShape,
}).passthrough();
const completionsForwardKeys = new Set([
  "prompt", "suffix", "temperature", "top_p", "stop", "presence_penalty", "frequency_penalty", "logit_bias", "logprobs", "echo", "seed", "user",
]);

const compactBodySchema = z.object({
  model: modelField,
  input: z.union([z.string().min(1).max(4_000_000), z.array(z.unknown()).min(1).max(4000)]),
  instructions: z.string().max(500_000).optional(),
  previous_response_id: z.undefined({ error: "网关不支持 previous_response_id 状态引用" }).optional(),
  ...requestIdFields,
}).passthrough();

const rerankBodySchema = z.strictObject({
  model: modelField,
  query: z.string().min(1).max(32000),
  documents: z.array(z.union([z.string().max(32000), z.record(z.string(), z.unknown())])).min(1).max(1000),
  top_n: z.number().int().positive().max(1000).optional(),
  return_documents: z.boolean().optional(),
  max_chunks_per_doc: z.number().int().positive().max(1000).optional(),
  ...requestIdFields,
});

const moderationBodySchema = z.strictObject({
  model: modelField,
  input: z.union([z.string().min(1).max(400_000), z.array(z.unknown()).min(1).max(256)]),
  ...requestIdFields,
});

// 语音识别与翻译：单个音频文件加文本字段；v1 不支持流式（stream=true 返回 400）。
const maxSpeechFileBytes = 25 * 1024 * 1024;
const speechFieldsSchema = z.strictObject({
  model: modelField,
  prompt: z.string().max(8000).optional(),
  response_format: z.enum(["json", "text", "srt", "verbose_json", "vtt", "diarized_json"]).optional(),
  temperature: z.string().regex(/^(?:0(?:\.\d+)?|1(?:\.0+)?)$/).optional(),
  language: z.string().regex(/^[A-Za-z-]{2,16}$/).optional(),
  chunking_strategy: z.string().max(1024).optional(),
  stream: z.literal("false", { error: "网关暂不支持流式语音识别" }).optional(),
  "timestamp_granularities[]": z.array(z.enum(["word", "segment"])).max(2).optional(),
  "include[]": z.array(z.literal("logprobs")).max(1).optional(),
  ...requestIdFields,
});

function pick(body: Record<string, unknown>, keys: ReadonlySet<string>): Record<string, unknown> {
  return Object.fromEntries(Object.entries(body).filter(([key, value]) => keys.has(key) && value !== undefined));
}

function invalidResponse(message: string): never {
  throw Object.assign(new Error(message), { status: 502 });
}

// OpenAI 两种用量口径：prompt/completion（Chat、Completions）与 input/output（Responses、语音识别）；缓存分项同名读取。
function readOpenAiUsage(raw: unknown): TokenUsage | undefined {
  if (!raw || typeof raw !== "object") return undefined;
  const usage = raw as Record<string, unknown>;
  const input = tokenCount(usage.prompt_tokens) ?? tokenCount(usage.input_tokens);
  const output = tokenCount(usage.completion_tokens) ?? tokenCount(usage.output_tokens);
  if (input === undefined || output === undefined) return undefined;
  return { inputTokens: input, outputTokens: output, ...readCacheUsage(usage) };
}

function createCompletionsTracker(): StreamTracker {
  const state = { completed: false, sawOutput: false, sawFinish: false, usage: undefined as TokenUsage | undefined };
  return {
    get completed() { return state.completed; },
    get sawOutput() { return state.sawOutput; },
    get usage() { return state.usage; },
    onFrame(_event, data) {
      if (data === "[DONE]") {
        state.completed = state.sawFinish;
        return;
      }
      const chunk = parseJsonObject(data, "上游 Completions 流式数据帧格式无效");
      if (chunk.error) throw Object.assign(new Error("上游 Completions 流式响应返回错误"), { status: 502 });
      for (const choice of Array.isArray(chunk.choices) ? chunk.choices as Record<string, unknown>[] : []) {
        state.sawOutput = true;
        if (typeof choice?.finish_reason === "string") state.sawFinish = true;
      }
      if (chunk.usage !== undefined && chunk.usage !== null) {
        state.usage = readOpenAiUsage(chunk.usage);
        if (!state.usage) throw Object.assign(new Error("上游 Completions 流式响应返回的用量数据无效"), { status: 502 });
      }
    },
  };
}

export function createOpenAiExtra(ctx: GatewayContext, { authenticateRequest, resolveSiteTarget }: GatewayAuth, { relay, contextBudget }: GatewayRelay) {
  const { billing } = ctx;

  async function siteTarget(claims: Awaited<ReturnType<GatewayAuth["authenticateRequest"]>>, modelId: string) {
    return claims.tenant === "coda" ? {} : { resolvedSiteTarget: await resolveSiteTarget(claims, modelId) };
  }

  async function handleCompletions(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const body = parseBodyOrThrow(completionsBodySchema, req.body, "缺少或无效的 Completions 请求参数") as z.infer<typeof completionsBodySchema> & Record<string, unknown>;
    const modelId = body.model;
    const isStream = body.stream === true;
    const { budget, declared } = await contextBudget(claims, modelId);
    const forwarded = pick(body, completionsForwardKeys);
    await relay({
      req, res, claims, endpoint: "openai-completion", modelId,
      requestId: normalizeRequestId(req, body.request_id ?? body.requestId),
      requestHash: computeRequestHash(req, modelId, body),
      hold: {
        mediaType: "text",
        allowedBillingModes: ["tokens", "perCall"],
        estimatedInputTokens: estimatePromptTokens(forwarded, budget, declared),
        ...(body.max_tokens !== undefined ? { maxTokens: body.max_tokens } : {}),
      },
      requestPath: "/v1/completions",
      path: "/v1/completions",
      stream: isStream,
      // 站点租户未传 max_tokens 时沿用上游默认值；coda 租户总是写入预扣后的上限。
      body: effectiveMaxTokens => ({
        ...forwarded,
        model: modelId,
        n: 1,
        ...(claims.tenant === "coda" || body.max_tokens !== undefined ? { max_tokens: effectiveMaxTokens } : {}),
        ...(isStream ? { stream: true, stream_options: { include_usage: true } } : {}),
      }),
      ...(await siteTarget(claims, modelId)),
      maxResponseBytes: 2 * 1024 * 1024,
      tracker: createCompletionsTracker,
      readResult: text => {
        const parsed = parseJsonObject(text, "上游 Completions 响应格式无效");
        if (parsed.error || !Array.isArray(parsed.choices) || !parsed.choices.length) invalidResponse("上游 Completions 响应格式无效");
        const usage = readOpenAiUsage(parsed.usage);
        return {
          ...(usage ? { usage } : {}),
          contentType: "application/json",
          receipt: { object: "text_completion.summary", model: modelId, ...(usage ? { usage: { prompt_tokens: usage.inputTokens, completion_tokens: usage.outputTokens } } : {}) },
        };
      },
      label: "Completions 请求",
    });
  }

  async function handleResponsesCompact(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const body = parseBodyOrThrow(compactBodySchema, req.body, "缺少或无效的 Responses compact 请求参数") as z.infer<typeof compactBodySchema> & Record<string, unknown>;
    assertSafeResponsesBody(body);
    const modelId = body.model;
    const { budget, declared } = await contextBudget(claims, modelId);
    await relay({
      req, res, claims, endpoint: "openai-response-compact", modelId,
      requestId: normalizeRequestId(req, body.request_id ?? body.requestId),
      requestHash: computeRequestHash(req, modelId, body),
      hold: {
        mediaType: "text",
        allowedBillingModes: ["tokens", "perCall"],
        estimatedInputTokens: estimatePromptTokens({ input: body.input, instructions: body.instructions }, budget, declared),
      },
      requestPath: "/v1/responses/compact",
      path: "/v1/responses/compact",
      stream: false,
      body: () => ({ model: modelId, input: body.input, ...(body.instructions !== undefined ? { instructions: body.instructions } : {}) }),
      ...(await siteTarget(claims, modelId)),
      maxResponseBytes: 8 * 1024 * 1024,
      readResult: text => {
        const parsed = parseJsonObject(text, "上游 Responses compact 响应格式无效");
        if (parsed.error || !Array.isArray(parsed.output)) invalidResponse("上游 Responses compact 响应格式无效");
        const usage = readOpenAiUsage(parsed.usage);
        return {
          ...(usage ? { usage } : {}),
          contentType: "application/json",
          receipt: { object: "response.compaction.summary", model: modelId, ...(usage ? { usage: { input_tokens: usage.inputTokens, output_tokens: usage.outputTokens } } : {}) },
        };
      },
      label: "Responses compact 请求",
    });
  }

  // 重排与审核：一次性 JSON；上游缺用量时 coda 租户按输入文本估算结算。
  async function relayTextJson(req: Request, res: ExpressResponse, input: {
    endpoint: EndpointType;
    path: string;
    body: Record<string, unknown>;
    modelId: string;
    requestId: string;
    estimateSource: unknown;
    validate: (parsed: Record<string, unknown>) => boolean;
    label: string;
  }) {
    const claims = await authenticateRequest(req);
    const inputBytes = Buffer.byteLength(JSON.stringify(input.estimateSource), "utf8");
    await relay({
      req, res, claims, endpoint: input.endpoint, modelId: input.modelId, requestId: input.requestId,
      requestHash: computeRequestHash(req, input.modelId, input.body),
      hold: { mediaType: "text", allowedBillingModes: ["tokens", "perCall"], estimatedInputTokens: Math.min(maxSafeInt32, Math.max(1, inputBytes)), maxTokens: 1 },
      requestPath: input.path,
      path: input.path,
      stream: false,
      body: () => ({ ...input.body, model: input.modelId }),
      ...(await siteTarget(claims, input.modelId)),
      maxResponseBytes: 8 * 1024 * 1024,
      readResult: text => {
        const parsed = parseJsonObject(text, `上游${input.label}响应格式无效`);
        if (parsed.error || !input.validate(parsed)) invalidResponse(`上游${input.label}响应格式无效`);
        const usage = parsed.usage && typeof parsed.usage === "object" ? parsed.usage as Record<string, unknown> : {};
        const prompt = tokenCount(usage.prompt_tokens) ?? tokenCount(usage.total_tokens);
        return {
          ...(prompt !== undefined ? { usage: { inputTokens: prompt, outputTokens: 0 } } : {}),
          contentType: "application/json",
          receipt: { object: `${input.endpoint}.summary`, model: input.modelId, ...(prompt !== undefined ? { usage: { prompt_tokens: prompt } } : {}) },
        };
      },
      estimateUsage: () => ({ inputTokens: approximateTokens(input.estimateSource), outputTokens: 0 }),
      label: input.label,
    });
  }

  async function handleRerank(req: Request, res: ExpressResponse) {
    const body = parseBodyOrThrow(rerankBodySchema, req.body, "缺少或无效的重排请求参数");
    const { request_id: requestIdField, requestId: requestIdAlias, ...forwarded } = body;
    await relayTextJson(req, res, {
      endpoint: "jina-rerank",
      path: "/v1/rerank",
      body: forwarded,
      modelId: body.model,
      requestId: normalizeRequestId(req, requestIdField ?? requestIdAlias),
      estimateSource: { query: body.query, documents: body.documents },
      validate: parsed => Array.isArray(parsed.results),
      label: "重排请求",
    });
  }

  async function handleModerations(req: Request, res: ExpressResponse) {
    const body = parseBodyOrThrow(moderationBodySchema, req.body, "缺少或无效的审核请求参数");
    const { request_id: requestIdField, requestId: requestIdAlias, ...forwarded } = body;
    await relayTextJson(req, res, {
      endpoint: "moderation",
      path: "/v1/moderations",
      body: forwarded,
      modelId: body.model,
      requestId: normalizeRequestId(req, requestIdField ?? requestIdAlias),
      estimateSource: body.input,
      validate: parsed => Array.isArray(parsed.results),
      label: "审核请求",
    });
  }

  // 语音识别与翻译：multipart 解析后按白名单字段重新编码，模型字段换成真实模型 ID；签名覆盖重新编码后的整段字节。
  async function relaySpeech(req: Request, res: ExpressResponse, endpoint: "audio-transcription" | "audio-translation", path: string) {
    const claims = await authenticateRequest(req);
    const boundary = extractMultipartBoundary(req.headers["content-type"]);
    const raw = await readMultipartRequestBuffer(req, maxSpeechFileBytes + 1024 * 1024);
    const rawFields: Record<string, string | string[]> = {};
    let file: { content: Buffer; filename: string; contentType: string } | undefined;
    for (const part of splitMultipart(raw, boundary, 24)) {
      if (part.isFile) {
        if (part.name !== "file" || file) badMultipartRequest("只支持上传单个 file 音频文件");
        if (!part.content.byteLength || part.content.byteLength > maxSpeechFileBytes) badMultipartRequest("音频文件为空或超出大小上限", 413, "payload_too_large");
        // 上游按文件扩展名识别音频格式，只保留原文件的扩展名。
        file = { content: part.content, filename: part.filename ?? "file.bin", contentType: part.contentType ?? "application/octet-stream" };
      } else {
        if (part.content.byteLength > 16384) badMultipartRequest(`字段 ${part.name} 长度超出上限`);
        const value = part.content.toString("utf8");
        if (part.name.endsWith("[]")) rawFields[part.name] = [...((rawFields[part.name] as string[] | undefined) ?? []), value];
        else if (Object.hasOwn(rawFields, part.name)) badMultipartRequest(`重复的参数 ${part.name}`);
        else rawFields[part.name] = value;
      }
    }
    if (!file) badMultipartRequest("缺少音频文件 file");
    if (endpoint === "audio-translation" && rawFields.language !== undefined) badMultipartRequest("语音翻译不支持 language 参数");
    const fields = parseBodyOrThrow(speechFieldsSchema, rawFields, "缺少或无效的语音识别请求参数");
    const modelId = fields.model;
    const audio = file;
    const { request_id: requestIdField, requestId: requestIdAlias, stream: _stream, ...forwardFields } = fields;
    // coda 模型的媒体类型由后台登记（语音识别可能登记为 text 或 audio），预扣按登记值核对。
    const price = claims.tenant === "coda" ? await billing.getModelPrice(modelId) : undefined;
    // 文本、字幕格式的响应不带用量：coda 租户按 token 计费时上游扣费后无法结算，只接受 JSON 格式。
    if (price?.billingMode === "tokens" && fields.response_format !== undefined && !["json", "verbose_json", "diarized_json"].includes(fields.response_format)) {
      badMultipartRequest("当前模型按 token 计费，只支持 json、verbose_json 或 diarized_json 返回格式");
    }
    const fileDigest = createHash("sha256").update(audio.content).digest("hex");

    await relay({
      req, res, claims, endpoint, modelId,
      requestId: normalizeRequestId(req, requestIdField ?? requestIdAlias),
      requestHash: computeRequestHash(req, modelId, { ...forwardFields, fileDigest, filename: audio.filename, contentType: audio.contentType }),
      // 音频输入 token 无法预知：按约 1KB 一个 token 预扣（常见编码下偏多），结算时按上游用量退回。
      hold: {
        mediaType: price?.mediaType === "text" ? "text" : "audio",
        allowedBillingModes: ["tokens", "perCall"],
        estimatedInputTokens: Math.max(1, Math.ceil(audio.content.byteLength / 1000)),
      },
      requestPath: path,
      path,
      stream: false,
      rawBody: upstreamModelId => {
        const outFields: [string, string][] = Object.entries({ ...forwardFields, model: upstreamModelId }).flatMap(([name, value]) =>
          Array.isArray(value) ? value.map(item => [name, item] as [string, string]) : value === undefined ? [] : [[name, String(value)] as [string, string]]);
        return encodeCompatMultipart(outFields, [{ name: "file", filename: audio.filename, contentType: audio.contentType, bytes: audio.content }]);
      },
      ...(await siteTarget(claims, modelId)),
      maxResponseBytes: 8 * 1024 * 1024,
      readResult: (text, contentType) => {
        if (!contentType.includes("json")) {
          return { contentType: contentType.split(";")[0] || "text/plain", receipt: { object: `${endpoint}.summary`, model: modelId } };
        }
        const parsed = parseJsonObject(text, "上游语音识别响应格式无效");
        if (parsed.error || typeof parsed.text !== "string") invalidResponse("上游语音识别响应格式无效");
        const usage = parsed.usage && typeof parsed.usage === "object" && (parsed.usage as { type?: unknown }).type !== "duration"
          ? readOpenAiUsage(parsed.usage)
          : undefined;
        return {
          ...(usage ? { usage } : {}),
          contentType: "application/json",
          receipt: { object: `${endpoint}.summary`, model: modelId, ...(usage ? { usage: { input_tokens: usage.inputTokens, output_tokens: usage.outputTokens } } : {}) },
        };
      },
      // ACT: 上游按时长返回用量（type:"duration"）时没有 token 数，按预扣同一口径（约 1KB 一个 token）估算结算，回执标注 usageEstimated；
      // 结算额不超过预扣。需要精确计价时改为该类模型在后台登记按次或按秒计费。
      estimateUsage: () => ({ inputTokens: Math.max(1, Math.ceil(audio.content.byteLength / 1000)), outputTokens: 0 }),
      label: "语音识别请求",
    });
  }

  return {
    handleCompletions,
    handleResponsesCompact,
    handleRerank,
    handleModerations,
    handleAudioTranscriptions: (req: Request, res: ExpressResponse) => relaySpeech(req, res, "audio-transcription", "/v1/audio/transcriptions"),
    handleAudioTranslations: (req: Request, res: ExpressResponse) => relaySpeech(req, res, "audio-translation", "/v1/audio/translations"),
  };
}
