import type { Request, Response as ExpressResponse } from "express";
import { z } from "zod";
import { readResponseTextLimited, type OidcAccessTokenClaims } from "@coda/identity/oidc";
import type { EndpointType } from "@coda/identity/types";
import { maxSafeInt32 } from "../schemas";
import { computeRequestHash, estimatePromptTokens, normalizeRequestId, parseBodyOrThrow, upstreamResponseError } from "../helpers";
import type { GatewayAuth } from "../auth";
import type { GatewayUpstream } from "../upstream";
import { assertMetadataEndpointSupported } from "./registry";
import { approximateTokens, parseJsonObject, tokenCount, type GatewayRelay, type StreamTracker, type TokenUsage } from "./relay";

// Gemini：/v1beta/models/{model}:generateContent | streamGenerateContent | countTokens | embedContent | batchEmbedContents（设计文档 §7.1）。
// 模型在路径里：条目 ID 中的 @ 等字符由客户端 URL 编码，上游路径按真实模型 ID 重新编码；流式只支持 alt=sse。

const generateBodySchema = z.object({
  contents: z.array(z.unknown()).min(1).max(4000),
  tools: z.array(z.unknown()).max(512).optional(),
  cachedContent: z.undefined({ error: "网关不支持服务端缓存内容引用 cachedContent" }).optional(),
  cached_content: z.undefined({ error: "网关不支持服务端缓存内容引用 cached_content" }).optional(),
}).passthrough();

const embedBodySchema = z.object({ content: z.object({ parts: z.array(z.unknown()).min(1).max(256) }).passthrough() }).passthrough();
const batchEmbedBodySchema = z.object({
  requests: z.array(z.object({ content: z.object({ parts: z.array(z.unknown()).min(1).max(256) }).passthrough() }).passthrough()).min(1).max(256),
}).passthrough();

const generateForwardKeys = new Set(["contents", "systemInstruction", "system_instruction", "tools", "toolConfig", "tool_config", "safetySettings", "safety_settings"]);
const embedForwardKeys = new Set(["content", "taskType", "task_type", "title", "outputDimensionality", "output_dimensionality"]);
const generateActions = new Set(["generateContent", "streamGenerateContent", "countTokens"]);
const embedActions = new Set(["embedContent", "batchEmbedContents"]);

function pick(body: Record<string, unknown>, keys: ReadonlySet<string>): Record<string, unknown> {
  return Object.fromEntries(Object.entries(body).filter(([key, value]) => keys.has(key) && value !== undefined));
}

function badRequest(message: string): never {
  throw Object.assign(new Error(message), { status: 400, code: "invalid_request", noCharge: true });
}

// Files / 服务端缓存属于有状态资源，网关无法核验共享渠道中的资源归属；只接受文本、内联数据与函数调用结构。
function assertNoServerFileReferences(value: unknown): void {
  if (!value || typeof value !== "object") return;
  if (Array.isArray(value)) {
    for (const item of value) assertNoServerFileReferences(item);
    return;
  }
  for (const [key, nested] of Object.entries(value as Record<string, unknown>)) {
    const normalized = key.replaceAll("_", "").toLowerCase();
    // 函数参数与函数返回是客户端工具数据，不是 Gemini Files / 缓存资源引用。
    if (["functioncall", "functionresponse"].includes(normalized)) continue;
    if (["filedata", "fileuri", "fileid", "cachedcontent"].includes(normalized)) {
      badRequest("网关不支持 Gemini 服务端文件或缓存资源引用，请改用内联数据");
    }
    assertNoServerFileReferences(nested);
  }
}

function assertContentHasNoServerFileReferences(body: Record<string, unknown>): void {
  assertNoServerFileReferences(body.contents);
  assertNoServerFileReferences(body.systemInstruction);
  assertNoServerFileReferences(body.system_instruction);
}

// 路径参数已由 Express 解码，动作取最后一个冒号之后。
function readModelAction(req: Request): { modelId: string; action: string } {
  const raw = String(req.params.model ?? "");
  const index = raw.lastIndexOf(":");
  const modelId = index > 0 ? raw.slice(0, index).trim() : "";
  const action = index > 0 ? raw.slice(index + 1) : "";
  if (!modelId || modelId.length > 256 || !(generateActions.has(action) || embedActions.has(action))) {
    throw Object.assign(new Error("接口不存在"), { status: 404, code: "not_found" });
  }
  return { modelId, action };
}

const upstreamPath = (action: string, query = "") => (upstreamModelId: string) => `/v1beta/models/${encodeURIComponent(upstreamModelId)}:${action}${query}`;

