import { createAssistantMessageEventStream, getCurrentTools, normalizeContext, type AssistantMessage, type Context, type Model, type SimpleStreamOptions, type TranscriptContext } from "@earendil-works/pi-ai";
import { splitThinkingChain } from "@coda/bot";
import { parseCustomModelKey } from "@coda/contracts/customModel";
import { isEmbeddingModelId } from "@coda/providers/compat";
import { modelThinkingLevels, sdkThinkingLevel, type ThinkingLevel } from "@coda/contracts/modelReasoning";
import type { SiteModelPricing, TenantId } from "@coda/identity/types";
import {
  createModelRetry,
  type ModelRetryUpdate,
  type StreamAiResponseDetail,
  type StreamAiOptions,
  openAiCompat,
  openAiResponsesCompat,
  resolveOpenAiProtocolOrder,
  streamAi,
  streamAnthropicAi,
  type AiRequestPurpose,
  type OpenAiProtocolMode,
  type OpenAiWireProtocol,
  type readAiReferences,
} from "@/utils/ai";
import { createCloudModelCatalog } from "@/utils/modelCatalog";
import * as desktopAccount from "@/utils/desktop/account";
import { accountEpochHeader, accountTenantHeader, accountVaultProxyTokenHeader } from "@/utils/desktop/accountVaultAuthority";
import { desktopProjectSession, readDesktopManifestAllowOffline } from "@/utils/desktop/manifest";
import {
  cancelModelRequest,
  customModelEndpoint,
  isOnlineModelGatewayExpected,
  modelDeviceAccessHeader,
  modelIdHeader,
  modelRequestIdHeader,
  onlineModelEndpoint,
  preflightCustomModel,
  preflightOnlineModel,
  type ModelGatewayProtocol,
} from "@/utils/desktop/modelGatewayAuthority";
import * as desktopProviders from "@/utils/desktop/providers";
import { officialContextWindow, officialMaxOutputTokens, officialThinkingLevels, officialWireProtocol } from "@/utils/desktop/officialModels";
import { isCloudRelayActive } from "@/utils/mobileLink/cloudRelay";
import { recordModelUsage } from "@/utils/usage";

export type DesktopAiCatalogModel = {
  providerLabel: string;
  customProviderId?: string;
  protocol: "openai-completions" | "openai-responses" | "anthropic-messages";
  protocolMode?: OpenAiProtocolMode;
  preferredProtocol?: OpenAiWireProtocol;
  supportedProtocols?: OpenAiWireProtocol[];
  modelId: string;
  label: string;
  streaming: boolean; toolCalls: boolean; contextWindow: number; maxOutputTokens: number; reasoningLevels: ThinkingLevel[];
  category?: string; categoryOrder?: number; group?: string; groups?: string[]; vendor?: string; pricing?: SiteModelPricing;
};

export function gatewayProtocolScopeKey(tenant: TenantId, group?: string) {
  return `gateway:${desktopAccount.gatewayOrigin()}\0${tenant}\0${group ?? ""}`;
}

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

const openThinkTagPrefixPattern = /^<(?:t(?:h(?:i(?:n(?:k(?:i(?:n(?:g)?)?)?)?|o(?:u(?:g(?:h(?:t)?)?)?)?)?)?)?(?:\s[^>]*)?)?$/i;
const leadingOpenThinkTagPattern = /^(<(?:think|thinking|thought)(?:\s[^>]*)?>)/i;
const anyThinkTagPattern = /<(\/?)(?:think|thinking|thought)\b[^>]*>/gi;
const vetContextConfirmedPattern = /^vet_context:\s*\r?\n\s*-/i;

function mayBecomeLeakedThinkingPrefix(trimmed: string): boolean {
  if (!trimmed) return true;
  const first = trimmed[0]!;
  if (first === "<") {
    return trimmed.length < 64 && openThinkTagPrefixPattern.test(trimmed);
  }
  if (first === "v" || first === "V") {
    if (trimmed.length >= 24) return false;
    const lower = trimmed.toLowerCase();
    return "vet_context:".startsWith(lower) || /^vet_context:\s*$/i.test(trimmed);
  }
  return false;
}

