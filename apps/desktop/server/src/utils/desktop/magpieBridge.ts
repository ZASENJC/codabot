import { createHash } from "node:crypto";
import { constants as fsConstants } from "node:fs";
import { lstat, open } from "node:fs/promises";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { customModelKey, parseCustomModelKey } from "@coda/contracts/customModel";
import { thinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";
import { resolveOpenAiProtocolOrder, type OpenAiProtocolMode, type OpenAiWireProtocol } from "@coda/server-kit/ai";
import { officialContextWindow, officialMaxOutputTokens, officialThinkingLevels, officialWireProtocol } from "@/utils/desktop/officialModels";
import { botHomeDirectory } from "@/utils/workspace";
import { version as packageVersion } from "../../../../../../package.json";

export const magpieProviderId = "magpie";
export const magpieProviderLabel = "Magpie";
export const magpieBridgeFileName = "magpie.json";
const defaultAppVersion = process.env.appVersion || packageVersion;
const supportedGatewayVersion = 1;
const maxBridgeBytes = 2 * 1024 * 1024;
const readChunkBytes = 64 * 1024;
const maxModelIdLength = 240;
const fallbackContextWindow = 262_144;
const fallbackMaxOutputTokens = 16_384;

export type WireProtocol = OpenAiWireProtocol | "anthropic-messages";

export type ResolvedMagpieTextModel = {
  providerId: typeof magpieProviderId;
  providerName: typeof magpieProviderLabel;
  upstreamModelId: string;
  baseUrl: string;
  v1BaseUrl: string;
  apiKey: string;
  scopeKey: string;
  kernelProtocol?: Exclude<WireProtocol, "openai-responses">;
  headers: Record<string, string>;
  model: {
    providerLabel: string;
    customProviderId: string;
    protocol: WireProtocol;
    protocolMode?: OpenAiProtocolMode;
    preferredProtocol?: OpenAiWireProtocol;
    supportedProtocols?: OpenAiWireProtocol[];
    modelId: string;
    label: string;
    vision?: boolean;
    streaming: boolean;
    toolCalls: boolean;
    contextWindow: number;
    maxOutputTokens: number;
    reasoningLevels: ThinkingLevel[];
    category: string;
  };
};

export type MagpieBridgeSnapshot = {
  connected: boolean;
  filePath: string;
  generation: string;
  defaultUpstreamModelId?: string;
  defaultCatalogModelId?: string;
  url?: string;
  v1BaseUrl?: string;
  apiKey?: string;
  models: ResolvedMagpieTextModel[];
  warning?: string;
};

export type ReadMagpieBridgeOptions = {
  botHome?: string;
  userHome?: string;
  allowUserHomeFallback?: boolean;
  relayActive?: boolean;
  appVersion?: string;
};

export function isMagpieModelId(value: unknown): boolean {
  return typeof value === "string" && parseCustomModelKey(value.trim())?.providerId === magpieProviderId;
}

export function resolveMagpieBridgeCandidates(options: {
  botHome?: string;
  userHome?: string;
  allowUserHomeFallback?: boolean;
} = {}): string[] {
  const effectiveUserHome = resolve(options.userHome ?? homedir());
  const defaultBotHome = resolve(effectiveUserHome, ".coda");
  const primaryHome = options.botHome ? resolve(options.botHome) : botHomeDirectory();
  const primaryPath = join(primaryHome, magpieBridgeFileName);
  const allowFallback = options.allowUserHomeFallback ?? true;
  if (!allowFallback || primaryHome === defaultBotHome) {
    return [primaryPath];
  }
  return [primaryPath, join(defaultBotHome, magpieBridgeFileName)];
}

const loopbackHosts = new Set(["127.0.0.1", "localhost", "::1", "[::1]"]);

export function normalizeLoopbackHttpUrl(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return null;
  if (parsed.username || parsed.password || parsed.search || parsed.hash) return null;
  if (!loopbackHosts.has(parsed.hostname.toLowerCase())) return null;
  const normalizedPath = parsed.pathname.replace(/\/+$/, "");
  return `${parsed.origin}${normalizedPath}`;
}

function ensureV1Url(baseOrV1Url: string): string {
  const cleaned = baseOrV1Url.replace(/\/+$/, "");
  return /\/v1$/i.test(cleaned) ? cleaned : `${cleaned}/v1`;
}

function stripV1Suffix(url: string): string {
  return url.replace(/\/+$/, "").replace(/\/v1$/i, "");
}

function validateConsistentLoopbackEndpoints(
  rawUrl: string,
  rawBaseUrl: string,
): { url: string; v1BaseUrl: string } | { warning: string } {
  const normalizedUrlInput = rawUrl ? normalizeLoopbackHttpUrl(rawUrl) : null;
  const normalizedV1Input = rawBaseUrl ? normalizeLoopbackHttpUrl(rawBaseUrl) : null;

  if (rawUrl && !normalizedUrlInput) {
    return { warning: "Magpie url 非本机回环 HTTP(S) 地址，已拦截" };
  }
  if (rawBaseUrl && !normalizedV1Input) {
    return { warning: "Magpie baseUrl 非本机回环 HTTP(S) 地址，已拦截" };
  }
  if (!normalizedUrlInput && !normalizedV1Input) {
    return { warning: "Magpie 网关地址缺失或非本机回环地址（仅允许 127.0.0.1 / localhost / [::1]）" };
  }

  if (normalizedUrlInput && normalizedV1Input) {
    const parsedRoot = new URL(normalizedUrlInput);
    const parsedV1 = new URL(normalizedV1Input);
    if (parsedRoot.origin !== parsedV1.origin) {
      return { warning: "Magpie url 与 baseUrl 不同源（origin 不一致），已拦截" };
    }
    const rootFromUrl = stripV1Suffix(normalizedUrlInput);
    const rootFromBase = stripV1Suffix(normalizedV1Input);
    if (rootFromUrl !== rootFromBase || ensureV1Url(rootFromUrl) !== ensureV1Url(normalizedV1Input)) {
      return { warning: "Magpie url 与 baseUrl 路径前缀不一致，已拦截" };
    }
    return { url: rootFromUrl, v1BaseUrl: ensureV1Url(rootFromUrl) };
  }

  const root = stripV1Suffix((normalizedUrlInput ?? normalizedV1Input)!);
  return { url: root, v1BaseUrl: ensureV1Url(root) };
}

function isValidUpstreamModelId(id: string): boolean {
  return id.length > 0 && id.length <= maxModelIdLength && !/[,\s]/.test(id);
}

function normalizeModelEfforts(efforts: readonly string[] | undefined): ThinkingLevel[] {
  if (!efforts?.length) return [];
  const validSet = new Set<string>(thinkingLevels);
  const out: ThinkingLevel[] = [];
  const seen = new Set<ThinkingLevel>();
  for (const raw of efforts) {
    const mapped = raw.trim().toLowerCase() === "none" ? "off" : raw.trim().toLowerCase();
    if (validSet.has(mapped) && !seen.has(mapped as ThinkingLevel)) {
      const level = mapped as ThinkingLevel;
      seen.add(level);
      out.push(level);
    }
  }
  return out;
}

export function resolveWireProtocolFromEndpoints(
  upstreamModelId: string,
  nativeEndpoints: readonly string[],
): {
  protocol: WireProtocol;
  protocolMode?: OpenAiProtocolMode;
  preferredProtocol?: OpenAiWireProtocol;
  supportedProtocols?: OpenAiWireProtocol[];
} {
  const endpoints = new Set(nativeEndpoints.map(item => item.trim().replace(/\/+$/, "")));
  const hasAnthropic = endpoints.has("/v1/messages");
  const hasResponses = endpoints.has("/v1/responses");
  const hasChat = endpoints.has("/v1/chat/completions");

  if (hasAnthropic) {
    return { protocol: "anthropic-messages" };
  }
  if (hasResponses && hasChat) {
    return {
      protocol: "openai-responses",
      protocolMode: "auto",
      preferredProtocol: "openai-responses",
      supportedProtocols: ["openai-responses", "openai-completions"],
    };
  }
  if (hasResponses) {
    return {
      protocol: "openai-responses",
      protocolMode: "openai-responses",
      preferredProtocol: "openai-responses",
      supportedProtocols: ["openai-responses"],
    };
  }
  if (hasChat) {
    return {
      protocol: "openai-completions",
      protocolMode: "openai-completions",
      preferredProtocol: "openai-completions",
      supportedProtocols: ["openai-completions"],
    };
  }
  const preferred = officialWireProtocol(upstreamModelId);
  return {
    protocol: preferred,
    protocolMode: "auto",
    preferredProtocol: preferred,
  };
}

type RawBridgeModel = {
  id: string;
  name?: string;
  vision?: boolean;
  efforts?: string[];
  nativeEndpoints?: string[];
  contextWindow?: number;
  maxOutputTokens?: number;
};

type RawBridgePayload = {
  defaultModel?: string;
  url?: string;
  baseUrl?: string;
  apiKey?: string;
  gateway?: {
    version?: number;
    url?: string;
    baseUrl?: string;
    apiKey?: string;
    models?: RawBridgeModel[];
  };
};

function isPositiveInt(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0;
}

function isStringArray(value: unknown): value is string[] {
  return Array.isArray(value) && value.every(item => typeof item === "string");
}

function parseRawBridgeModel(value: unknown): RawBridgeModel | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  const obj = value as Record<string, unknown>;
  if (typeof obj.id !== "string") return null;
  if (obj.name !== undefined && typeof obj.name !== "string") return null;
  if (obj.vision !== undefined && typeof obj.vision !== "boolean") return null;
  if (obj.efforts !== undefined && !isStringArray(obj.efforts)) return null;
  if (obj.nativeEndpoints !== undefined && !isStringArray(obj.nativeEndpoints)) return null;
  if (obj.contextWindow !== undefined && !isPositiveInt(obj.contextWindow)) return null;
  if (obj.maxOutputTokens !== undefined && !isPositiveInt(obj.maxOutputTokens)) return null;
  return {
    id: obj.id,
    name: obj.name,
    vision: obj.vision,
    efforts: obj.efforts,
    nativeEndpoints: obj.nativeEndpoints,
    contextWindow: obj.contextWindow,
    maxOutputTokens: obj.maxOutputTokens,
  };
}

