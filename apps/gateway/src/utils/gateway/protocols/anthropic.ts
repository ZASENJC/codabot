import type { Request, Response as ExpressResponse } from "express";
import { z } from "zod";
import { readResponseTextLimited, type OidcAccessTokenClaims } from "@coda/identity/oidc";
import { declaredEndpointsOf } from "@coda/identity/endpoints";
import { maxSafeInt32 } from "../schemas";
import { computeRequestHash, estimatePromptTokens, normalizeRequestId, parseBodyOrThrow, upstreamResponseError } from "../helpers";
import type { GatewayAuth } from "../auth";
import type { GatewayUpstream } from "../upstream";
import { assertEndpointSupported } from "./registry";
import { approximateTokens, parseJsonObject, tokenCount, type GatewayRelay, type StreamTracker, type TokenUsage } from "./relay";

// Anthropic Messages：/v1/messages 与 /v1/messages/count_tokens（设计文档 §7.1、§7.2）。请求按白名单字段转发，响应与事件流原样透传。

const messagesBodySchema = z.object({
  model: z.string().trim().min(1).max(256),
  messages: z.array(z.unknown()).min(1).max(4000),
  max_tokens: z.number().int().positive().max(maxSafeInt32),
  stream: z.boolean().optional(),
  tools: z.array(z.unknown()).max(512).optional(),
  request_id: z.string().optional(),
  requestId: z.string().optional(),
}).passthrough();

const countTokensBodySchema = z.object({
  model: z.string().trim().min(1).max(256),
  messages: z.array(z.unknown()).min(1).max(4000),
  tools: z.array(z.unknown()).max(512).optional(),
}).passthrough();

// 未列入的字段（service_tier、mcp_servers、container 等会产生未计价费用或依赖服务端状态）不转发。
const forwardKeys = new Set([
  "messages", "system", "metadata", "stop_sequences", "temperature", "top_p", "top_k",
  "tools", "tool_choice", "thinking", "output_config", "output_format", "context_management",
]);
const countForwardKeys = new Set(["messages", "system", "tools", "tool_choice", "thinking"]);

// 服务端执行并另行计费的工具：coda 租户由 SSO 计费，无法计价时拒绝；站点租户由站点计费，照常转发。
const serverToolPattern = /^(?:web_search|web_fetch|code_execution|mcp)/;

function assertPricedTools(claims: OidcAccessTokenClaims, tools: unknown[] | undefined) {
  if (claims.tenant !== "coda" || !tools) return;
  for (const tool of tools) {
    const type = tool && typeof tool === "object" ? (tool as { type?: unknown }).type : undefined;
    if (typeof type === "string" && serverToolPattern.test(type)) {
      throw Object.assign(new Error(`网关不支持未计价的服务端工具 ${type}`), { status: 400, code: "invalid_request", noCharge: true });
    }
  }
}

// coda 租户可用的 beta：只影响请求形态、不改变计价的开关。长上下文（context-1m 等）会触发上游加价，SSO 按基础单价结算，一律拒绝。
// ACT: 白名单按前缀匹配，新增 beta 默认拒绝；确认不影响计价后再加进来。站点租户由站点计费，原样透传。
const codaBetaPrefixes = ["prompt-caching-", "extended-cache-ttl-", "interleaved-thinking-", "fine-grained-tool-streaming-", "token-efficient-tools-", "output-128k-"];

// 只转发协议版本与 beta 开关两个头，值按字符集与长度校验；缺省版本按官方 SDK 默认值补齐。
function anthropicHeaders(req: Request, claims: OidcAccessTokenClaims): Record<string, string> {
  const version = req.get("anthropic-version")?.trim() || "2023-06-01";
  const beta = req.get("anthropic-beta")?.trim();
  if (!/^[0-9-]{1,32}$/.test(version) || (beta !== undefined && !/^[A-Za-z0-9._,\- ]{1,512}$/.test(beta))) {
    throw Object.assign(new Error("anthropic-version 或 anthropic-beta 请求头格式无效"), { status: 400, code: "invalid_request", noCharge: true });
  }
  if (beta && claims.tenant === "coda") {
    const unpriced = beta.split(",").map(item => item.trim()).filter(item => item && !codaBetaPrefixes.some(prefix => item.startsWith(prefix)));
    if (unpriced.length) {
      throw Object.assign(new Error(`网关不支持会产生未计价费用的 anthropic-beta：${unpriced.join(", ")}`), { status: 400, code: "invalid_request", noCharge: true });
    }
  }
  return { "anthropic-version": version, ...(beta ? { "anthropic-beta": beta } : {}) };
}