// 净化发往上游模型的历史消息：剥除存量会话正文中曾被反代混入的思考链（防止少样本示范传染），并过滤 Anthropic 下无签名的剥离思考块。
function sanitizeUpstreamContext<T extends Context>(context: T, anthropic: boolean): T {
  let changed = false;
  const messages = context.messages.map(message => {
    if (message.role !== "assistant" || !Array.isArray(message.content)) return message;
    let msgChanged = false;
    const nextParts: AssistantMessage["content"] = [];
    for (const part of message.content) {
      if (part.type === "thinking") {
        if (anthropic && !part.redacted && !part.thinkingSignature?.trim()) {
          msgChanged = true;
          continue;
        }
        nextParts.push(part);
        continue;
      }
      if (part.type === "text") {
        const split = splitThinkingChain(part.text);
        if (split.thinking) {
          msgChanged = true;
          if (split.text) nextParts.push({ ...part, text: split.text });
          continue;
        }
      }
      nextParts.push(part);
    }
    if (!msgChanged) return message;
    changed = true;
    if (nextParts.length === 0) {
      nextParts.push({ type: "text", text: "…" });
    }
    return { ...message, content: nextParts };
  });
  return changed ? { ...context, messages } : context;
}

// 将上游反代未拆分而混入 text 块开头的 `<thought>` / `<thinking>` / `vet_context:` 思考链归一化为独立的 thinking 与 text 块。
function normalizeAssistantMessageThinking(message: AssistantMessage): AssistantMessage {
  if (message.content.some(part => part.type === "thinking")) return message;
  let changed = false;
  const nextContent: AssistantMessage["content"] = [];
  for (const part of message.content) {
    if (part.type !== "text") {
      nextContent.push(part);
      continue;
    }
    const split = splitThinkingChain(part.text);
    if (!split.thinking) {
      nextContent.push(part);
      continue;
    }
    changed = true;
    nextContent.push({ type: "thinking", thinking: split.thinking });
    if (split.text) {
      nextContent.push({ ...part, text: split.text });
    }
  }
  return changed ? { ...message, content: nextContent } : message;
}

// 流式拦截器：普通首字零延迟透传；命中前置 `<thought>`/`<thinking>` 或 `vet_context:` 时拆分为 reasoning 与 text 事件。
function createStreamingThoughtFilter(send: (event: { type: "text" | "reasoning"; delta: string }) => void) {
  let mode: "probing" | "xmlTag" | "vetContext" | "passthrough" = "probing";
  let sawNativeThinking = false;
  let buffer = "";
  let xmlDepth = 0;

  const flushXmlStream = (final: boolean) => {
    while (buffer) {
      if (xmlDepth === 0) {
        const leadingOpen = leadingOpenThinkTagPattern.exec(buffer);
        if (leadingOpen) {
          const skip = buffer.indexOf(leadingOpen[1]!) + leadingOpen[1]!.length;
          buffer = buffer.slice(skip);
          xmlDepth = 1;
          continue;
        }
        const trimmed = buffer.trimStart();
        if (!final && mayBecomeLeakedThinkingPrefix(trimmed) && trimmed.startsWith("<")) return;
        const cleanStart = buffer.replace(/^\r?\n/, "");
        buffer = "";
        mode = "passthrough";
        if (cleanStart) send({ type: "text", delta: cleanStart });
        return;
      }

      anyThinkTagPattern.lastIndex = 0;
      const match = anyThinkTagPattern.exec(buffer);
      if (match) {
        const idx = match.index;
        const before = buffer.slice(0, idx);
        if (before) send({ type: "reasoning", delta: before });
        const isClose = match[1] === "/";
        xmlDepth = isClose ? Math.max(0, xmlDepth - 1) : xmlDepth + 1;
        buffer = buffer.slice(idx + match[0].length);
        continue;
      }

      if (final) {
        if (buffer) send({ type: "reasoning", delta: buffer });
        buffer = "";
        return;
      }

      const lastLt = buffer.lastIndexOf("<");
      if (lastLt >= 0 && buffer.length - lastLt < 16) {
        const safe = buffer.slice(0, lastLt);
        if (safe) send({ type: "reasoning", delta: safe });
        buffer = buffer.slice(lastLt);
      } else {
        send({ type: "reasoning", delta: buffer });
        buffer = "";
      }
      return;
    }
  };

  return {
    onThinkingDelta(delta: string) {
      if (!delta) return;
      if (mode === "probing" && buffer) {
        send({ type: "text", delta: buffer });
        buffer = "";
      }
      sawNativeThinking = true;
      mode = "passthrough";
      send({ type: "reasoning", delta });
    },
    onTextDelta(delta: string) {
      if (!delta) return;
      if (sawNativeThinking || mode === "passthrough") {
        send({ type: "text", delta });
        return;
      }
      buffer += delta;
      if (mode === "vetContext") return;
      if (mode === "xmlTag") {
        flushXmlStream(false);
        return;
      }

      const trimmed = buffer.trimStart();
      if (!trimmed) {
        if (buffer.length > 64) {
          send({ type: "text", delta: buffer });
          buffer = "";
          mode = "passthrough";
        }
        return;
      }
      const openMatch = leadingOpenThinkTagPattern.exec(trimmed);
      if (openMatch) {
        const openIdx = buffer.indexOf(openMatch[1]!);
        buffer = buffer.slice(openIdx + openMatch[1]!.length);
        mode = "xmlTag";
        xmlDepth = 1;
        flushXmlStream(false);
        return;
      }
      if (vetContextConfirmedPattern.test(trimmed)) {
        mode = "vetContext";
        return;
      }
      if (mayBecomeLeakedThinkingPrefix(trimmed)) return;

      send({ type: "text", delta: buffer });
      buffer = "";
      mode = "passthrough";
    },
    finish() {
      if (mode === "probing" && buffer) {
        const split = splitThinkingChain(buffer);
        if (split.thinking) send({ type: "reasoning", delta: split.thinking });
        if (split.text) send({ type: "text", delta: split.text });
      } else if (mode === "xmlTag") {
        flushXmlStream(true);
      } else if (mode === "vetContext" && buffer) {
        const split = splitThinkingChain(buffer);
        if (split.thinking) send({ type: "reasoning", delta: split.thinking });
        if (split.text) send({ type: "text", delta: split.text });
      }
      buffer = "";
      mode = "passthrough";
    },
  };
}

