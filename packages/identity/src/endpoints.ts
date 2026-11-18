import {
  endpointTypes,
  preferredEndpoints,
  siteGroupHeaderNames,
  type EndpointType,
  type OpenAiWireProtocol,
  type PreferredEndpoint,
  type RouteEntryMediaType,
  type SiteGroupHeaderName,
} from "./types";

// 端点族：同一族内的端点类型互为替代（例如文本族的 Chat、Responses、Messages），校验只在请求端点所属的族内比较。
export type EndpointFamily = "text" | "embedding" | "rerank" | "image" | "speech" | "stt" | "audioGeneration" | "video" | "music" | "moderation";

export type EndpointPolicyMode = "inherit" | "restrict" | "override";
export type ModelFilterMode = "all" | "allow" | "deny";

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

const endpointTypeSet: ReadonlySet<string> = new Set(endpointTypes);
const preferredEndpointSet: ReadonlySet<string> = new Set(preferredEndpoints);
const siteGroupHeaderSet: ReadonlySet<string> = new Set(siteGroupHeaderNames);

// 网关分组路由只使用合作站点协议标准头。
export const defaultSiteGroupHeaders: readonly SiteGroupHeaderName[] = ["X-Coda-Group"];

export function parseSiteGroupHeaders(
  raw: unknown,
  fallback: readonly SiteGroupHeaderName[] = defaultSiteGroupHeaders,
): SiteGroupHeaderName[] {
  if (!Array.isArray(raw)) return [...fallback];
  const found = new Set(
    raw.filter((item): item is SiteGroupHeaderName => typeof item === "string" && siteGroupHeaderSet.has(item)),
  );
  return siteGroupHeaderNames.filter(name => found.has(name));
}

const conversationHeaderNames = [
  "session_id",
  "session-id",
  "x-session-id",
  "x-conversation-id",
  "thread-id",
  "thread_id",
  "x-thread-id",
  "x-client-request-id",
] as const;

function conversationHeaderValue(raw: string | undefined): string | undefined {
  const value = raw?.trim();
  if (!value) return undefined;
  if (value.length > 256 || !/^[\x21-\x7e]+$/.test(value)) {
    throw Object.assign(new Error("会话跟踪请求头无效"), { status: 400, code: "invalid_request" });
  }
  return value;
}

// 只转发上游明确支持的会话跟踪头；Coda 自有头映射为 X-Session-ID，不透传其他客户端头。
// 不映射为 session_id：站点入口的 Nginx 默认丢弃带下划线的请求头，上游会因缺少会话跟踪而拒绝请求。
export function readConversationHeaders(read: (name: string) => string | undefined): Record<string, string> {
  const headers: Record<string, string> = {};
  for (const name of conversationHeaderNames) {
    const value = conversationHeaderValue(read(name));
    if (value) headers[name] = value;
  }
  const codaSessionId = conversationHeaderValue(read("x-coda-session-id"));
  if (codaSessionId && !headers.session_id && !headers["session-id"] && !headers["x-session-id"]) {
    headers["x-session-id"] = codaSessionId;
  }
  return headers;
}

// 没有任何会话跟踪头的单次请求（开场白、意图判断等）以本次请求 ID 作为会话 ID，满足要求会话跟踪的上游。
export function withConversationFallback(headers: Record<string, string>, requestId: string): Record<string, string> {
  if (Object.keys(headers).length) return headers;
  const value = requestId.trim();
  return value && value.length <= 256 && /^[\x21-\x7e]+$/.test(value) ? { "x-session-id": value } : headers;
}

// 会话跟踪头里能代表本次会话的 ID，按优先级取第一个；用于补齐 Responses 的 prompt_cache_key。
export function conversationTrackingId(headers: Record<string, string>): string | undefined {
  for (const name of ["x-session-id", "session-id", "session_id", "x-conversation-id", "x-thread-id", "thread-id", "thread_id"]) {
    if (headers[name]) return headers[name];
  }
  return undefined;
}