// 生成配置：候选数只允许 1；输出上限统一写成 maxOutputTokens（coda 租户总是写入预扣后的上限）。
function readGenerationConfig(body: Record<string, unknown>, claims: OidcAccessTokenClaims) {
  const raw = body.generationConfig ?? body.generation_config;
  if (raw !== undefined && (!raw || typeof raw !== "object" || Array.isArray(raw))) badRequest("generationConfig 必须是对象");
  const config = { ...(raw as Record<string, unknown> | undefined) };
  const candidates = config.candidateCount ?? config.candidate_count;
  if (candidates !== undefined && candidates !== 1) badRequest("网关只支持 candidateCount 为 1");
  const maxTokens = config.maxOutputTokens ?? config.max_output_tokens;
  if (maxTokens !== undefined && (typeof maxTokens !== "number" || !Number.isSafeInteger(maxTokens) || maxTokens < 1 || maxTokens > maxSafeInt32)) {
    badRequest("maxOutputTokens 必须是正整数");
  }
  // 音频、图片输出按文本输出 token 结算会少扣费：coda 租户只允许文本输出，语音配置一律拒绝。站点租户由站点计费，原样透传。
  if (claims.tenant === "coda") {
    const modalities = config.responseModalities ?? config.response_modalities;
    if (modalities !== undefined && (!Array.isArray(modalities) || modalities.some(item => String(item).toUpperCase() !== "TEXT"))) {
      badRequest("网关只支持文本输出，responseModalities 不能包含音频或图片");
    }
    if (config.speechConfig !== undefined || config.speech_config !== undefined) badRequest("speechConfig 会产生未计价费用，网关不支持");
    if (config.mediaResolution !== undefined || config.media_resolution !== undefined) badRequest("mediaResolution 会改变计价，网关不支持");
  }
  delete config.candidate_count;
  delete config.max_output_tokens;
  delete config.maxOutputTokens;
  return { config, maxTokens: maxTokens as number | undefined };
}

// 服务端检索、代码执行等内置工具另行计费：coda 租户只接受函数声明工具。
function assertPricedTools(claims: OidcAccessTokenClaims, tools: unknown[] | undefined) {
  if (claims.tenant !== "coda" || !tools) return;
  for (const tool of tools) {
    const keys = tool && typeof tool === "object" ? Object.keys(tool) : [];
    if (!keys.length || keys.some(key => key !== "functionDeclarations" && key !== "function_declarations")) {
      badRequest("网关只支持函数声明类工具，不支持未计价的服务端内置工具");
    }
  }
}

// Gemini 的 promptTokenCount 已含缓存命中部分；思考 token 按输出计费，工具提示 token 按输入计费。
function readGeminiUsage(raw: unknown): TokenUsage | undefined {
  if (!raw || typeof raw !== "object") return undefined;
  const meta = raw as Record<string, unknown>;
  const prompt = tokenCount(meta.promptTokenCount);
  if (prompt === undefined) return undefined;
  const cachedTokens = tokenCount(meta.cachedContentTokenCount) ?? 0;
  return {
    inputTokens: Math.min(maxSafeInt32, prompt + (tokenCount(meta.toolUsePromptTokenCount) ?? 0)),
    outputTokens: Math.min(maxSafeInt32, (tokenCount(meta.candidatesTokenCount) ?? 0) + (tokenCount(meta.thoughtsTokenCount) ?? 0)),
    ...(cachedTokens ? { cachedTokens } : {}),
  };
}

function readCandidates(payload: Record<string, unknown>) {
  const candidates = Array.isArray(payload.candidates) ? payload.candidates as Record<string, unknown>[] : [];
  return {
    hasOutput: candidates.some(item => {
      const content = item?.content && typeof item.content === "object" ? item.content as { parts?: unknown } : undefined;
      return Array.isArray(content?.parts) && content.parts.length > 0;
    }),
    finished: candidates.some(item => typeof item?.finishReason === "string" && item.finishReason.length > 0),
  };
}

function createGenerateTracker(): StreamTracker {
  const state = { completed: false, sawOutput: false, usage: undefined as TokenUsage | undefined };
  return {
    get completed() { return state.completed; },
    get sawOutput() { return state.sawOutput; },
    get usage() { return state.usage; },
    onFrame(_event, data) {
      const payload = parseJsonObject(data, "上游 Gemini 流式数据帧格式无效");
      if (payload.error) throw Object.assign(new Error("上游 Gemini 流式响应返回错误"), { status: 502 });
      const { hasOutput, finished } = readCandidates(payload);
      if (hasOutput) state.sawOutput = true;
      state.usage = readGeminiUsage(payload.usageMetadata) ?? state.usage;
      // 安全拦截等非正常结束同样是上游已计费的终态，按完成处理；提示词被整体拦截时没有候选，只有 promptFeedback。
      if (finished || (payload.promptFeedback && !Array.isArray(payload.candidates))) state.completed = true;
    },
  };
}