function declaredContextWindow(spec: unknown) {
  const value = spec && typeof spec === "object" ? (spec as { contextWindow?: unknown }).contextWindow : undefined;
  return typeof value === "number" && value > 0 ? value : undefined;
}

// 账号模型在前，自定义模型以独立标识追加；接力连接仅允许使用当前登录账号的模型，不包含本机离线自定义供应商。
async function desktopTextCatalog(siteId?: TenantId, signal?: AbortSignal, fresh = false) {
  const relayOnlyAccount = isCloudRelayActive();
  const customModels: DesktopAiCatalogModel[] = relayOnlyAccount
    ? []
    : (await desktopProviders.listEnabledCustomTextModels()).map(entry => entry.model);
  try {
    const { session, modelIds, modelMetadata, stale } = await desktopAccount.listGatewayModels(siteId, signal, fresh);
    // 账号模型：SSO 后台声明的档位与上下文优先；上游 NewAPI 不提供，没声明时查官方目录（最大输出直接以官方目录为准），再没有由目录默认值与客户端通用档位兜底。
    // 向量模型不能聊天，只在记忆检索的模型选择里出现（listDesktopEmbeddingModels）。
    // 站点分组条目按真实模型 ID 查官方目录。
    const gatewayModels = (createDesktopCatalog().text(session.profile.issuer, modelIds.filter(id => !isEmbeddingModelId(id)), modelMetadata) as DesktopAiCatalogModel[])
      .map(model => {
        const officialId = modelMetadata?.[model.modelId]?.upstreamModelId ?? model.modelId;
        // SSO 管理员设置的首选协议优先，未设置时按官方目录推断。
        const preferredProtocol = modelMetadata?.[model.modelId]?.preferredProtocol ?? officialWireProtocol(officialId);
        const supportedProtocols = modelMetadata?.[model.modelId]?.supportedProtocols;
        const scopeKey = gatewayProtocolScopeKey(session.tenant, model.group);
        const resolvedProtocol = resolveOpenAiProtocolOrder({
          scopeKey,
          modelId: model.modelId,
          protocol: "auto",
          preferredProtocol,
          supportedProtocols,
        })[0]!;
        return {
          ...model,
          protocol: resolvedProtocol,
          protocolMode: "auto" as const,
          preferredProtocol,
          ...(supportedProtocols?.length ? { supportedProtocols } : {}),
          reasoningLevels: model.reasoningLevels.length ? model.reasoningLevels : officialThinkingLevels(officialId) ?? [],
          contextWindow: declaredContextWindow(modelMetadata?.[model.modelId]?.modelSpec) ?? officialContextWindow(officialId) ?? model.contextWindow,
          // SSO 的 defaultMaxTokens 是计费默认值而非模型上限，官方目录有声明时以官方为准。
          maxOutputTokens: officialMaxOutputTokens(officialId) ?? model.maxOutputTokens,
        };
      });
    return { session, models: [...gatewayModels, ...customModels], stale: stale === true };
  } catch (error) {
    if (signal?.aborted) throw error;
    return { gatewayError: error, models: customModels, stale: false };
  }
}

