import { createAssistantMessageEventStream, type AssistantMessage, type Context, type Model, type SimpleStreamOptions } from "@earendil-works/pi-ai";
import { convertMessages } from "@earendil-works/pi-ai/api/openai-completions";
import { parseCustomModelKey } from "@coda/contracts/customModel";
import type { SiteModelPricing, TenantId } from "@coda/identity/types";
import { openAiCompat, streamAi, streamAnthropicAi, type readAiReferences } from "@/utils/ai";
import { getRequestFiles } from "@/utils/ai/requestFiles";
import { createCloudModelCatalog } from "@/utils/modelCatalog";
import * as desktopAccount from "@/utils/desktop/account";
import { desktopProjectSession, readDesktopManifestAllowOffline } from "@/utils/desktop/manifest";
import * as desktopProviders from "@/utils/desktop/providers";

export type DesktopAiCatalogModel = {
  providerLabel: string; customProviderId?: string; protocol: "openai-completions" | "anthropic-messages"; modelId: string; label: string;
  streaming: boolean; toolCalls: boolean; contextWindow: number; maxOutputTokens: number; reasoningLevels: [];
  category?: string; categoryOrder?: number; group?: string; groups?: string[]; vendor?: string; pricing?: SiteModelPricing;
};

function createDesktopCatalog() {
  return createCloudModelCatalog({
    ...process.env,
    CODA_SSO_ORIGIN: desktopAccount.ssoOrigin(),
  });
}

export async function readDesktopProject(directory: string, projectId?: string) {
  const { siteId, boundSiteId, projectId: id, origin, userId } = await readDesktopManifestAllowOffline(directory, projectId);
  return { siteId, boundSiteId, projectId: id, origin, userId };
}

function sanitize<T>(value: T, directory: string): T {
  const paths = [...new Set([directory, directory.replaceAll("\\", "/"), directory.replaceAll("/", "\\")].filter(path => path.length > 1))];
  function visit(item: unknown): unknown {
    if (typeof item === "string") {
      if (item.startsWith("data:")) return item;
      let text = item;
      for (const path of paths) text = text.replaceAll(path, "{workspace}");
      return text;
    }
    if (Array.isArray(item)) return item.map(visit);
    if (item && typeof item === "object") return Object.fromEntries(Object.entries(item).map(([key, value]) => [key, visit(value)]));
    return item;
  }
  return visit(value) as T;
}

// 账号模型在前，自定义模型以独立标识追加；网关不可用（未登录、断网、故障）时只返回自定义模型，网关错误随结果带回。
async function desktopTextCatalog(siteId?: TenantId, signal?: AbortSignal) {
  const customModels: DesktopAiCatalogModel[] = (await desktopProviders.listEnabledCustomTextModels()).map(entry => entry.model);
  try {
    const { session, modelIds, modelMetadata } = await desktopAccount.listGatewayModels(siteId, signal);
    const gatewayModels = createDesktopCatalog().text(session.profile.issuer, modelIds, modelMetadata) as DesktopAiCatalogModel[];
    return { session, models: [...gatewayModels, ...customModels] };
  } catch (error) {
    if (signal?.aborted) throw error;
    return { gatewayError: error, models: customModels };
  }
}

export async function listDesktopAiModels(siteId?: TenantId, signal?: AbortSignal): Promise<DesktopAiCatalogModel[]> {
  return (await desktopTextCatalog(siteId, signal)).models;
}

// 自定义模型直接查本机配置，不读取账号会话、不请求网关。
export async function findDesktopAiModel(project: Awaited<ReturnType<typeof readDesktopProject>>, modelId: string, signal?: AbortSignal): Promise<DesktopAiCatalogModel | undefined> {
  if (parseCustomModelKey(modelId)) return (await desktopProviders.resolveCustomTextModel(modelId))?.model;
  return (await listDesktopAiModels((await desktopProjectSession(project))?.tenant, signal)).find(model => model.modelId === modelId);
}