function parseRawBridgePayload(value: Record<string, unknown>): RawBridgePayload | null {
  for (const key of ["defaultModel", "url", "baseUrl", "apiKey"] as const) {
    if (value[key] !== undefined && typeof value[key] !== "string") return null;
  }
  let gateway: RawBridgePayload["gateway"];
  if (value.gateway !== undefined) {
    if (!value.gateway || typeof value.gateway !== "object" || Array.isArray(value.gateway)) {
      return null;
    }
    const gw = value.gateway as Record<string, unknown>;
    if (gw.version !== undefined && (typeof gw.version !== "number" || !Number.isSafeInteger(gw.version))) {
      return null;
    }
    for (const key of ["url", "baseUrl", "apiKey"] as const) {
      if (gw[key] !== undefined && typeof gw[key] !== "string") return null;
    }
    let models: RawBridgeModel[] | undefined;
    if (gw.models !== undefined) {
      if (!Array.isArray(gw.models)) return null;
      models = [];
      for (const item of gw.models) {
        const parsedModel = parseRawBridgeModel(item);
        if (!parsedModel) return null;
        models.push(parsedModel);
      }
    }
    gateway = {
      version: gw.version as number | undefined,
      url: gw.url as string | undefined,
      baseUrl: gw.baseUrl as string | undefined,
      apiKey: gw.apiKey as string | undefined,
      models,
    };
  }
  return {
    defaultModel: value.defaultModel as string | undefined,
    url: value.url as string | undefined,
    baseUrl: value.baseUrl as string | undefined,
    apiKey: value.apiKey as string | undefined,
    gateway,
  };
}