export async function listDesktopAiModels(siteId?: TenantId, signal?: AbortSignal): Promise<DesktopAiCatalogModel[]> {
  return (await desktopTextCatalog(siteId, signal)).models;
}

// 页面目录接口专用：区分未登录（401）、跨租户拒绝（403）与网关瞬时故障（5xx/超时），避免网络抖动返回 200 空列表冲掉已有账号模型。
// 每次直接查网关（不用 30 秒短缓存），页面热刷新即可看到 SSO 后台的分组与模型变化。
export async function listDesktopAiModelsForRoute(
  siteId?: TenantId,
  signal?: AbortSignal,
): Promise<{
  models: DesktopAiCatalogModel[];
  gatewayUnavailable: boolean;
  magpieDefaultModel: string | null;
  magpieGeneration: string;
}> {
  const [catalog, magpie] = await Promise.all([
    desktopTextCatalog(siteId, signal, true),
    desktopProviders.getMagpieBridgeState(),
  ]);
  const extra = { magpieDefaultModel: magpie.defaultModel, magpieGeneration: magpie.generation };
  if (!catalog.gatewayError) {
    return { models: catalog.models, gatewayUnavailable: catalog.stale === true, ...extra };
  }
  const status = (catalog.gatewayError as { status?: number })?.status;
  if (status === 401) {
    return { models: catalog.models, gatewayUnavailable: false, ...extra };
  }
  if (status === 403) {
    if (catalog.models.length === 0) throw catalog.gatewayError;
    return { models: catalog.models, gatewayUnavailable: false, ...extra };
  }
  if (catalog.models.length === 0) {
    throw catalog.gatewayError;
  }
  return { models: catalog.models, gatewayUnavailable: true, ...extra };
}

// 记忆检索可选的向量模型：当前账号在网关上的向量模型，加上自定义供应商里类型为“向量”的模型（接力连接仅含账号模型）。
// 未登录、断网或网关故障时照常返回自定义的，网关错误随结果带回（未登录不算错误）。
export async function listDesktopEmbeddingModels(signal?: AbortSignal) {
  const custom = isCloudRelayActive()
    ? []
    : (await desktopProviders.listEnabledCustomEmbeddingModels())
        .map(({ modelId, label, providerLabel }) => ({ modelId, label, providerLabel }));
  try {
    const { modelIds, stale } = await desktopAccount.listGatewayModels(undefined, signal);
    return {
      models: [...modelIds.filter(isEmbeddingModelId).map(modelId => ({ modelId, label: modelId, providerLabel: "账号模型" })), ...custom],
      ...(stale ? { gatewayError: "服务暂时不可用，请稍后再试" } : {}),
    };
  } catch (error) {
    if (signal?.aborted) throw error;
    const status = (error as { status?: number })?.status;
    return { models: custom, ...(status === 401 ? {} : { gatewayError: error instanceof Error ? error.message : String(error) }) };
  }
}

