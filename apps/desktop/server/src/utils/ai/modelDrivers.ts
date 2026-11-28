import { randomUUID } from "node:crypto";
import type { MessageCreateParamsStreaming } from "@anthropic-ai/sdk/resources/beta/messages/messages";
import type { ChatCompletionCreateParamsStreaming } from "openai/resources/chat/completions";
import type { ResponseCreateParamsStreaming } from "openai/resources/responses/responses";
import type { AiAssistantMessage, AiEventStream } from "@coda/contracts/ai";
import { createAiEventStream, createAiStreams, type AiDriverRequest } from "@coda/server-kit/ai";
import { openAiCompat, openAiResponsesCompat } from "./modelCompat";
import { preferredOpenAiProtocol } from "./modelCatalog";
import { projectContext, type DriverModel, type DriverProtocol } from "./driverContext";
import { chatEvents, chatPayload } from "./chatProtocol";
import { messagesEvents, messagesRequest } from "./messagesProtocol";
import { messagesFrames } from "./messagesFrames";
import { responsesPayload } from "./responsesPayload";
import { responsesEvents } from "./responsesEvents";

function describe(request: AiDriverRequest, api: DriverProtocol): DriverModel {
  const { model, baseUrl } = request.configured;
  const reasoning = api === "openai-responses" ? Boolean(model.reasoning) : api === "anthropic-messages" && Boolean(request.reasoning);
  return { api, baseUrl, id: model.id, name: model.label, provider: "coda", input: ["text", "image"], reasoning,
    contextWindow: model.contextWindow, maxTokens: model.maxOutputTokens, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
    ...(api === "openai-completions" ? { compat: openAiCompat } : api === "openai-responses" ? { compat: openAiResponsesCompat } : {}),
    ...(api === "openai-responses" && reasoning ? { thinkingLevelMap: { off: "none", minimal: "minimal", low: "low", medium: "medium",
      high: "high", xhigh: "xhigh", max: model.reasoning === "ultra" ? "ultra" : "max" } } : {}),
  };
}

async function exchange(request: AiDriverRequest, model: DriverModel, message: AiAssistantMessage, events: AiEventStream) {
  const { signal, apiKey, fetch } = request;
  // 只向宿主选定的端点派发；超时沿用 SDK 默认值，重试由宿主统一处理。
  const transport = { fetch, fetchOptions: { redirect: "error" as const }, maxRetries: 0, dangerouslyAllowBrowser: true };
  const context = projectContext(request.context, model);
  if (model.api === "anthropic-messages") {
    const { body, headers } = messagesRequest(request, model, context);
    const oauth = apiKey.includes("sk-ant-oat");
    const { default: Anthropic } = await import("@anthropic-ai/sdk");
    // 凭据由宿主逐请求显式选择，SDK 不应查找其他本机凭据。
    class MessagesClient extends Anthropic {
      protected override _shouldResolveDefaultCredentials(): boolean { return false; }
    }
    const client = new MessagesClient({ baseURL: model.baseUrl, apiKey: oauth ? null : apiKey, authToken: oauth ? apiKey : null,
      defaultHeaders: headers, ...transport });
    const changed = await request.onPayload?.(body, model);
    const params = changed === undefined ? body : { ...changed as object, stream: true };
    const response = await client.beta.messages.create(params as unknown as MessageCreateParamsStreaming, { signal }).asResponse();
    events.push({ type: "start", partial: message });
    await messagesEvents(messagesFrames(response, signal), message, events, request);
    return;
  }
  // 会话请求沿用会话 ID，单次请求补随机 ID，满足要求会话跟踪的上游；session_id 带下划线，经 Nginx 等入口会被丢弃，另带 X-Session-ID。
  const session = model.api === "openai-responses" ? request.sessionId?.trim() || `coda-oneshot-${randomUUID().slice(0, 16)}` : undefined;
  const { default: OpenAI } = await import("openai");
  const client = new OpenAI({ baseURL: model.baseUrl, apiKey, ...transport,
    ...(session ? { defaultHeaders: { "x-session-id": session, session_id: session, "x-client-request-id": session } } : {}) });
  const body = model.api === "openai-responses" ? responsesPayload({ ...request, sessionId: session }, model, context) : chatPayload(request, model, context);
  const changed = await request.onPayload?.(body, model);
  const params = changed === undefined ? body : changed;
  if (model.api === "openai-completions") {
    const stream = await client.chat.completions.create(params as ChatCompletionCreateParamsStreaming, { signal });
    events.push({ type: "start", partial: message });
    await chatEvents(stream, message, events, model.baseUrl);
  } else {
    const stream = await client.responses.create(params as ResponseCreateParamsStreaming, { signal });
    events.push({ type: "start", partial: message });
    await responsesEvents(stream, message, events);
  }
}

function describeError(error: unknown, api: DriverProtocol): string {
  if (!(error instanceof Error)) return JSON.stringify(error) ?? String(error);
  if (api === "anthropic-messages" || !("status" in error) || typeof error.status !== "number") return error.message;
  const data = "error" in error ? error.error : undefined;
  const body = data && typeof data === "object" && Object.keys(data).length ? JSON.stringify(data) : undefined;
  const detail = body && body.length > 4000 ? `${body.slice(0, 4000)}... [truncated ${body.length - 4000} chars]` : body;
  const hasBody = !detail || error.message.includes(detail);
  if (api === "openai-responses") return `coda API error (${error.status}): ${hasBody ? error.message : detail}`;
  return hasBody ? error.message : `${error.status}: ${detail}`;
}

function streamProtocol(api: DriverProtocol, request: AiDriverRequest): AiEventStream {
  const events = createAiEventStream(), model = describe(request, api);
  const message: AiAssistantMessage = { role: "assistant", api, provider: model.provider, model: model.id, content: [], timestamp: Date.now(),
    stopReason: "pending", usage: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0, cost: { ...model.cost, total: 0 } } };
  void (async () => {
    try {
      await exchange(request, model, message, events);
      if (request.signal.aborted) throw new Error("Request was aborted");
      if (message.stopReason === "pending" || message.stopReason === "error" || message.stopReason === "aborted") throw new Error(message.errorMessage || "An unknown error occurred");
      events.push({ type: "done", reason: message.stopReason, message });
    } catch (error) {
      message.stopReason = request.signal.aborted ? "aborted" : "error";
      message.errorMessage = describeError(error, api);
      events.push({ type: "error", reason: message.stopReason, error: message });
    } finally { events.end(); }
  })();
  return events;
}

export const { streamAi, streamAnthropicAi, streamCompletionsAi, streamResponsesAi } = createAiStreams({
  preferredOpenAiProtocol,
  anthropicMessages: request => streamProtocol("anthropic-messages", request),
  openAiCompletions: request => streamProtocol("openai-completions", request),
  openAiResponses: request => streamProtocol("openai-responses", request),
});