function pick(body: Record<string, unknown>, keys: ReadonlySet<string>): Record<string, unknown> {
  return Object.fromEntries(Object.entries(body).filter(([key, value]) => keys.has(key) && value !== undefined));
}

// Anthropic 的 input_tokens 不含缓存读写；Coda 计费的输入总量含缓存部分（与 OpenAI prompt_tokens 口径一致），缓存再分项扣减。
function readAnthropicUsage(raw: unknown, previous?: TokenUsage): TokenUsage | undefined {
  if (!raw || typeof raw !== "object") return previous;
  const usage = raw as Record<string, unknown>;
  const cacheCreation = usage.cache_creation && typeof usage.cache_creation === "object" ? usage.cache_creation as Record<string, unknown> : {};
  const output = tokenCount(usage.output_tokens) ?? previous?.outputTokens;
  const input = tokenCount(usage.input_tokens);
  if (input === undefined) {
    return previous && output !== undefined ? { ...previous, outputTokens: output } : previous;
  }
  if (output === undefined) return previous;
  const cachedTokens = tokenCount(usage.cache_read_input_tokens) ?? 0;
  const cacheCreationTokens = tokenCount(usage.cache_creation_input_tokens) ?? 0;
  const cacheCreation1hTokens = tokenCount(cacheCreation.ephemeral_1h_input_tokens) ?? 0;
  return {
    inputTokens: Math.min(maxSafeInt32, input + cachedTokens + cacheCreationTokens),
    outputTokens: output,
    ...(cachedTokens ? { cachedTokens } : {}),
    ...(cacheCreationTokens ? { cacheCreationTokens } : {}),
    ...(cacheCreation1hTokens ? { cacheCreation1hTokens } : {}),
  };
}

function createMessagesTracker(): StreamTracker {
  const state = { completed: false, sawOutput: false, usage: undefined as TokenUsage | undefined };
  return {
    get completed() { return state.completed; },
    get sawOutput() { return state.sawOutput; },
    get usage() { return state.usage; },
    onFrame(event, data) {
      const payload = parseJsonObject(data, "上游 Messages 流式数据帧格式无效");
      const type = typeof payload.type === "string" ? payload.type : event;
      if (type === "error" || payload.error) throw Object.assign(new Error("上游 Messages 流式响应返回错误"), { status: 502 });
      if (type === "message_start") {
        const message = payload.message && typeof payload.message === "object" ? payload.message as Record<string, unknown> : {};
        state.usage = readAnthropicUsage(message.usage, state.usage);
      } else if (type === "content_block_start" || type === "content_block_delta") {
        state.sawOutput = true;
      } else if (type === "message_delta") {
        state.usage = readAnthropicUsage(payload.usage, state.usage);
      } else if (type === "message_stop") {
        state.completed = true;
      }
    },
  };
}