// 自定义模型直接查本机配置，不读取账号会话、不请求网关；接力连接禁止使用自定义供应商模型。
export async function findDesktopAiModel(project: Awaited<ReturnType<typeof readDesktopProject>>, modelId: string, signal?: AbortSignal): Promise<DesktopAiCatalogModel | undefined> {
  if (parseCustomModelKey(modelId)) {
    if (isCloudRelayActive()) {
      throw Object.assign(new Error("接力连接仅可使用当前登录账号有权限的模型"), { status: 403 });
    }
    return (await desktopProviders.resolveCustomTextModel(modelId))?.model;
  }
  const catalog = await desktopTextCatalog((await desktopProjectSession(project))?.tenant, signal);
  // 目录加载失败不能伪装成模型下线，后台任务也必须保留实际的鉴权或网络错误。
  if (catalog.gatewayError) throw catalog.gatewayError;
  return catalog.models.find(model => model.modelId === modelId);
}

function resolveGatewayProtocol(
  anthropic: boolean,
  scopeKey: string,
  modelId: string,
  protocolMode: OpenAiProtocolMode,
  preferredProtocol?: OpenAiWireProtocol,
  supportedProtocols?: readonly OpenAiWireProtocol[],
): ModelGatewayProtocol {
  if (anthropic) return "anthropicMessages";
  const initial = resolveOpenAiProtocolOrder({
    scopeKey,
    modelId,
    protocol: protocolMode,
    preferredProtocol: preferredProtocol ?? officialWireProtocol(modelId),
    supportedProtocols,
  })[0];
  return initial === "openai-responses" ? "openAiResponses" : "openAiCompletions";
}

function mergeModelGatewayHeaders(
  base: Record<string, string> | undefined,
  internal: Record<string, string>,
): Record<string, string> {
  const internalLower = new Set(Object.keys(internal).map(key => key.toLowerCase()));
  const merged: Record<string, string> = {};
  if (base) {
    for (const [key, value] of Object.entries(base)) {
      if (!internalLower.has(key.toLowerCase())) {
        merged[key] = value;
      }
    }
  }
  for (const [key, value] of Object.entries(internal)) {
    merged[key] = value;
  }
  return merged;
}