// 历史写法与 NewAPI 二开站点常见别名，规范化后映射到标准端点类型。
const endpointTypeAliases: Readonly<Record<string, EndpointType>> = {
  "openai-chat": "openai",
  "openai-completions": "openai",
  chat: "openai",
  "chat/completions": "openai",
  "openai-responses": "openai-response",
  responses: "openai-response",
  response: "openai-response",
};

// Coda 扩展的端点类型 NewAPI 从不声明；站点按 NewAPI 词表声明了同类基础端点时，扩展端点由基础端点推出，
// 否则「声明了 image-generation」会把从不出现在声明里的 image-edit 一并拒掉。
const impliedBy: Partial<Readonly<Record<EndpointType, readonly EndpointType[]>>> = {
  "openai-completion": ["openai"],
  "gemini-embedding": ["gemini"],
  "image-edit": ["image-generation"],
  "video-generation": ["openai-video"],
};

const mediaTypeFamilies: Readonly<Record<RouteEntryMediaType, readonly EndpointFamily[]>> = {
  text: ["text", "embedding", "rerank", "moderation", "stt"],
  embedding: ["embedding"],
  image: ["image", "text"],
  video: ["video"],
  audio: ["speech", "stt", "audioGeneration"],
  music: ["music"],
};

const compatibleEndpointsByMediaType: Readonly<Record<RouteEntryMediaType, readonly EndpointType[]>> = {
  text: [
    "openai",
    "openai-response",
    "openai-response-compact",
    "openai-completion",
    "anthropic",
    "gemini",
    "embeddings",
    "gemini-embedding",
    "jina-rerank",
    "audio-transcription",
    "audio-translation",
    "moderation",
  ],
  embedding: ["embeddings", "gemini-embedding"],
  image: ["gemini", "image-generation", "image-edit"],
  video: ["openai-video", "video-generation"],
  audio: ["audio-speech", "audio-transcription", "audio-translation", "audio-generation"],
  music: ["music"],
};

// 无任何声明时的回退集合与未约束时的族级能力判定使用同一份候选词表。
const defaultEndpointsByMediaType = compatibleEndpointsByMediaType;

export function orderEndpointTypes(items: Iterable<EndpointType>): EndpointType[] {
  const found = new Set(items);
  return endpointTypes.filter(endpoint => found.has(endpoint));
}

export function isPreferredEndpoint(value: unknown): value is PreferredEndpoint {
  return typeof value === "string" && preferredEndpointSet.has(value);
}

export function parseSupportedEndpoints(raw: readonly string[] | null | undefined): EndpointType[] | undefined {
  if (!raw?.length) return undefined;
  const found = new Set<EndpointType>();
  for (const entry of raw) {
    // NewAPI 端点类型同时存在短横线与下划线写法（如 openai-response、openai_responses），统一成短横线再匹配；未知值丢弃。
    const token = entry.trim().toLowerCase().replaceAll("_", "-");
    const endpoint = endpointTypeSet.has(token) ? (token as EndpointType) : endpointTypeAliases[token];
    if (endpoint) found.add(endpoint);
  }
  if (!found.size) return undefined;
  return orderEndpointTypes(found);
}

// 文本协议由端点类型派生，输出顺序固定为 [completions, responses]，与改造前一致。
export function deriveSupportedProtocols(endpoints: readonly EndpointType[] | undefined): OpenAiWireProtocol[] | undefined {
  if (!endpoints?.length) return undefined;
  const protocols: OpenAiWireProtocol[] = [];
  if (endpoints.includes("openai")) protocols.push("openai-completions");
  if (endpoints.includes("openai-response")) protocols.push("openai-responses");
  return protocols.length ? protocols : undefined;
}

export function derivePreferredProtocol(endpoint: PreferredEndpoint | null | undefined): OpenAiWireProtocol | undefined {
  if (endpoint === "openai") return "openai-completions";
  if (endpoint === "openai-response") return "openai-responses";
  return undefined;
}