export function formatCodaUserAgent(appVersion = defaultAppVersion): string {
  const cleaned = appVersion.trim().replace(/[^A-Za-z0-9._+-]/g, "") || "1.0.0";
  return `CodaBot/${cleaned}`;
}

function computeProtocolScopeDigest(input: {
  url: string;
  v1BaseUrl: string;
  apiKey: string;
  models: RawBridgeModel[];
}): string {
  const keyDigest = createHash("sha256").update(input.apiKey).digest("hex");
  const wireSummary = input.models.map(item => [
    item.id.trim(),
    item.nativeEndpoints ?? [],
    item.contextWindow ?? 0,
    item.maxOutputTokens ?? 0,
  ]);
  return createHash("sha256")
    .update(`${input.url}\0${input.v1BaseUrl}\0${keyDigest}\0${JSON.stringify(wireSummary)}`)
    .digest("hex")
    .slice(0, 16);
}

function computeCatalogGeneration(input: {
  url: string;
  v1BaseUrl: string;
  apiKey: string;
  appVersion: string;
  defaultCatalogModelId?: string;
  models: ResolvedMagpieTextModel[];
}): string {
  const keyDigest = createHash("sha256").update(input.apiKey).digest("hex");
  const uiCatalogSummary = input.models.map(({ model }) => ({
    id: model.modelId,
    label: model.label,
    providerLabel: model.providerLabel,
    vision: model.vision ?? null,
    protocol: model.protocol,
    protocolMode: model.protocolMode ?? null,
    preferredProtocol: model.preferredProtocol ?? null,
    supportedProtocols: model.supportedProtocols ?? [],
    streaming: model.streaming,
    toolCalls: model.toolCalls,
    contextWindow: model.contextWindow,
    maxOutputTokens: model.maxOutputTokens,
    reasoningLevels: model.reasoningLevels,
    category: model.category,
  }));
  const digest = createHash("sha256")
    .update(
      JSON.stringify({
        url: input.url,
        v1BaseUrl: input.v1BaseUrl,
        keyDigest,
        appVersion: input.appVersion,
        defaultCatalogModelId: input.defaultCatalogModelId ?? null,
        models: uiCatalogSummary,
      }),
    )
    .digest("hex")
    .slice(0, 16);
  return `connected:${digest}`;
}

