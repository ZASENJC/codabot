import type { EndpointType, OpenAiWireProtocol } from "./types";

// 端点族：同一族内的端点类型互为替代（例如文本族的 Chat、Responses、Messages），校验只在请求端点所属的族内比较。
export type EndpointFamily = "text" | "embedding" | "rerank" | "image" | "speech" | "stt" | "audioGeneration" | "video" | "music" | "moderation";

export const endpointFamilyOf: Readonly<Record<EndpointType, EndpointFamily>> = {
  openai: "text",
  "openai-response": "text",
  "openai-response-compact": "text",
  "openai-completion": "text",
  anthropic: "text",
  gemini: "text",
  embeddings: "embedding",
  "gemini-embedding": "embedding",
  "jina-rerank": "rerank",
  "image-generation": "image",
  "image-edit": "image",
  "audio-speech": "speech",
  "audio-transcription": "stt",
  "audio-translation": "stt",
  "audio-generation": "audioGeneration",
  "openai-video": "video",
  "video-generation": "video",
  music: "music",
  moderation: "moderation",
};

// Coda 扩展的端点类型 NewAPI 从不声明；站点按 NewAPI 词表声明了同类基础端点时，扩展端点由基础端点推出，
// 否则「声明了 image-generation」会把从不出现在声明里的 image-edit 一并拒掉。
const impliedBy: Partial<Readonly<Record<EndpointType, readonly EndpointType[]>>> = {
  "openai-completion": ["openai"],
  "gemini-embedding": ["gemini"],
  "image-edit": ["image-generation"],
  "video-generation": ["openai-video"],
};

// 条目的端点声明：优先完整端点词表，缺失时由旧的文本协议声明换算（openai-completions → openai，openai-responses → openai-response）。
export function declaredEndpointsOf(metadata: { supportedEndpoints?: readonly EndpointType[]; supportedProtocols?: readonly OpenAiWireProtocol[] } | undefined): EndpointType[] {
  if (metadata?.supportedEndpoints?.length) return [...metadata.supportedEndpoints];
  const endpoints: EndpointType[] = [];
  if (metadata?.supportedProtocols?.includes("openai-completions")) endpoints.push("openai");
  if (metadata?.supportedProtocols?.includes("openai-responses")) endpoints.push("openai-response");
  return endpoints;
}

// 设计文档 §7.5：声明在请求端点所属族内有值时，必须包含该端点（或可推出它的基础端点）；该族没有任何声明时放行，由上游决定。
// ACT: 族内无声明时未再按模型 mediaType 细分；coda 预扣已按 mediaType 核对，站点由上游拒绝。需要更严时在分组策略（阶段 6）收窄。
export function supportsEndpoint(declared: readonly EndpointType[], endpoint: EndpointType): boolean {
  const family = endpointFamilyOf[endpoint];
  const inFamily = declared.filter(item => endpointFamilyOf[item] === family);
  if (!inFamily.length) return true;
  return inFamily.includes(endpoint) || (impliedBy[endpoint] ?? []).some(base => declared.includes(base));
}