export function preferredEndpointFromProtocol(protocol: unknown): PreferredEndpoint | undefined {
  if (protocol === "openai-completions") return "openai";
  if (protocol === "openai-responses") return "openai-response";
  return undefined;
}

export function expandImpliedEndpoints(declared: readonly EndpointType[], mediaType?: RouteEntryMediaType): EndpointType[] {
  if (!declared.length) return [];
  const set = new Set<EndpointType>(declared);
  if (set.has("openai")) set.add("openai-completion");
  if (set.has("image-generation")) set.add("image-edit");
  if (set.has("openai-video")) set.add("video-generation");
  if (set.has("gemini") && (set.has("embeddings") || mediaType === "embedding")) {
    set.add("gemini-embedding");
  }
  return orderEndpointTypes(set);
}

export function compatibleEndpointsForMediaType(mediaType: RouteEntryMediaType): readonly EndpointType[] {
  return compatibleEndpointsByMediaType[mediaType];
}

export function defaultEndpointsForMediaType(mediaType: RouteEntryMediaType): readonly EndpointType[] {
  return defaultEndpointsByMediaType[mediaType];
}

export function mediaTypeMatchesFamily(mediaType: RouteEntryMediaType, family: EndpointFamily): boolean {
  return mediaTypeFamilies[mediaType].includes(family);
}

// 条目的端点声明：优先完整端点词表，缺失时由旧的文本协议声明换算（openai-completions → openai，openai-responses → openai-response）。
export function declaredEndpointsOf(metadata: { supportedEndpoints?: readonly EndpointType[]; supportedProtocols?: readonly OpenAiWireProtocol[] } | undefined): EndpointType[] {
  if (metadata?.supportedEndpoints?.length) return [...metadata.supportedEndpoints];
  const endpoints: EndpointType[] = [];
  if (metadata?.supportedProtocols?.includes("openai-completions")) endpoints.push("openai");
  if (metadata?.supportedProtocols?.includes("openai-responses")) endpoints.push("openai-response");
  return endpoints;
}

export type SynthesizedEntryEndpoints =
  | { listed: false }
  | {
      listed: true;
      effectiveEndpoints: EndpointType[];
      endpointConstrained: boolean;
      preferredEndpoint?: PreferredEndpoint;
      supportedProtocols?: OpenAiWireProtocol[];
      preferredProtocol?: OpenAiWireProtocol;
    };