type FileStatIdentity = {
  dev: number;
  ino: number;
  size: number;
  mtimeMs: number;
};

type CacheEntry = FileStatIdentity & {
  appVersion: string;
  snapshot: MagpieBridgeSnapshot;
};

const snapshotCache = new Map<string, CacheEntry>();

async function statRegularBridgeFile(filePath: string): Promise<
  | { stat: FileStatIdentity }
  | { missing: true }
  | { warning: string }
> {
  let info;
  try {
    info = await lstat(filePath);
  } catch (error) {
    if ((error as NodeJS.ErrnoException)?.code === "ENOENT") {
      return { missing: true };
    }
    return { warning: `无法读取 Magpie 桥接文件状态：${error instanceof Error ? error.message : String(error)}` };
  }
  if (info.isSymbolicLink() || !info.isFile()) {
    return { warning: "拒绝读取非常规文件或符号链接的 Magpie 桥接配置" };
  }
  if (info.size > maxBridgeBytes) {
    return { warning: `Magpie 桥接文件体积超过上限（${info.size} > ${maxBridgeBytes} 字节）` };
  }
  return {
    stat: {
      dev: info.dev,
      ino: info.ino,
      size: info.size,
      mtimeMs: info.mtimeMs,
    },
  };
}

async function readBoundedBridgeFile(
  filePath: string,
  expected: FileStatIdentity,
): Promise<{ stat: FileStatIdentity; text: string } | { missing: true } | { warning: string }> {
  let handle;
  const flags = fsConstants.O_RDONLY | (typeof fsConstants.O_NOFOLLOW === "number" ? fsConstants.O_NOFOLLOW : 0);
  try {
    handle = await open(filePath, flags);
    const handleInfo = await handle.stat();
    if (!handleInfo.isFile() || handleInfo.dev !== expected.dev || handleInfo.ino !== expected.ino) {
      return { warning: "Magpie 桥接文件在打开期间发生变化或不是常规文件，本次跳过" };
    }
    if (handleInfo.size > maxBridgeBytes) {
      return { warning: `Magpie 桥接文件体积超过上限（${handleInfo.size} > ${maxBridgeBytes} 字节）` };
    }
    const chunks: Buffer[] = [];
    let totalBytes = 0;
    while (true) {
      const remaining = maxBridgeBytes + 1 - totalBytes;
      const chunk = Buffer.allocUnsafe(Math.min(readChunkBytes, remaining));
      const { bytesRead } = await handle.read(chunk, 0, chunk.length, null);
      if (bytesRead <= 0) break;
      totalBytes += bytesRead;
      if (totalBytes > maxBridgeBytes) {
        return { warning: `Magpie 桥接文件读取期间体积超过上限（>${maxBridgeBytes} 字节）` };
      }
      chunks.push(bytesRead === chunk.length ? chunk : chunk.subarray(0, bytesRead));
    }
    return {
      stat: {
        dev: handleInfo.dev,
        ino: handleInfo.ino,
        size: handleInfo.size,
        mtimeMs: handleInfo.mtimeMs,
      },
      text: Buffer.concat(chunks, totalBytes).toString("utf8"),
    };
  } catch (error) {
    const code = (error as NodeJS.ErrnoException)?.code;
    if (code === "ENOENT") return { missing: true };
    if (code === "ELOOP") return { warning: "拒绝读取符号链接的 Magpie 桥接配置" };
    return { warning: `读取 Magpie 桥接文件失败：${error instanceof Error ? error.message : String(error)}` };
  } finally {
    await handle?.close().catch(() => {});
  }
}