export function createAnthropic({ authenticateRequest, resolveSiteTarget, readEntitlement, dispatchUpstream }: GatewayAuth & GatewayUpstream, { relay, contextBudget }: GatewayRelay) {
  async function handleMessages(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const body = parseBodyOrThrow(messagesBodySchema, req.body, "缺少或无效的 Messages 请求参数") as z.infer<typeof messagesBodySchema> & Record<string, unknown>;
    assertPricedTools(claims, body.tools);
    const headers = anthropicHeaders(req, claims);
    const modelId = body.model;
    const requestId = normalizeRequestId(req, body.request_id ?? body.requestId);
    const isStream = body.stream === true;
    const resolvedSiteTarget = claims.tenant === "coda" ? undefined : await resolveSiteTarget(claims, modelId);
    const { budget, declared } = await contextBudget(claims, modelId);
    const forwarded = pick(body, forwardKeys);

    await relay({
      req,
      res,
      claims,
      endpoint: "anthropic",
      modelId,
      requestId,
      requestHash: computeRequestHash(req, modelId, body),
      hold: {
        mediaType: "text",
        allowedBillingModes: ["tokens", "perCall"],
        estimatedInputTokens: estimatePromptTokens({ messages: body.messages, system: body.system, tools: body.tools }, budget, declared),
        maxTokens: body.max_tokens,
      },
      requestPath: "/v1/messages",
      path: "/v1/messages",
      stream: isStream,
      body: effectiveMaxTokens => ({ ...forwarded, model: modelId, max_tokens: effectiveMaxTokens, stream: isStream }),
      extraHeaders: headers,
      ...(resolvedSiteTarget ? { resolvedSiteTarget } : {}),
      maxResponseBytes: 2 * 1024 * 1024,
      tracker: createMessagesTracker,
      readResult: text => {
        const parsed = parseJsonObject(text, "上游 Messages 响应格式无效");
        if (parsed.type !== "message" || !Array.isArray(parsed.content) || parsed.error) {
          throw Object.assign(new Error("上游 Messages 响应格式无效"), { status: 502 });
        }
        const usage = readAnthropicUsage(parsed.usage);
        return {
          ...(usage ? { usage } : {}),
          contentType: "application/json",
          receipt: {
            object: "anthropic.message.summary",
            id: typeof parsed.id === "string" ? parsed.id : "",
            model: modelId,
            stop_reason: typeof parsed.stop_reason === "string" ? parsed.stop_reason : null,
            ...(usage ? { usage: { input_tokens: usage.inputTokens, output_tokens: usage.outputTokens } } : {}),
          },
        };
      },
      label: "Messages 请求",
    });
  }

  // count_tokens 不计费、不预扣，仍做鉴权、权益与端点校验。站点先转发上游；上游未开放（404/405/501）或 coda 租户时，
  // 按约 3 字节一个 token 本地估算，并以 X-Coda-Token-Estimate 头标注。
  // ACT: coda 租户的分组令牌只在预扣快照里绑定，count_tokens 不预扣，因此只做本地估算；需要精确计数时再为它建立免预扣的路由读取。
  async function handleCountTokens(req: Request, res: ExpressResponse) {
    const claims = await authenticateRequest(req);
    const body = parseBodyOrThrow(countTokensBodySchema, req.body, "缺少或无效的 count_tokens 请求参数") as z.infer<typeof countTokensBodySchema> & Record<string, unknown>;
    const modelId = body.model;
    const forwarded = pick(body, countForwardKeys);
    const respondEstimate = () => {
      res.set("X-Coda-Token-Estimate", "true");
      res.json({ input_tokens: approximateTokens(forwarded) });
    };
    if (claims.tenant === "coda") {
      const ent = await readEntitlement(claims);
      if (!ent.modelIds.includes(modelId)) throw Object.assign(new Error("当前账号无权调用该模型"), { status: 403, code: "model_not_entitled" });
      assertEndpointSupported(declaredEndpointsOf(ent.modelMetadata?.[modelId]), "anthropic");
      respondEstimate();
      return;
    }
    const headers = anthropicHeaders(req, claims);
    const target = await resolveSiteTarget(claims, modelId);
    const { response } = await dispatchUpstream({
      claims,
      modelId,
      endpoint: "anthropic",
      path: "/v1/messages/count_tokens",
      method: "POST",
      body: { ...forwarded, model: modelId },
      extraHeaders: headers,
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
      throw upstreamResponseError(response.status, "上游拒绝了 count_tokens 请求", response.headers.get("retry-after"));
    }
    const parsed = parseJsonObject(await readResponseTextLimited(response, 64 * 1024), "上游 count_tokens 响应格式无效");
    const inputTokens = tokenCount(parsed.input_tokens);
    if (inputTokens === undefined) throw Object.assign(new Error("上游 count_tokens 响应格式无效"), { status: 502 });
    res.json({ input_tokens: inputTokens });
  }

  return { handleMessages, handleCountTokens };
}