// reasoning 为本次选定的思考强度（不传则不带推理参数）；maxOutputTokens 不超过模型声明的输出上限。
export async function fetchDesktopAi(input: {
  directory: string; projectId?: string; requestId: string; modelId: string; context: Context | TranscriptContext;
  references?: unknown[]; messages?: unknown[]; signal?: AbortSignal; reasoning?: ThinkingLevel; maxOutputTokens?: number;
  onRetry?: ModelRetryUpdate;
  onReasoningRejected?: () => void;
  onPayload?: StreamAiOptions["onPayload"]; sessionId?: string; purpose?: AiRequestPurpose;
}) {
  const project = await readDesktopProject(input.directory, input.projectId);
  const context = normalizeContext(sanitize(input.context, input.directory));
  const references = sanitize(input.references, input.directory) as Awaited<ReturnType<typeof readAiReferences>> | undefined;
  const messages = sanitize(input.messages, input.directory);
  const toolHistory = context.messages.some(message => message.role === "toolResult" || message.role === "assistant" && message.content.some(part => part.type === "toolCall"));
  const rawToolHistory = messages?.some(message => {
    const value = message as { role?: unknown; tool_calls?: unknown };
    return value.role === "tool" || value.role === "assistant" && Array.isArray(value.tool_calls) && value.tool_calls.length > 0;
  });

  // 自定义模型只经本机供应商配置路由，与登录状态、工程绑定和网关可用性无关；接力连接严禁调用自定义供应商模型。
  const customSelected = Boolean(parseCustomModelKey(input.modelId));
  if (customSelected && isCloudRelayActive()) {
    throw Object.assign(new Error("接力连接仅可使用当前登录账号有权限的模型"), { status: 403 });
  }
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
  if ((("tools" in input.context && input.context.tools?.length) || getCurrentTools(context.messages).length || toolHistory || rawToolHistory) && !selected.toolCalls) {
    throw Object.assign(new Error("所选文本模型未声明工具调用能力"), { status: 400 });
  }
  if (input.reasoning && !modelThinkingLevels(selected.reasoningLevels).includes(input.reasoning)) {
    throw Object.assign(new Error("所选模型不支持这一档思考强度，请重新选择"), { status: 400, code: "UNSUPPORTED_REASONING_EFFORT" });
  }
  const maxOutputTokens = Math.min(input.maxOutputTokens || selected.maxOutputTokens, selected.maxOutputTokens);
  // 每日用量按厂商归类：账号模型取目录厂商，自定义供应商取供应商名称；只有账号模型带目录单价。
  const usageModel = {
    modelId: selected.modelId, label: selected.label,
    vendor: ("vendor" in selected && selected.vendor?.trim()) || selected.providerLabel,
    pricing: "pricing" in selected ? selected.pricing : undefined,
  };

  let modelRequestId: string | undefined;
  let target: {
    apiKey: string;
    baseUrl: string;
    anthropic: boolean;
    modelId: string;
    protocolMode: OpenAiProtocolMode;
    preferredProtocol?: OpenAiWireProtocol;
    supportedProtocols?: readonly OpenAiWireProtocol[];
    scopeKey: string;
    viaGateway: boolean;
    headers?: Record<string, string>;
  };
  if (custom) {
    const anthropic = custom.model.protocol === "anthropic-messages";
    const protocolMode = custom.model.protocolMode ?? "auto";
    if (custom.viaVaultProxy === true) {
      input.signal?.throwIfAborted();
      // deviceAccess 仅由服务端受信任上下文计算，绝不读取外部请求头。
      const deviceAccess = isCloudRelayActive() ? "remote" : "localOwner";
      const initialProtocol = resolveGatewayProtocol(
        anthropic,
        custom.scopeKey,
        custom.upstreamModelId,
        protocolMode,
        custom.model.preferredProtocol,
        custom.model.supportedProtocols,
      );
      await preflightCustomModel({
        providerId: custom.providerId,
        modelId: custom.upstreamModelId,
        protocol: initialProtocol,
        deviceAccess,
        signal: input.signal,
      });
      const endpoint = customModelEndpoint(custom.providerId, anthropic ? "anthropic" : "openai");
      modelRequestId = crypto.randomUUID();
      target = {
        apiKey: endpoint.proxyToken,
        baseUrl: endpoint.url,
        anthropic,
        modelId: custom.upstreamModelId,
        protocolMode,
        preferredProtocol: custom.model.preferredProtocol,
        supportedProtocols: custom.model.supportedProtocols,
        scopeKey: custom.scopeKey,
        viaGateway: false,
        headers: mergeModelGatewayHeaders(custom.headers, {
          [accountVaultProxyTokenHeader]: endpoint.proxyToken,
          [modelDeviceAccessHeader]: deviceAccess,
          [modelIdHeader]: custom.upstreamModelId,
          [modelRequestIdHeader]: modelRequestId,
        }),
      };
    } else {
      target = {
        apiKey: custom.apiKey,
        baseUrl: anthropic ? desktopProviders.toAnthropicBaseUrl(custom.baseUrl) : custom.v1BaseUrl,
        anthropic,
        modelId: custom.upstreamModelId,
        protocolMode,
        preferredProtocol: custom.model.preferredProtocol,
        supportedProtocols: custom.model.supportedProtocols,
        scopeKey: custom.scopeKey,
        viaGateway: false,
        ...(custom.headers ? { headers: custom.headers } : {}),
      };
    }
  } else {
    const listed = catalog!.session!;
    const current = await desktopProjectSession(project);
    if (!current || current.userId !== listed.userId || current.tenant !== listed.tenant || current.credentials.sessionId !== listed.credentials.sessionId) {
      throw Object.assign(new Error("登录账号已切换，请重试"), { status: 409 });
    }
    const protocolMode = selected.protocolMode ?? "auto";
    const scopeKey = gatewayProtocolScopeKey(current.tenant, "group" in selected ? selected.group : undefined);
    const useModelGateway = isOnlineModelGatewayExpected() || Boolean(current.viaAccountVaultProxy);
    if (useModelGateway) {
      input.signal?.throwIfAborted();
      const epoch = current.accountEpoch !== undefined ? String(current.accountEpoch) : "";
      const initialProtocol = resolveGatewayProtocol(
        false,
        scopeKey,
        selected.modelId,
        protocolMode,
        selected.preferredProtocol,
        selected.supportedProtocols,
      );
      await preflightOnlineModel({
        modelId: selected.modelId,
        tenant: current.tenant,
        epoch,
        protocol: initialProtocol,
        signal: input.signal,
      });
      const endpoint = onlineModelEndpoint();
      modelRequestId = crypto.randomUUID();
      target = {
        apiKey: endpoint.proxyToken,
        baseUrl: endpoint.url,
        anthropic: false,
        modelId: selected.modelId,
        protocolMode,
        preferredProtocol: selected.preferredProtocol,
        supportedProtocols: selected.supportedProtocols,
        scopeKey,
        viaGateway: true,
        headers: {
          [accountVaultProxyTokenHeader]: endpoint.proxyToken,
          [accountTenantHeader]: current.tenant,
          [accountEpochHeader]: epoch,
          [modelIdHeader]: selected.modelId,
          [modelRequestIdHeader]: modelRequestId,
        },
      };
    } else {
      target = {
        apiKey: current.credentials.accessToken,
        baseUrl: `${desktopAccount.gatewayOrigin()}/v1`,
        anthropic: false,
        modelId: selected.modelId,
        protocolMode,
        preferredProtocol: selected.preferredProtocol,
        supportedProtocols: selected.supportedProtocols,
        scopeKey,
        viaGateway: true,
      };
    }
  }

  let upstreamStatus: number | undefined;
  let upstreamReason: string | undefined;
  let reasoningRejected = false;
  let hasOutput = false;
  const configured = {
    provider: { apiKey: target.apiKey },
    model: {
      id: target.modelId, label: selected.label, contextWindow: selected.contextWindow, maxOutputTokens,
      ...(input.reasoning ? { reasoning: input.reasoning } : {}),
    },
    baseUrl: target.baseUrl,
  };
  const streamOptions = {
    modelRetry: input.onRetry ? createModelRetry(input.onRetry) : undefined,
    requestId: input.requestId,
    messages,
    protocol: target.protocolMode,
    preferredProtocol: target.preferredProtocol,
    supportedProtocols: target.supportedProtocols,
    scopeKey: target.scopeKey,
    viaGateway: target.viaGateway,
    ...(target.headers ? { headers: target.headers } : {}),
    ...(input.sessionId ? { sessionId: input.sessionId } : {}),
    ...(input.purpose ? { purpose: input.purpose } : {}),
    onPayload: input.onPayload,
    onFallback: () => {
      upstreamStatus = undefined;
      upstreamReason = undefined;
      reasoningRejected = false;
    },
    onResponse: ({ status, reason, code, noCharge }: StreamAiResponseDetail) => {
      upstreamStatus = status;
      upstreamReason = reason;
      reasoningRejected = (status === 400 || status === 422) && noCharge === true && code === "unsupported_reasoning_effort";
    },
  };
  const signal = input.signal ?? new AbortController().signal;
  const activeModelRequestId = modelRequestId;
  const onAbortCancel = activeModelRequestId
    ? () => {
        void cancelModelRequest(activeModelRequestId);
      }
    : undefined;
  const cleanupCancelListener = () => {
    if (onAbortCancel && input.signal) {
      input.signal.removeEventListener("abort", onAbortCancel);
    }
  };
  if (onAbortCancel && input.signal) {
    if (input.signal.aborted) {
      input.signal.throwIfAborted();
    }
    input.signal.addEventListener("abort", onAbortCancel, { once: true });
  }
  let stream: ReturnType<typeof streamAi>;
  try {
    const upstreamContext = sanitizeUpstreamContext(context, target.anthropic);
    // 由实际执行的底层协议从原始上下文转换并驱动 onPayload，保证 Responses / Completions / Anthropic 签名与工具 ID 原生一致。
    stream = target.anthropic
      ? streamAnthropicAi(configured, upstreamContext, signal, references ?? [], streamOptions)
      : streamAi(configured, upstreamContext, signal, references ?? [], streamOptions);
  } catch (error) {
    cleanupCancelListener();
    throw error;
  }
  const encoder = new TextEncoder();
  const readable = new ReadableStream<Uint8Array>({
    async start(controller) {
      const send = (event: object) => controller.enqueue(encoder.encode(`data: ${JSON.stringify(event)}\n\n`));
      const thoughtFilter = createStreamingThoughtFilter(send);
      try {
        for await (const event of stream) {
          if (event.type === "thinking_delta") {
            hasOutput = true;
            thoughtFilter.onThinkingDelta(event.delta);
          } else if (event.type === "text_delta") {
            hasOutput = true;
            thoughtFilter.onTextDelta(event.delta);
          } else if (event.type === "toolcall_start" || event.type === "toolcall_delta" || event.type === "toolcall_end") {
            hasOutput = true;
          }
        }
        const rawMessage = await stream.result();
        // 出错或中止前已产生的 Token 同样计入当天用量。
        recordModelUsage(usageModel, rawMessage.usage);
        if (rawMessage.stopReason === "error" || rawMessage.stopReason === "aborted") {
          const rejected = !hasOutput && upstreamStatus !== undefined && upstreamStatus >= 400 && upstreamStatus < 500 && upstreamStatus !== 429;
          const errorMessage = rejected
            ? (upstreamReason ? `上游拒绝（HTTP ${upstreamStatus}）：${upstreamReason}` : `上游拒绝（HTTP ${upstreamStatus}）`)
            : rawMessage.errorMessage || "模型请求未完成";
          if (reasoningRejected && !hasOutput && rawMessage.stopReason === "error") input.onReasoningRejected?.();
          send({ type: "error", message: errorMessage });
        } else {
          thoughtFilter.finish();
          const message = normalizeAssistantMessageThinking(rawMessage);
          send({ type: "done", message });
        }
      } catch (error) {
        const rejected = !hasOutput && upstreamStatus !== undefined && upstreamStatus >= 400 && upstreamStatus < 500 && upstreamStatus !== 429;
        const errorMessage = rejected
          ? (upstreamReason ? `上游拒绝（HTTP ${upstreamStatus}）：${upstreamReason}` : `上游拒绝（HTTP ${upstreamStatus}）`)
          : error instanceof Error && error.message ? error.message : "文本生成未完成";
        send({ type: "error", message: errorMessage });
      } finally {
        cleanupCancelListener();
        controller.close();
      }
    },
    cancel() {
      onAbortCancel?.();
      cleanupCancelListener();
    },
  });
  return new Response(readable, { status: 200, headers: { "Content-Type": "text/event-stream; charset=utf-8" } });
}