export function parseMagpieBridgeContent(
  rawText: string,
  filePath: string,
  appVersion = defaultAppVersion,
): MagpieBridgeSnapshot {
  const trimmed = rawText.trim();
  if (!trimmed) {
    return { connected: false, filePath, generation: "empty", models: [] };
  }
  let jsonValue: unknown;
  try {
    jsonValue = JSON.parse(trimmed);
  } catch {
    return {
      connected: false,
      filePath,
      generation: "invalid-json",
      models: [],
      warning: "Magpie 桥接文件不是合法的 JSON",
    };
  }
  if (!jsonValue || typeof jsonValue !== "object" || Array.isArray(jsonValue)) {
    return {
      connected: false,
      filePath,
      generation: "invalid-root",
      models: [],
      warning: "Magpie 桥接文件顶层必须是 JSON 对象",
    };
  }

  const data = parseRawBridgePayload(jsonValue as Record<string, unknown>);
  if (!data) {
    return {
      connected: false,
      filePath,
      generation: "invalid-schema",
      models: [],
      warning: "Magpie 桥接文件字段结构校验未通过",
    };
  }

  const hasTopApiKey = typeof data.apiKey === "string";
  const apiKey = (hasTopApiKey ? data.apiKey : data.gateway?.apiKey)?.trim() ?? "";
  const rawUrl = (typeof data.url === "string" ? data.url : data.gateway?.url)?.trim() ?? "";
  const rawBaseUrl = (typeof data.baseUrl === "string" ? data.baseUrl : data.gateway?.baseUrl)?.trim() ?? "";

  if (!apiKey && !rawUrl && !rawBaseUrl && !data.gateway) {
    return { connected: false, filePath, generation: "disconnected", models: [] };
  }
  if (!apiKey) {
    return { connected: false, filePath, generation: "missing-key", models: [] };
  }

  if (
    data.gateway?.apiKey !== undefined &&
    hasTopApiKey &&
    data.gateway.apiKey.trim() !== apiKey
  ) {
    return {
      connected: false,
      filePath,
      generation: "key-mismatch",
      models: [],
      warning: "Magpie 桥接文件顶层 apiKey 与 gateway.apiKey 不一致，已忽略",
    };
  }

  if (!data.gateway || data.gateway.version !== supportedGatewayVersion) {
    return {
      connected: false,
      filePath,
      generation: "unsupported-version",
      models: [],
      warning: `Magpie 桥接配置版本不受支持（需要 gateway.version = ${supportedGatewayVersion}）`,
    };
  }

  const endpointCheck = validateConsistentLoopbackEndpoints(rawUrl, rawBaseUrl);
  if ("warning" in endpointCheck) {
    return {
      connected: false,
      filePath,
      generation: "invalid-endpoint",
      models: [],
      warning: endpointCheck.warning,
    };
  }
  const { url, v1BaseUrl } = endpointCheck;

  if (data.gateway.url) {
    const gwCheck = validateConsistentLoopbackEndpoints(data.gateway.url, data.gateway.baseUrl ?? v1BaseUrl);
    if ("warning" in gwCheck || gwCheck.url !== url || gwCheck.v1BaseUrl !== v1BaseUrl) {
      return {
        connected: false,
        filePath,
        generation: "gateway-endpoint-mismatch",
        models: [],
        warning: "Magpie 顶层网关地址与 gateway 内地址不一致，已忽略",
      };
    }
  }

  const rawModels = data.gateway.models ?? [];
  const scopeDigest = computeProtocolScopeDigest({ url, v1BaseUrl, apiKey, models: rawModels });
  const userAgent = formatCodaUserAgent(appVersion);
  const models: ResolvedMagpieTextModel[] = [];
  const seen = new Set<string>();

  for (const rawModel of rawModels) {
    const id = rawModel.id.trim();
    if (!isValidUpstreamModelId(id) || seen.has(id)) continue;
    seen.add(id);
    const label = rawModel.name?.trim() || id;
    const contextWindow = rawModel.contextWindow ?? officialContextWindow(id) ?? fallbackContextWindow;
    const maxOutputTokens = Math.min(
      rawModel.maxOutputTokens ?? officialMaxOutputTokens(id) ?? fallbackMaxOutputTokens,
      contextWindow,
    );
    const normalizedEfforts = normalizeModelEfforts(rawModel.efforts);
    const reasoningLevels = normalizedEfforts.length ? normalizedEfforts : (officialThinkingLevels(id) ?? []);
    const wire = resolveWireProtocolFromEndpoints(id, rawModel.nativeEndpoints ?? []);
    const scopeKey = `custom:${magpieProviderId}\0${url}\0${v1BaseUrl}\0${wire.protocol}\0${scopeDigest}`;
    const effectiveProtocol: WireProtocol = wire.protocol === "anthropic-messages"
      ? "anthropic-messages"
      : resolveOpenAiProtocolOrder({
          scopeKey,
          modelId: id,
          protocol: wire.protocolMode ?? "auto",
          preferredProtocol: wire.preferredProtocol ?? officialWireProtocol(id),
          supportedProtocols: wire.supportedProtocols,
        })[0]!;
    // 两个 OpenAI 端点都开放时，嵌入内核可选 Chat；显式声明的未知端点不猜协议。
    const kernelWire = rawModel.nativeEndpoints?.length && wire.protocol !== "anthropic-messages"
      ? wire.supportedProtocols?.find(protocol => protocol === "openai-completions") : effectiveProtocol;
    const catalogModelId = customModelKey(magpieProviderId, id);
    models.push({
      providerId: magpieProviderId,
      providerName: magpieProviderLabel,
      upstreamModelId: id,
      baseUrl: url,
      v1BaseUrl,
      apiKey,
      scopeKey,
      kernelProtocol: kernelWire === "openai-responses" ? undefined : kernelWire,
      headers: { "User-Agent": userAgent },
      model: {
        providerLabel: magpieProviderLabel,
        customProviderId: magpieProviderId,
        protocol: effectiveProtocol,
        ...(wire.protocolMode ? { protocolMode: wire.protocolMode } : {}),
        ...(wire.preferredProtocol ? { preferredProtocol: wire.preferredProtocol } : {}),
        ...(wire.supportedProtocols?.length ? { supportedProtocols: wire.supportedProtocols } : {}),
        modelId: catalogModelId,
        label,
        ...(typeof rawModel.vision === "boolean" ? { vision: rawModel.vision } : {}),
        streaming: true,
        toolCalls: true,
        contextWindow,
        maxOutputTokens,
        reasoningLevels,
        category: magpieProviderLabel,
      },
    });
  }

  const defaultCandidate = data.defaultModel?.trim() ?? "";
  let warning: string | undefined;
  let defaultUpstreamModelId: string | undefined;
  if (defaultCandidate) {
    if (seen.has(defaultCandidate)) {
      defaultUpstreamModelId = defaultCandidate;
    } else {
      warning = `Magpie 默认模型 "${defaultCandidate}" 不在当前同步的模型目录中，已回退本地默认模型`;
    }
  }
  const defaultCatalogModelId = defaultUpstreamModelId
    ? customModelKey(magpieProviderId, defaultUpstreamModelId)
    : undefined;
  const generation = computeCatalogGeneration({
    url,
    v1BaseUrl,
    apiKey,
    appVersion,
    defaultCatalogModelId,
    models,
  });

  return {
    connected: true,
    filePath,
    generation,
    defaultUpstreamModelId,
    defaultCatalogModelId,
    url,
    v1BaseUrl,
    apiKey,
    models,
    ...(warning ? { warning } : {}),
  };
}