export async function fetchDesktopAi(input: {
  directory: string; projectId?: string; requestId: string; modelId: string; context: Context;
  references?: unknown[]; messages?: unknown[]; signal?: AbortSignal;
}) {
  const project = await readDesktopProject(input.directory, input.projectId);
  const context = sanitize(input.context, input.directory);
  const references = sanitize(input.references, input.directory) as Awaited<ReturnType<typeof readAiReferences>> | undefined;
  const messages = sanitize(input.messages, input.directory);
  const toolHistory = context.messages.some(message => message.role === "toolResult" || message.role === "assistant" && message.content.some(part => part.type === "toolCall"));
  const rawToolHistory = messages?.some(message => {
    const value = message as { role?: unknown; tool_calls?: unknown };
    return value.role === "tool" || value.role === "assistant" && Array.isArray(value.tool_calls) && value.tool_calls.length > 0;
  });

  // 自定义模型只经本机供应商配置路由，与登录状态、工程绑定和网关可用性无关。
  const customSelected = Boolean(parseCustomModelKey(input.modelId));
  const custom = customSelected ? await desktopProviders.resolveCustomTextModel(input.modelId) : undefined;
  if (customSelected && !custom) throw Object.assign(new Error("所选自定义供应商已停用或模型已移除，请重新选择"), { status: 409 });
  if (!custom && project.origin === "cloud" && (!project.boundSiteId || !project.userId)) {
    throw Object.assign(new Error("工程尚未绑定云端账号，只能使用自定义供应商模型"), { status: 409 });
  }
  const catalog = custom ? undefined : await desktopTextCatalog(project.origin === "cloud" ? project.siteId : undefined, input.signal);
  const selected = custom?.model ?? catalog?.models.find(item => item.modelId === input.modelId);
  if (!selected) {
    const status = (catalog?.gatewayError as { status?: number } | undefined)?.status;
    if (status === 401) throw Object.assign(new Error("尚未登录账号，请登录后使用账号模型，或改选自定义供应商模型"), { status: 401 });
    if (catalog?.gatewayError) throw catalog.gatewayError;
    throw Object.assign(new Error("所选文本模型未开放或已下线，请重新选择"), { status: 400 });
  }
  if (!selected.streaming) throw Object.assign(new Error("所选文本模型未开放流式生成"), { status: 400 });
  if ((context.tools?.length || toolHistory || rawToolHistory) && !selected.toolCalls) {
    throw Object.assign(new Error("所选文本模型未声明工具调用能力"), { status: 400 });
  }

  let target: { apiKey: string; baseUrl: string; anthropic: boolean; modelId: string };
  if (custom) {
    const anthropic = custom.model.protocol === "anthropic-messages";
    target = { apiKey: custom.apiKey, baseUrl: anthropic ? desktopProviders.toAnthropicBaseUrl(custom.baseUrl) : custom.v1BaseUrl, anthropic, modelId: custom.upstreamModelId };
  } else {
    const listed = catalog!.session!;
    const current = await desktopProjectSession(project);
    if (!current || current.userId !== listed.userId || current.tenant !== listed.tenant || current.credentials.sessionId !== listed.credentials.sessionId) {
      throw Object.assign(new Error("登录账号已切换，请重试"), { status: 409 });
    }
    target = { apiKey: current.credentials.accessToken, baseUrl: `${desktopAccount.gatewayOrigin()}/v1`, anthropic: false, modelId: selected.modelId };
  }

  let upstreamStatus: number | undefined;
  let upstreamReason: string | undefined;
  let hasOutput = false;
  const configured = {
    provider: { apiKey: target.apiKey },
    model: { id: target.modelId, label: selected.label, contextWindow: selected.contextWindow, maxOutputTokens: selected.maxOutputTokens },
    baseUrl: target.baseUrl,
  };
  const streamOptions = {
    requestId: input.requestId,
    messages,
    onResponse: ({ status, reason }: { status: number; reason?: string }) => { upstreamStatus = status; upstreamReason = reason; },
  };
  const signal = input.signal ?? new AbortController().signal;
  // Anthropic 由 pi-ai 从原始上下文转换，不使用调用方预转换的 OpenAI 消息。
  const stream = target.anthropic
    ? streamAnthropicAi(configured, context, signal, references ?? [], streamOptions)
    : streamAi(configured, context, signal, references ?? [], streamOptions);
  const encoder = new TextEncoder();
  const readable = new ReadableStream<Uint8Array>({
    async start(controller) {
      const send = (event: object) => controller.enqueue(encoder.encode(`data: ${JSON.stringify(event)}\n\n`));
      try {
        for await (const event of stream) {
          if (event.type === "text_delta" || event.type === "thinking_delta") {
            hasOutput = true;
            send({ type: event.type === "text_delta" ? "text" : "reasoning", delta: event.delta });
          } else if (event.type === "toolcall_start" || event.type === "toolcall_delta" || event.type === "toolcall_end") {
            hasOutput = true;
          }
        }
        const message = await stream.result();
        if (message.stopReason === "error" || message.stopReason === "aborted") {
          const rejected = !hasOutput && upstreamStatus !== undefined && upstreamStatus >= 400 && upstreamStatus < 500 && upstreamStatus !== 429;
          const errorMessage = rejected
            ? (upstreamReason ? `上游拒绝（HTTP ${upstreamStatus}）：${upstreamReason}` : `上游拒绝（HTTP ${upstreamStatus}）`)
            : message.errorMessage || "模型请求未完成";
          send({ type: "error", message: errorMessage });
        } else {
          send({ type: "done", message });
        }
      } catch (error) {
        const rejected = !hasOutput && upstreamStatus !== undefined && upstreamStatus >= 400 && upstreamStatus < 500 && upstreamStatus !== 429;
        const errorMessage = rejected
          ? (upstreamReason ? `上游拒绝（HTTP ${upstreamStatus}）：${upstreamReason}` : `上游拒绝（HTTP ${upstreamStatus}）`)
          : error instanceof Error && error.message ? error.message : "文本生成未完成";
        send({ type: "error", message: errorMessage });
      } finally {
        controller.close();
      }
    },
  });
  return new Response(readable, { status: 200, headers: { "Content-Type": "text/event-stream; charset=utf-8" } });
}

