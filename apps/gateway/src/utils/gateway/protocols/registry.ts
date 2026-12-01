import type { Request } from "express";
import type { ModelPriceRecord } from "@coda/billing";
import type { EndpointType, RouteEntryMediaType, SiteModelMetadata } from "@coda/identity/types";
import { declaredEndpointsOf, endpointFamilyOf, supportsEndpoint, type EndpointFamily } from "@coda/identity/endpoints";

export type CredentialSource = "bearer" | "x-api-key" | "x-goog-api-key" | "query-key";
export type ErrorFormat = "openai" | "anthropic" | "gemini";

// 协议适配器登记：每个网关入口声明端点类型、可接受的客户端鉴权头与错误格式。处理器各自实现，登记表只做声明与查找。
export type EndpointAdapter = {
  type: EndpointType;
  family: EndpointFamily;
  routes: readonly { method: "GET" | "POST"; pattern: RegExp }[];
  credentials: readonly CredentialSource[];
  errorFormat: ErrorFormat;
};

const bearer = ["bearer"] as const;
const anthropicCredentials = ["bearer", "x-api-key"] as const;
const geminiCredentials = ["bearer", "x-goog-api-key", "query-key"] as const;
const post = (pattern: RegExp) => ({ method: "POST" as const, pattern });
const get = (pattern: RegExp) => ({ method: "GET" as const, pattern });
// Gemini 路径里的模型段（条目 ID 中的 @ 等字符须 URL 编码），动作跟在最后一个冒号之后。
const geminiAction = (actions: string) => new RegExp(`^/v1beta/models/[^/]+:(?:${actions})$`);

function adapter(type: EndpointType, routes: EndpointAdapter["routes"], credentials: readonly CredentialSource[] = bearer, errorFormat: ErrorFormat = "openai"): EndpointAdapter {
  return { type, family: endpointFamilyOf[type], routes, credentials, errorFormat };
}

export const endpointAdapters: readonly EndpointAdapter[] = [
  adapter("openai", [post(/^\/v1\/chat\/completions$/)]),
  adapter("openai-response", [post(/^\/v1\/responses$/)]),
  adapter("openai-response-compact", [post(/^\/v1\/responses\/compact$/)]),
  adapter("openai-completion", [post(/^\/v1\/completions$/)]),
  adapter("anthropic", [post(/^\/v1\/messages$/), post(/^\/v1\/messages\/count_tokens$/)], anthropicCredentials, "anthropic"),
  adapter("gemini", [post(geminiAction("generateContent|streamGenerateContent|countTokens"))], geminiCredentials, "gemini"),
  adapter("embeddings", [post(/^\/v1\/embeddings$/)]),
  adapter("gemini-embedding", [post(geminiAction("embedContent|batchEmbedContents"))], geminiCredentials, "gemini"),
  adapter("jina-rerank", [post(/^\/v1\/rerank$/)]),
  adapter("image-generation", [post(/^\/v1\/images\/generations$/)]),
  adapter("image-edit", [post(/^\/v1\/images\/edits$/)]),
  adapter("audio-speech", [post(/^\/v1\/audio\/speech$/), post(/^\/v1\/tts\/create$/), post(/^\/v1\/tts\/getAudioStatus$/)]),
  adapter("audio-transcription", [post(/^\/v1\/audio\/transcriptions$/)]),
  adapter("audio-translation", [post(/^\/v1\/audio\/translations$/)]),
  adapter("audio-generation", [post(/^\/v1\/audio\/generations$/), get(/^\/v1\/audio\/generations\/[^/]+(?:\/artifacts)?$/), post(/^\/v1\/audio\/generations\/[^/]+\/cancel$/)]),
  adapter("openai-video", [post(/^\/v1\/videos$/), get(/^\/v1\/videos\/[^/]+$/)]),
  adapter("video-generation", [post(/^\/v1\/video\/generations$/), get(/^\/v1\/video\/generations\/[^/]+(?:\/artifacts)?$/), post(/^\/v1\/video\/generations\/[^/]+\/cancel$/)]),
  adapter("music", [
    post(/^\/v1\/music\/tasks$/),
    get(/^\/v1\/music\/(?:tasks|requests)\/[^/]+(?:\/artifacts)?$/),
    post(/^\/v1\/music\/sources$/),
    get(/^\/v1\/music\/(?:sources|sourceRequests)\/[^/]+$/),
    post(/^\/v1\/music\/sources\/[^/]+\/delete$/),
  ]),
  adapter("moderation", [post(/^\/v1\/moderations$/)]),
];

export function findAdapter(method: string, path: string): EndpointAdapter | undefined {
  return endpointAdapters.find(item => item.routes.some(route => route.method === method && route.pattern.test(path)));
}

// 挂载子路由内的 req.path 是相对路径，查表一律用原始请求路径。
function requestPath(req: Request): string {
  const raw = (req.originalUrl || req.url).split("?")[0] ?? "";
  return raw.length > 1 ? raw.replace(/\/+$/, "") : raw;
}

// 模型列表不属于某个端点：`/v1/models` 带 anthropic-version 时按 Anthropic 客户端处理，`/v1beta/models` 按 Gemini 客户端处理。
function modelListFormat(req: Request): ErrorFormat | undefined {
  if (req.method !== "GET") return undefined;
  const path = requestPath(req);
  if (path === "/v1beta/models") return "gemini";
  if (path === "/v1/models") return req.get("anthropic-version") ? "anthropic" : "openai";
  return undefined;
}

export function credentialSourcesFor(req: Request): readonly CredentialSource[] {
  const listFormat = modelListFormat(req);
  if (listFormat === "anthropic") return anthropicCredentials;
  if (listFormat === "gemini") return geminiCredentials;
  return findAdapter(req.method, requestPath(req))?.credentials ?? bearer;
}

export function errorFormatFor(req: Request): ErrorFormat {
  const path = requestPath(req);
  return modelListFormat(req) ?? findAdapter(req.method, path)?.errorFormat
    ?? (path.startsWith("/v1beta/") ? "gemini" : path.startsWith("/v1/messages") ? "anthropic" : "openai");
}

export function endpointNotSupported() {
  return Object.assign(new Error("当前模型不支持该请求端点"), {
    status: 400,
    code: "endpoint_not_supported",
    noCharge: true,
    upstreamNotAccepted: true,
  });
}

export function assertEndpointSupported(
  declared: readonly EndpointType[],
  endpoint: EndpointType,
  options?: { constrained?: boolean; mediaType?: RouteEntryMediaType },
): void {
  if (!supportsEndpoint(declared, endpoint, options)) throw endpointNotSupported();
}

export function assertMetadataEndpointSupported(metadata: SiteModelMetadata | undefined, endpoint: EndpointType): void {
  assertEndpointSupported(declaredEndpointsOf(metadata), endpoint, {
    constrained: metadata?.endpointConstrained === true,
    ...(metadata?.entryMediaType ? { mediaType: metadata.entryMediaType } : {}),
  });
}

export function assertPriceEndpointSupported(price: ModelPriceRecord | undefined, endpoint: EndpointType): void {
  if (!price) return;
  const declared = price.effectiveEndpoints ?? declaredEndpointsOf(price.specs as Parameters<typeof declaredEndpointsOf>[0]);
  assertEndpointSupported(declared, endpoint, {
    constrained: price.endpointConstrained === true,
    ...(price.entryMediaType ? { mediaType: price.entryMediaType } : {}),
  });
}