export async function readMagpieBridge(
  options: ReadMagpieBridgeOptions = {},
): Promise<MagpieBridgeSnapshot> {
  const candidates = resolveMagpieBridgeCandidates({
    botHome: options.botHome,
    userHome: options.userHome,
    allowUserHomeFallback: options.allowUserHomeFallback,
  });
  const primaryPath = candidates[0]!;
  if (options.relayActive) {
    return { connected: false, filePath: primaryPath, generation: "relay", models: [] };
  }
  const appVersion = options.appVersion ?? defaultAppVersion;

  for (const filePath of candidates) {
    const statResult = await statRegularBridgeFile(filePath);
    if ("missing" in statResult) {
      snapshotCache.delete(filePath);
      continue;
    }
    if ("warning" in statResult) {
      snapshotCache.delete(filePath);
      return {
        connected: false,
        filePath,
        generation: "stat-warning",
        models: [],
        warning: statResult.warning,
      };
    }

    const cached = snapshotCache.get(filePath);
    if (
      cached &&
      cached.dev === statResult.stat.dev &&
      cached.ino === statResult.stat.ino &&
      cached.size === statResult.stat.size &&
      cached.mtimeMs === statResult.stat.mtimeMs &&
      cached.appVersion === appVersion
    ) {
      return cached.snapshot;
    }

    const readResult = await readBoundedBridgeFile(filePath, statResult.stat);
    if ("missing" in readResult) {
      snapshotCache.delete(filePath);
      continue;
    }
    if ("warning" in readResult) {
      snapshotCache.delete(filePath);
      return {
        connected: false,
        filePath,
        generation: "read-warning",
        models: [],
        warning: readResult.warning,
      };
    }

    const snapshot = parseMagpieBridgeContent(readResult.text, filePath, appVersion);
    if (snapshot.warning) {
      console.warn(snapshot.warning);
    }
    snapshotCache.set(filePath, {
      ...readResult.stat,
      appVersion,
      snapshot,
    });
    return snapshot;
  }

  return { connected: false, filePath: primaryPath, generation: "missing", models: [] };
}