function emptyUsage() {
  return { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0,
    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } };
}

// reasoningLevels 有值时声明模型支持推理，SDK 才会把会话的思考强度原样交给 streamDesktopAi。
export function desktopAiModel(
  model: Pick<DesktopAiCatalogModel, "modelId" | "label" | "contextWindow" | "maxOutputTokens"> & {
    protocol?: DesktopAiCatalogModel["protocol"];
    reasoningLevels?: readonly ThinkingLevel[];
  },
): Model<"openai-completions" | "openai-responses" | "anthropic-messages"> {
  const levels = model.reasoningLevels ?? [];
  const api = model.protocol ?? officialWireProtocol(model.modelId);
  return {
    id: model.modelId,
    name: model.label,
    provider: "newApi",
    api,
    baseUrl: "",
    ...(api === "openai-responses" ? { compat: openAiResponsesCompat } : api === "openai-completions" ? { compat: openAiCompat } : {}),
    reasoning: levels.length > 0, input: ["text", "image"], cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
    contextWindow: model.contextWindow, maxTokens: model.maxOutputTokens,
    ...(levels.length ? { thinkingLevelMap: Object.fromEntries(levels.map(level => [sdkThinkingLevel(level), level])) } : {}),
  } as Model<"openai-completions" | "openai-responses" | "anthropic-messages">;
}

// reasoning 默认取 SDK 传来的会话档位；“关闭”不会经 SDK 传来，由调用方显式给出。
export function streamDesktopAi(
  directory: string,
  model: Model<"openai-completions" | "openai-responses" | "anthropic-messages">,
  context: Context | TranscriptContext,
  options?: SimpleStreamOptions & { onReasoningRejected?: () => void },
  reasoning: ThinkingLevel | undefined = options?.reasoning,
  purpose?: AiRequestPurpose,
  onRetry?: ModelRetryUpdate,
) {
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
      const normalized = normalizeContext(sanitize(context, directory));
      const response = await fetchDesktopAi({
        directory, requestId: crypto.randomUUID(), modelId: model.id, context: normalized, signal: options?.signal,
        reasoning, maxOutputTokens: options?.maxTokens || model.maxTokens || undefined,
        onPayload: options?.onPayload, sessionId: options?.sessionId, purpose, onRetry, onReasoningRejected: options?.onReasoningRejected,
      });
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
