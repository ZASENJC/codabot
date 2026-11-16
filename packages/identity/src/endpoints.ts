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

// 过渡期默认双发 X-Coda-Group 与 X-ToneAgent-Group，待 AITREEZ 生产完成切换后可在后台或阶段 8 收窄为单头。
export const defaultSiteGroupHeaders: readonly SiteGroupHeaderName[] = ["X-Coda-Group", "X-ToneAgent-Group"];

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

const defaultEndpointsByMediaType: Readonly<Record<RouteEntryMediaType, readonly EndpointType[]>> = {
  text: [
    "openai",
    "openai-response",
    "openai-response-compact",
    "openai-completion",
    "anthropic",
    "gemini",
    "jina-rerank",
    "audio-transcription",
    "audio-translation",
    "moderation",
  ],
  embedding: ["embeddings", "gemini-embedding"],
  image: ["image-generation", "image-edit"],
  video: ["openai-video", "video-generation"],
  audio: ["audio-speech", "audio-transcription", "audio-translation", "audio-generation"],
  music: ["music"],
};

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
      const expanded = expandImpliedEndpoints(state.endpoints, mediaType);
      // NewAPI 的 OpenAI 类型渠道会对图片/视频/音乐/向量模型也只输出 ["openai"]；所属媒体类型内无声明时回退该类型的默认集合再收窄。
      const inMediaType = expanded.filter(item => compatibleSet.has(item));
      const hasOwnDeclaration = mediaType === "image"
        ? inMediaType.some(item => endpointFamilyOf[item] === "image")
        : inMediaType.length > 0;
      const base = hasOwnDeclaration ? inMediaType : [...inMediaType, ...defaultEndpointsForMediaType(mediaType)];
      return {
        endpoints: orderEndpointTypes(base.filter(item => policySet.has(item) && compatibleSet.has(item))),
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
    const preferred = mediaType === "text" && candidatePreferred && (!hasTextDeclaration || expanded.includes(candidatePreferred))
      ? candidatePreferred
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

  const preferred = mediaType === "text" && candidatePreferred && finalState.endpoints.includes(candidatePreferred)
    ? candidatePreferred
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