export async function listMagpieTextModels(
  options: ReadMagpieBridgeOptions = {},
): Promise<ResolvedMagpieTextModel[]> {
  const snapshot = await readMagpieBridge(options);
  return snapshot.connected ? snapshot.models : [];
}

export async function resolveMagpieTextModel(
  modelId: string,
  requiredProviderId?: string,
  options: ReadMagpieBridgeOptions = {},
): Promise<ResolvedMagpieTextModel | null> {
  if (options.relayActive) return null;
  if (requiredProviderId !== undefined && requiredProviderId !== magpieProviderId) {
    return null;
  }
  const parsed = parseCustomModelKey(modelId.trim());
  let upstreamId: string | null = null;
  if (parsed) {
    if (parsed.providerId !== magpieProviderId) return null;
    upstreamId = parsed.modelId;
  } else if (requiredProviderId === magpieProviderId) {
    const trimmed = modelId.trim();
    upstreamId = isValidUpstreamModelId(trimmed) ? trimmed : null;
  }
  if (!upstreamId) return null;

  const snapshot = await readMagpieBridge(options);
  if (!snapshot.connected) return null;
  return snapshot.models.find(entry => entry.upstreamModelId === upstreamId) ?? null;
}

// 保护磁盘 settings.botLastModel 不被临时选用的 custom:magpie:* 覆盖，确保断开 Magpie 后无损恢复本地默认模型。
export function sanitizePersistedBotLastModel(
  incomingSettings: Record<string, unknown>,
  previousStoredSettings: Record<string, unknown>,
): void {
  const incomingPick = incomingSettings.botLastModel;
  if (!incomingPick || typeof incomingPick !== "object" || Array.isArray(incomingPick)) {
    return;
  }
  const incomingModelId = (incomingPick as { modelId?: unknown }).modelId;
  if (!isMagpieModelId(incomingModelId)) {
    return;
  }
  const previousPick = previousStoredSettings.botLastModel;
  const previousModelId =
    previousPick && typeof previousPick === "object" && !Array.isArray(previousPick)
      ? (previousPick as { modelId?: unknown }).modelId
      : undefined;
  if (typeof previousModelId === "string" && previousModelId.trim() && !isMagpieModelId(previousModelId)) {
    incomingSettings.botLastModel = previousPick;
  } else {
    delete incomingSettings.botLastModel;
  }
}

export function resolveEffectiveDefaultBotModel<T extends { modelId: string; thinkingLevel?: ThinkingLevel }>(
  savedBotLastModel: T | undefined,
  snapshot: MagpieBridgeSnapshot,
): { modelId: string; thinkingLevel?: ThinkingLevel } | undefined {
  if (snapshot.connected && snapshot.defaultCatalogModelId) {
    const exists = snapshot.models.some(item => item.model.modelId === snapshot.defaultCatalogModelId);
    if (exists) {
      return { modelId: snapshot.defaultCatalogModelId };
    }
  }
  if (!savedBotLastModel?.modelId) return undefined;
  if (isMagpieModelId(savedBotLastModel.modelId)) {
    const stillAvailable =
      snapshot.connected &&
      snapshot.models.some(item => item.model.modelId === savedBotLastModel.modelId);
    return stillAvailable ? savedBotLastModel : undefined;
  }
  return savedBotLastModel;
}