function emptyUsage() {
  return { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0,
    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } };
}

export function desktopAiModel(model: Pick<DesktopAiCatalogModel, "modelId" | "label" | "contextWindow" | "maxOutputTokens">): Model<"openai-completions"> {
  return {
    id: model.modelId, name: model.label, provider: "newApi", api: "openai-completions", baseUrl: "", compat: openAiCompat,
    reasoning: false, input: ["text", "image"], cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
    contextWindow: model.contextWindow, maxTokens: model.maxOutputTokens,
  };
}

export function streamDesktopAi(directory: string, model: Model<"openai-completions">, context: Context, options?: SimpleStreamOptions) {
  const output = createAssistantMessageEventStream();
  void (async () => {
    const partial: AssistantMessage = {
      role: "assistant", content: [], api: model.api, provider: model.provider, model: model.id,
      timestamp: Date.now(), stopReason: "pending", usage: emptyUsage(),
    };
    let started = false;
    let finished = false;
    let contentIndex = -1;
    let activeKind: "text" | "thinking" | undefined;
    const start = () => {
      if (started) return;
      started = true;
      output.push({ type: "start", partial });
    };
    const closeContent = () => {
      if (activeKind === undefined || contentIndex < 0) return;
      const part = partial.content[contentIndex];
      if (activeKind === "text" && part?.type === "text") output.push({ type: "text_end", contentIndex, content: part.text, partial });
      if (activeKind === "thinking" && part?.type === "thinking") output.push({ type: "thinking_end", contentIndex, content: part.thinking, partial });
      activeKind = undefined;
    };
    const delta = (kind: "text" | "thinking", value: string) => {
      start();
      if (activeKind !== kind) {
        closeContent();
        contentIndex++;
        partial.content.push(kind === "text" ? { type: "text", text: "" } : { type: "thinking", thinking: "" });
        activeKind = kind;
        output.push({ type: kind === "text" ? "text_start" : "thinking_start", contentIndex, partial });
      }
      const part = partial.content[contentIndex];
      if (part?.type === "text" && kind === "text") part.text += value;
      if (part?.type === "thinking" && kind === "thinking") part.thinking += value;
      output.push({ type: kind === "text" ? "text_delta" : "thinking_delta", contentIndex, delta: value, partial });
    };
    try {
      options?.signal?.throwIfAborted();
      const converted = convertMessages({ ...model, compat: openAiCompat }, sanitize(context, directory), openAiCompat);
      const initial = { model: model.id, messages: converted, stream: true };
      const payload = await options?.onPayload?.(initial, model) ?? initial;
      if (!payload || typeof payload !== "object" || !Array.isArray((payload as { messages?: unknown }).messages)) throw new Error("本机模型消息转换失败");
      const messages = (payload as { messages: unknown[] }).messages;
      const imageBytes = getRequestFiles({ messages }).filter(file => file.mimeType.toLowerCase().startsWith("image/")).reduce((sum, file) => sum + file.inlineBytes, 0);
      if (imageBytes > 20 * 1024 * 1024 || Buffer.byteLength(JSON.stringify(messages), "utf8") > 32 * 1024 * 1024) {
        throw new Error("模型请求超过附件或请求体字节预算，请减少附件或上下文后重试");
      }
      const response = await fetchDesktopAi({ directory, requestId: crypto.randomUUID(), modelId: model.id, context, messages, signal: options?.signal });
      const reader = response.body!.pipeThrough(new TextDecoderStream()).getReader();
      let buffer = "";
      try {
        while (true) {
          const next = await reader.read();
          if (next.done) break;
          buffer += next.value;
          let boundary = buffer.indexOf("\n\n");
          while (boundary >= 0) {
            const block = buffer.slice(0, boundary);
            buffer = buffer.slice(boundary + 2);
            boundary = buffer.indexOf("\n\n");
            const data = block.split("\n").filter(line => line.startsWith("data:")).map(line => line.slice(5).trimStart()).join("\n");
            if (!data) continue;
            const event = JSON.parse(data) as { type?: string; delta?: unknown; message?: unknown };
            if (event.type === "text" || event.type === "reasoning") {
              if (typeof event.delta !== "string") throw new Error("云端文本增量格式无效");
              delta(event.type === "text" ? "text" : "thinking", event.delta);
              continue;
            }
            if (event.type === "error") throw new Error(typeof event.message === "string" && event.message.trim() ? event.message : "文本生成未完成，结果待确认；请勿重放原请求");
            if (event.type !== "done") continue;
            const message = event.message as AssistantMessage;
            if (message?.role !== "assistant" || !Array.isArray(message.content) || !["stop", "length", "toolUse", "deferred"].includes(message.stopReason)) {
              throw new Error("模型返回消息不完整");
            }
            closeContent();
            start();
            for (const part of message.content.filter(part => part.type === "toolCall")) {
              contentIndex++;
              partial.content.push(part);
              output.push({ type: "toolcall_start", contentIndex, partial });
              output.push({ type: "toolcall_end", contentIndex, toolCall: part, partial });
            }
            output.push({ type: "done", reason: message.stopReason as "stop" | "length" | "toolUse" | "deferred", message });
            finished = true;
          }
        }
      } finally {
        await reader.cancel().catch(() => {});
        reader.releaseLock();
      }
      if (!finished) throw new Error("文本数据流提前结束，结果待确认");
    } catch (error) {
      start();
      closeContent();
      const reason = options?.signal?.aborted ? "aborted" : "error";
      output.push({ type: "error", reason, error: {
        ...partial, stopReason: reason, errorMessage: error instanceof Error ? error.message : "文本请求失败",
      } });
    } finally { output.end(); }
  })();
  return output;
}