export function createGemini({ authenticateRequest, resolveSiteTarget, readEntitlement, dispatchUpstream }: GatewayAuth & GatewayUpstream, { relay, contextBudget }: GatewayRelay) {
  async function handleModelAction(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const { modelId, action } = readModelAction(req);
    if (action === "countTokens") return countTokens(req, res, claims, modelId);
    if (embedActions.has(action)) return embed(req, res, claims, modelId, action);

    const isStream = action === "streamGenerateContent";
    if (isStream && req.query.alt !== "sse") badRequest("streamGenerateContent 只支持 alt=sse");
    const body = parseBodyOrThrow(generateBodySchema, req.body, "缺少或无效的 generateContent 请求参数") as z.infer<typeof generateBodySchema> & Record<string, unknown>;
    assertContentHasNoServerFileReferences(body);
    assertPricedTools(claims, body.tools);
    const { config, maxTokens } = readGenerationConfig(body, claims);
    const requestId = normalizeRequestId(req);
    const resolvedSiteTarget = claims.tenant === "coda" ? undefined : await resolveSiteTarget(claims, modelId);
    const { budget, declared } = await contextBudget(claims, modelId);
    const forwarded = pick(body, generateForwardKeys);

    await relay({
      req,
      res,
      claims,
      endpoint: "gemini",
      modelId,
      requestId,
      requestHash: computeRequestHash(req, modelId, body),
      hold: {
        mediaType: "text",
        allowedBillingModes: ["tokens", "perCall"],
        estimatedInputTokens: estimatePromptTokens({ messages: body.contents, system: body.systemInstruction ?? body.system_instruction, tools: body.tools }, budget, declared),
        ...(maxTokens !== undefined ? { maxTokens } : {}),
      },
      requestPath: `/v1beta/models:${action}`,
      path: "/v1beta/models",
      pathFor: upstreamPath(action, isStream ? "?alt=sse" : ""),
      stream: isStream,
      body: effectiveMaxTokens => {
        const writeMax = claims.tenant === "coda" || maxTokens !== undefined;
        const generationConfig = { ...config, ...(writeMax ? { maxOutputTokens: effectiveMaxTokens } : {}) };
        return { ...forwarded, ...(Object.keys(generationConfig).length ? { generationConfig } : {}) };
      },
      ...(resolvedSiteTarget ? { resolvedSiteTarget } : {}),
      maxResponseBytes: 2 * 1024 * 1024,
      tracker: createGenerateTracker,
      readResult: text => {
        const parsed = parseJsonObject(text, "上游 Gemini 响应格式无效");
        if (parsed.error || (!Array.isArray(parsed.candidates) && !parsed.promptFeedback)) {
          throw Object.assign(new Error("上游 Gemini 响应格式无效"), { status: 502 });
        }
        const usage = readGeminiUsage(parsed.usageMetadata);
        return {
          ...(usage ? { usage } : {}),
          contentType: "application/json",
          receipt: {
            object: "gemini.generate.summary",
            model: modelId,
            ...(usage ? { usage: { input_tokens: usage.inputTokens, output_tokens: usage.outputTokens } } : {}),
          },
        };
      },
      label: "Gemini 生成请求",
    });
  }

  // 向量：上游原生 embedContent 不返回用量，coda 租户按输入文本估算结算（回执标注 usageEstimated）；批量请求逐条改写为真实模型。
  async function embed(req: Request, res: ExpressResponse, claims: OidcAccessTokenClaims, modelId: string, action: string) {
    const isBatch = action === "batchEmbedContents";
    const body = (isBatch
      ? parseBodyOrThrow(batchEmbedBodySchema, req.body, "缺少或无效的 batchEmbedContents 请求参数")
      : parseBodyOrThrow(embedBodySchema, req.body, "缺少或无效的 embedContent 请求参数")) as Record<string, unknown>;
    const items = isBatch ? (body.requests as Record<string, unknown>[]).map(item => pick(item, embedForwardKeys)) : [pick(body, embedForwardKeys)];
    for (const item of items) assertNoServerFileReferences(item.content);
    const inputBytes = items.reduce((total, item) => total + Buffer.byteLength(JSON.stringify(item.content ?? ""), "utf8"), 0);
    const resolvedSiteTarget = claims.tenant === "coda" ? undefined : await resolveSiteTarget(claims, modelId);

    await relay({
      req,
      res,
      claims,
      endpoint: "gemini-embedding",
      modelId,
      requestId: normalizeRequestId(req),
      requestHash: computeRequestHash(req, modelId, body),
      // 与 /v1/embeddings 相同：按字节预扣输入，只预留 1 个输出 token。
      hold: { mediaType: "text", allowedBillingModes: ["tokens", "perCall"], estimatedInputTokens: Math.min(maxSafeInt32, Math.max(1, inputBytes)), maxTokens: 1 },
      requestPath: `/v1beta/models:${action}`,
      path: "/v1beta/models",
      pathFor: upstreamPath(action),
      stream: false,
      rawBody: upstreamModelId => {
        const payload = isBatch
          ? { requests: items.map(item => ({ ...item, model: `models/${upstreamModelId}` })) }
          : items[0];
        return { bytes: Buffer.from(JSON.stringify(payload)), contentType: "application/json" };
      },
      ...(resolvedSiteTarget ? { resolvedSiteTarget } : {}),
      maxResponseBytes: 64 * 1024 * 1024,
      readResult: text => {
        const parsed = parseJsonObject(text, "上游 Gemini 向量响应格式无效");
        const count = isBatch ? (Array.isArray(parsed.embeddings) ? parsed.embeddings.length : -1) : (parsed.embedding && typeof parsed.embedding === "object" ? 1 : -1);
        if (count !== items.length) throw Object.assign(new Error("上游 Gemini 向量响应格式无效"), { status: 502 });
        const usage = readGeminiUsage(parsed.usageMetadata);
        return {
          ...(usage ? { usage: { ...usage, outputTokens: 0 } } : {}),
          contentType: "application/json",
          receipt: { object: "gemini.embedding.summary", model: modelId, count },
        };
      },
      estimateUsage: () => ({ inputTokens: approximateTokens(items.map(item => item.content)), outputTokens: 0 }),
      label: "Gemini 向量请求",
    });
  }

  // countTokens 不计费、不预扣；规则同 Anthropic count_tokens（站点先转发，上游未开放或 coda 租户时本地估算）。
  async function countTokens(req: Request, res: ExpressResponse, claims: OidcAccessTokenClaims, modelId: string) {
    const body = req.body && typeof req.body === "object" && !Array.isArray(req.body) ? req.body as Record<string, unknown> : {};
    const inner = body.generateContentRequest && typeof body.generateContentRequest === "object" ? body.generateContentRequest as Record<string, unknown> : body;
    if (!Array.isArray(inner.contents) || !inner.contents.length || inner.contents.length > 4000) badRequest("缺少或无效的 countTokens 请求参数");
    assertContentHasNoServerFileReferences(inner);
    const forwarded = pick(inner, generateForwardKeys);
    const respondEstimate = () => {
      res.set("X-Coda-Token-Estimate", "true");
      res.json({ totalTokens: approximateTokens(forwarded) });
    };
    const endpoint: EndpointType = "gemini";
    if (claims.tenant === "coda") {
      const ent = await readEntitlement(claims);
      if (!ent.modelIds.includes(modelId)) throw Object.assign(new Error("当前账号无权调用该模型"), { status: 403, code: "model_not_entitled" });
      assertMetadataEndpointSupported(ent.modelMetadata?.[modelId], endpoint);
      respondEstimate();
      return;
    }
    const target = await resolveSiteTarget(claims, modelId);
    const { response } = await dispatchUpstream({
      claims,
      modelId,
      endpoint,
      path: "/v1beta/models",
      pathFor: upstreamPath("countTokens"),
      method: "POST",
      body: forwarded,
      timeoutMs: 30_000,
      usageId: "",
      resolvedSiteTarget: target,
    });
    if ([404, 405, 501].includes(response.status)) {
      await response.body?.cancel().catch(() => {});
      respondEstimate();
      return;
    }
    if (!response.ok) {
      await response.body?.cancel().catch(() => {});
      throw upstreamResponseError(response.status, "上游拒绝了 countTokens 请求", response.headers.get("retry-after"));
    }
    const parsed = parseJsonObject(await readResponseTextLimited(response, 64 * 1024), "上游 countTokens 响应格式无效");
    const totalTokens = tokenCount(parsed.totalTokens);
    if (totalTokens === undefined) throw Object.assign(new Error("上游 countTokens 响应格式无效"), { status: 502 });
    res.json({ totalTokens });
  }

  return { handleModelAction };
}