// 设计文档 §8.2 第 5–6 步：合并条目上游声明、分组策略与可选的分组×模型覆盖，计算有效端点、首选端点与派生协议字段。
export function synthesizeEntryEndpoints(input: {
  mediaType: RouteEntryMediaType;
  declaredEndpoints?: readonly EndpointType[];
  endpointMode: EndpointPolicyMode;
  policyEndpoints?: readonly EndpointType[];
  preferredEndpoint?: PreferredEndpoint | null;
  groupModelEndpointMode?: EndpointPolicyMode;
  groupModelEndpoints?: readonly EndpointType[];
  groupModelPreferredEndpoint?: PreferredEndpoint | null;
  modelPreferredEndpoint?: PreferredEndpoint | null;
}): SynthesizedEntryEndpoints {
  const { mediaType } = input;
  const rawDeclared = orderEndpointTypes(input.declaredEndpoints ?? []);
  const compatible = compatibleEndpointsForMediaType(mediaType);
  const compatibleSet = new Set<EndpointType>(compatible);
  const candidatePreferred = input.groupModelPreferredEndpoint ?? input.preferredEndpoint ?? input.modelPreferredEndpoint ?? undefined;

  type StageState = { endpoints: EndpointType[]; constrained: boolean };

  const applyStage = (
    state: StageState,
    mode: EndpointPolicyMode,
    stageEndpoints: readonly EndpointType[] | undefined,
  ): StageState => {
    if (mode === "inherit") return state;
    const policySet = new Set<EndpointType>(stageEndpoints ?? []);
    if (mode === "override") {
      return {
        endpoints: orderEndpointTypes([...policySet].filter(item => compatibleSet.has(item))),
        constrained: true,
      };
    }
    if (!state.constrained) {
      // 收窄只能从未约束时实际支持的集合中选择；supportsEndpoint 已包含各族回退与隐式端点规则，不能预先展开声明。
      const base = compatible.filter(item => supportsEndpoint(state.endpoints, item, { mediaType }));
      return {
        endpoints: orderEndpointTypes(base.filter(item => policySet.has(item))),
        constrained: true,
      };
    }
    // 前一阶段已被 restrict / override 收窄时，不再回退默认集合或重新展开，只在前一阶段结果上继续求交。
    return {
      endpoints: orderEndpointTypes(state.endpoints.filter(item => policySet.has(item) && compatibleSet.has(item))),
      constrained: true,
    };
  };

  const afterGroup = applyStage({ endpoints: rawDeclared, constrained: false }, input.endpointMode, input.policyEndpoints);
  const finalState = input.groupModelEndpointMode
    ? applyStage(afterGroup, input.groupModelEndpointMode, input.groupModelEndpoints)
    : afterGroup;

  if (!finalState.constrained) {
    const expanded = expandImpliedEndpoints(rawDeclared, mediaType);
    const hasTextDeclaration = expanded.some(item => endpointFamilyOf[item] === "text");
    const declaredPreferred = expanded.filter(isPreferredEndpoint);
    const automaticPreferred = declaredPreferred.length === 1 ? declaredPreferred[0] : undefined;
    const preferred = mediaType === "text"
      ? candidatePreferred && (!hasTextDeclaration || expanded.includes(candidatePreferred))
        ? candidatePreferred
        : automaticPreferred
      : undefined;
    const supportedProtocols = mediaType === "text" ? deriveSupportedProtocols(rawDeclared) : undefined;
    const preferredProtocol = derivePreferredProtocol(preferred);
    return {
      listed: true,
      effectiveEndpoints: rawDeclared,
      endpointConstrained: false,
      ...(preferred ? { preferredEndpoint: preferred } : {}),
      ...(supportedProtocols?.length ? { supportedProtocols } : {}),
      ...(preferredProtocol ? { preferredProtocol } : {}),
    };
  }

  if (!finalState.endpoints.length) {
    return { listed: false };
  }

  const finalPreferred = finalState.endpoints.filter(isPreferredEndpoint);
  const automaticPreferred = finalPreferred.length === 1 ? finalPreferred[0] : undefined;
  const preferred = mediaType === "text"
    ? candidatePreferred && finalState.endpoints.includes(candidatePreferred)
      ? candidatePreferred
      : automaticPreferred
    : undefined;
  const supportedProtocols = mediaType === "text" ? deriveSupportedProtocols(finalState.endpoints) : undefined;
  const preferredProtocol = derivePreferredProtocol(preferred);
  return {
    listed: true,
    effectiveEndpoints: finalState.endpoints,
    endpointConstrained: true,
    ...(preferred ? { preferredEndpoint: preferred } : {}),
    ...(supportedProtocols?.length ? { supportedProtocols } : {}),
    ...(preferredProtocol ? { preferredProtocol } : {}),
  };
}

// 设计文档 §7.5：restrict / override 策略生效时按精确集合校验；inherit 时族内有声明须命中声明（或由基础端点推出），族内无声明按模型媒体类型判定。
export function supportsEndpoint(
  declared: readonly EndpointType[],
  endpoint: EndpointType,
  options?: { constrained?: boolean; mediaType?: RouteEntryMediaType },
): boolean {
  if (options?.constrained) {
    return declared.includes(endpoint);
  }
  const family = endpointFamilyOf[endpoint];
  const inFamily = declared.filter(item => endpointFamilyOf[item] === family);
  if (inFamily.length) {
    return inFamily.includes(endpoint) || (impliedBy[endpoint] ?? []).some(base => declared.includes(base));
  }
  return options?.mediaType ? mediaTypeMatchesFamily(options.mediaType, family) : true;
}
