import { createCipheriv, createDecipheriv, randomBytes, randomUUID } from "node:crypto";
import { dirname, resolve } from "node:path";
import { chmod, lstat, mkdir, readFile, readdir, writeAtomic } from "@coda/file";
import { customModelKey, parseCustomModelKey } from "@coda/contracts/customModel";
import { readResponseTextLimited } from "@coda/identity/oidc";
import type { MediaModel } from "@coda/media/types";
import { getDirectMusicCapabilities } from "@coda/music";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import { findVideoChannelAdapter, isEmbeddingModelId, parseUpstreamReasoningLevels, parseUpstreamSupportedProtocols, reasoningLevelsSchema, resolveModelVendor, resolveUpstreamCompatModel } from "@coda/providers/compat";
import { resolveOpenAiProtocolOrder, type OpenAiProtocolMode, type OpenAiWireProtocol } from "@coda/server-kit/ai";
import { z } from "zod";
import conf from "@/utils/conf";
import { officialContextWindow, officialMaxOutputTokens, officialThinkingLevels, officialWireProtocol } from "@/utils/desktop/officialModels";
import { isProviderVaultAuthorityExpected, providerProxyErrorHeader, requireProviderVaultAuthority, type ProviderVaultView } from "@/utils/desktop/providerVaultAuthority";
import { upgradeStoredState } from "@/utils/desktop/storedStateVersion";
import { isCloudRelayActive } from "@/utils/mobileLink/cloudRelay";
import {
  isMagpieModelId,
  listMagpieTextModels,
  magpieProviderId,
  readMagpieBridge,
  resolveMagpieTextModel,
  sanitizePersistedBotLastModel,
  type ResolvedMagpieTextModel,
} from "@/utils/desktop/magpieBridge";

export { isMagpieModelId, readMagpieBridge, sanitizePersistedBotLastModel };

const directory = resolve(dirname(conf.path), "offlineProviders");
const keyFile = resolve(directory, "key");
const stateFile = resolve(directory, "state.json");
const aad = Buffer.from("desktopOfflineProviders:v1");
const maxModelsResponseBytes = 2 * 1024 * 1024;
const modelsRequestTimeoutMs = 15000;
// 目录标识为 custom:<供应商 ID>:<模型 ID>，需落在请求校验的 256 字符内；已存的更长 ID 仍可读取。
export const maxCustomModelIdLength = 200;

// embedding：向量模型，只供记忆检索，不进聊天与媒体模型列表（docs/memoryAndContext.md）。
export const offlineModelTypeSchema = z.enum(["text", "image", "video", "audio", "embedding"]);
export type OfflineModelType = z.infer<typeof offlineModelTypeSchema>;
export const offlineProviderProtocolSchema = z.enum(["openai", "openaiCompletions", "openaiResponses", "anthropic"]);
export type OfflineProviderProtocol = z.infer<typeof offlineProviderProtocolSchema>;

export const offlineProviderModelSchema = z.strictObject({
  id: z.string().trim().min(1).max(256).regex(/^[^,\s]+$/),
  label: z.string().trim().min(1).max(128),
  type: offlineModelTypeSchema.default("text"),
  streaming: z.boolean().optional(),
  toolCalls: z.boolean().optional(),
  contextWindow: z.number().int().positive().max(10485760).optional(),
  maxOutputTokens: z.number().int().positive().max(1048576).optional(),
  // 模型支持的思考强度；不填时客户端用通用档位。
  reasoningLevels: reasoningLevelsSchema.optional(),
});

export type OfflineProviderModel = z.infer<typeof offlineProviderModelSchema>;

const storedProviderSchema = z.strictObject({
  id: z.string().min(1).max(64),
  name: z.string().trim().min(1).max(64),
  protocol: offlineProviderProtocolSchema.default("openai"),
  baseUrl: z.string().min(1).max(2048),
  apiKey: z.string().max(4096),
  enabled: z.boolean(),
  models: z.array(offlineProviderModelSchema).max(512),
  createdAt: z.number().int().nonnegative(),
  updatedAt: z.number().int().nonnegative(),
});

type StoredProvider = z.infer<typeof storedProviderSchema>;

// 供应商记录的结构版本（信封里的 version 是加密格式版本，与此无关）；改动结构时递增，并在 providerStateSteps 补转换。
const providerStateVersion = 1;
const providerStateSteps: Parameters<typeof upgradeStoredState>[2] = {};

const stateSchema = z.strictObject({
  version: z.literal(providerStateVersion).optional(),
  providers: z.array(storedProviderSchema).max(128).default([]),
});

type StoredState = z.infer<typeof stateSchema>;

const encryptedEnvelopeSchema = z.strictObject({
  version: z.literal(1),
  iv: z.string().min(1),
  tag: z.string().min(1),
  data: z.string().min(1),
});

export type OfflineProviderView = {
  id: string;
  name: string;
  protocol: OfflineProviderProtocol;
  baseUrl: string;
  hasApiKey: boolean;
  apiKeyMasked: string;
  enabled: boolean;
  models: OfflineProviderModel[];
  createdAt: number;
  updatedAt: number;
};

// model.modelId 是目录标识，发往供应商时使用 upstreamModelId。
export type ResolvedCustomTextModel = {
  providerId: string;
  providerName: string;
  upstreamModelId: string;
  baseUrl: string;
  v1BaseUrl: string;
  apiKey: string;
  scopeKey: string;
  viaVaultProxy?: boolean;
  headers?: Record<string, string>;
  model: {
    providerLabel: string;
    customProviderId: string;
    protocol: "openai-completions" | "openai-responses" | "anthropic-messages";
    protocolMode?: OpenAiProtocolMode;
    preferredProtocol?: OpenAiWireProtocol;
    supportedProtocols?: OpenAiWireProtocol[];
    modelId: string;
    label: string;
    streaming: boolean;
    toolCalls: boolean;
    contextWindow: number;
    maxOutputTokens: number;
    reasoningLevels: ThinkingLevel[];
    category: string;
  };
};

export type ResolvedCustomMediaModel = {
  providerId: string;
  providerName: string;
  upstreamModelId: string;
  origin: string;
  baseUrl: string;
  apiKey: string;
  model: MediaModel & { customProviderId?: string };
};

let queue: Promise<unknown> = Promise.resolve();

function serial<T>(fn: () => Promise<T>): Promise<T> {
  const next = queue.then(fn, fn);
  queue = next.then(
    () => undefined,
    () => undefined,
  );
  return next;
}

function badRequest(message: string): Error & { status: number } {
  return Object.assign(new Error(message), { status: 400 });
}

export function normalizeProviderBaseUrl(value: string): string {
  const trimmed = value.trim();
  if (!trimmed) {
    throw badRequest("供应商 Base URL 必须是不含账号、查询参数或锚点的 HTTP(S) 地址");
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw badRequest("供应商 Base URL 必须是不含账号、查询参数或锚点的 HTTP(S) 地址");
  }
  if (
    (parsed.protocol !== "http:" && parsed.protocol !== "https:") ||
    parsed.username ||
    parsed.password ||
    parsed.search ||
    parsed.hash
  ) {
    throw badRequest("供应商 Base URL 必须是不含账号、查询参数或锚点的 HTTP(S) 地址");
  }
  const pathname = parsed.pathname.replace(/\/+$/, "");
  if (!pathname || pathname === "/") {
    return parsed.origin;
  }
  return `${parsed.origin}${pathname}`;
}

export function toOpenAiV1BaseUrl(baseUrl: string): string {
  const normalized = normalizeProviderBaseUrl(baseUrl);
  const parsed = new URL(normalized);
  const pathname = parsed.pathname.replace(/\/+$/, "");
  if (pathname === "/v1" || pathname.endsWith("/v1") || pathname.includes("/v1/")) {
    return normalized;
  }
  return `${normalized}/v1`;
}

// Anthropic SDK 会自行拼接 /v1/messages，基址需去掉末尾的 /v1。
export function toAnthropicBaseUrl(baseUrl: string): string {
  return normalizeProviderBaseUrl(baseUrl).replace(/\/v1$/, "");
}

export function toProviderOrigin(baseUrl: string): string {
  return new URL(normalizeProviderBaseUrl(baseUrl)).origin;
}

function maskApiKey(apiKey: string): string {
  const trimmed = apiKey.trim();
  if (!trimmed) return "";
  if (trimmed.length <= 8) return "••••••••";
  return `${trimmed.slice(0, 4)}••••${trimmed.slice(-4)}`;
}

function toProviderView(provider: StoredProvider): OfflineProviderView {
  const hasApiKey = Boolean(provider.apiKey.trim());
  return {
    id: provider.id,
    name: provider.name,
    protocol: provider.protocol,
    baseUrl: provider.baseUrl,
    hasApiKey,
    apiKeyMasked: hasApiKey ? maskApiKey(provider.apiKey) : "",
    enabled: provider.enabled,
    models: provider.models,
    createdAt: provider.createdAt,
    updatedAt: provider.updatedAt,
  };
}

async function prepareStorageKey(): Promise<Buffer> {
  await mkdir(directory, { recursive: true, mode: 0o700 });
  const dirInfo = await lstat(directory);
  if (!dirInfo.isDirectory() || dirInfo.isSymbolicLink()) {
    throw new Error("离线供应商存储目录不能为符号链接");
  }
  await chmod(directory, 0o700);
  try {
    await lstat(keyFile);
  } catch (cause) {
    if ((cause as NodeJS.ErrnoException).code !== "ENOENT") throw cause;
    if ((await readdir(directory)).includes("state.json")) {
      throw new Error("离线供应商存储密钥缺失，请恢复备份；已有记录未清空");
    }
    await writeAtomic(keyFile, randomBytes(32), { exclusive: true, mode: 0o600 }).catch((error: NodeJS.ErrnoException) => {
      if (error.code !== "EEXIST") throw error;
    });
  }
  const keyInfo = await lstat(keyFile);
  if (!keyInfo.isFile() || keyInfo.isSymbolicLink()) {
    throw new Error("离线供应商密钥必须为普通文件");
  }
  await chmod(keyFile, 0o600);
  const key = await readFile(keyFile);
  if (key.byteLength !== 32) {
    throw new Error("离线供应商存储密钥无效，请恢复备份；已有记录未清空");
  }
  return key;
}

async function ensureSafeStatePath() {
  const current = await lstat(stateFile).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return null;
    throw error;
  });
  if (current && (!current.isFile() || current.isSymbolicLink())) {
    throw new Error("离线供应商状态记录必须为普通文件");
  }
  return current;
}

function sealState(state: StoredState, key: Buffer): string {
  const iv = randomBytes(12);
  const cipher = createCipheriv("aes-256-gcm", key, iv);
  cipher.setAAD(aad);
  const plaintext = Buffer.from(JSON.stringify(state), "utf8");
  const encrypted = Buffer.concat([cipher.update(plaintext), cipher.final()]);
  const tag = cipher.getAuthTag();
  return JSON.stringify({
    version: 1,
    iv: iv.toString("base64url"),
    tag: tag.toString("base64url"),
    data: encrypted.toString("base64url"),
  });
}

function unsealState(raw: string, key: Buffer): StoredState {
  let decrypted: string;
  try {
    const envelope = encryptedEnvelopeSchema.parse(JSON.parse(raw));
    const decipher = createDecipheriv("aes-256-gcm", key, Buffer.from(envelope.iv, "base64url"));
    decipher.setAAD(aad);
    decipher.setAuthTag(Buffer.from(envelope.tag, "base64url"));
    decrypted = Buffer.concat([
      decipher.update(Buffer.from(envelope.data, "base64url")),
      decipher.final(),
    ]).toString("utf8");
  } catch (cause) {
    throw new Error("离线供应商记录无法解密，请恢复原密钥；已有记录未清空", { cause });
  }
  // 这里存的是用户手填的 API Key，转不成当前结构时不自动改名或丢弃，报错并保留原文件。
  let content: unknown;
  try {
    content = JSON.parse(decrypted);
  } catch {
    content = undefined;
  }
  const upgraded = upgradeStoredState(content, providerStateVersion, providerStateSteps, "离线供应商记录");
  try {
    const parsed = stateSchema.parse(upgraded);
    return {
      providers: parsed.providers.map(item => ({
        ...item,
        baseUrl: normalizeProviderBaseUrl(item.baseUrl),
      })),
    };
  } catch (cause) {
    throw new Error("离线供应商记录格式已过期或不一致，密钥正常；请移走该旧记录后重新配置，旧记录未清空", { cause });
  }
}

async function readStateUnlocked(): Promise<StoredState> {
  if (isProviderVaultAuthorityExpected()) {
    throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, code: "PROVIDER_VAULT_UNAVAILABLE" });
  }
  const key = await prepareStorageKey();
  const current = await ensureSafeStatePath();
  if (!current) return { providers: [] };
  await chmod(stateFile, 0o600);
  const raw = await readFile(stateFile, "utf8");
  return unsealState(raw, key);
}

async function writeStateUnlocked(state: StoredState): Promise<void> {
  if (isProviderVaultAuthorityExpected()) {
    throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, code: "PROVIDER_VAULT_UNAVAILABLE" });
  }
  const key = await prepareStorageKey();
  await ensureSafeStatePath();
  const validated = stateSchema.parse({ ...state, version: providerStateVersion });
  const payload = sealState(validated, key);
  await writeAtomic(stateFile, payload, { mode: 0o600 });
  await chmod(stateFile, 0o600);
}

function sanitizeModelsInput(
  models:
    | Array<{
        id: string;
        label?: string;
        type?: OfflineModelType;
        streaming?: boolean;
        toolCalls?: boolean;
        contextWindow?: number;
        maxOutputTokens?: number;
        reasoningLevels?: ThinkingLevel[];
      }>
    | undefined,
): OfflineProviderModel[] {
  if (!models || models.length === 0) return [];
  const seen = new Set<string>();
  const normalized: OfflineProviderModel[] = [];
  for (const item of models) {
    const id = item.id.trim();
    if (!id) continue;
    const compat = resolveUpstreamCompatModel(id);
    const type = item.type ?? compat.type;
    const label = (item.label?.trim() || compat.label || id).slice(0, 128);
    const parsed = offlineProviderModelSchema.parse({
      id,
      label,
      type,
      ...(item.streaming !== undefined ? { streaming: item.streaming } : {}),
      ...(item.toolCalls !== undefined ? { toolCalls: item.toolCalls } : {}),
      ...(item.contextWindow !== undefined ? { contextWindow: item.contextWindow } : {}),
      ...(item.maxOutputTokens !== undefined ? { maxOutputTokens: item.maxOutputTokens } : {}),
      ...(item.reasoningLevels?.length ? { reasoningLevels: item.reasoningLevels } : {}),
    });
    if (seen.has(parsed.id)) continue;
    seen.add(parsed.id);
    normalized.push(parsed);
  }
  return normalized;
}

export async function listOfflineProviders(): Promise<OfflineProviderView[]> {
  if (isProviderVaultAuthorityExpected()) {
    return await requireProviderVaultAuthority().list();
  }
  return serial(async () => {
    const state = await readStateUnlocked();
    return state.providers.map(toProviderView);
  });
}

export async function saveOfflineProvider(input: {
  id?: string;
  name?: string;
  protocol?: OfflineProviderProtocol;
  baseUrl?: string;
  apiKey?: string;
  clearApiKey?: boolean;
  enabled?: boolean;
  models?: Array<{
    id: string;
    label?: string;
    type?: OfflineModelType;
    streaming?: boolean;
    toolCalls?: boolean;
    contextWindow?: number;
    maxOutputTokens?: number;
    reasoningLevels?: ThinkingLevel[];
  }>;
}): Promise<OfflineProviderView> {
  if (isProviderVaultAuthorityExpected()) {
    const authority = requireProviderVaultAuthority();
    return await authority.save({
      ...input,
      ...(input.models !== undefined ? { models: sanitizeModelsInput(input.models) } : {}),
    });
  }
  return serial(async () => {
    if (input.id?.trim() === magpieProviderId) {
      throw badRequest("供应商 ID magpie 为系统保留标识");
    }
    const state = await readStateUnlocked();
    const now = Date.now();
    const existingIndex = input.id ? state.providers.findIndex(item => item.id === input.id) : -1;
    if (input.id && existingIndex < 0) {
      throw Object.assign(new Error("目标供应商不存在或已被删除"), { status: 404 });
    }
    const existing = existingIndex >= 0 ? state.providers[existingIndex] : undefined;

    const rawName = input.name !== undefined ? input.name.trim() : (existing?.name ?? "");
    if (!rawName || rawName.length > 64) {
      throw badRequest("供应商名称长度需在 1 到 64 个字符之间");
    }

    const rawBaseUrl = input.baseUrl !== undefined ? input.baseUrl : (existing?.baseUrl ?? "");
    const baseUrl = normalizeProviderBaseUrl(rawBaseUrl);

    const trimmedKey = input.apiKey?.trim() ?? "";
    let resolvedApiKey = existing?.apiKey ?? "";
    if (input.clearApiKey === true) {
      resolvedApiKey = "";
    } else if (trimmedKey) {
      resolvedApiKey = trimmedKey;
    } else if (existing && existing.apiKey && normalizeProviderBaseUrl(existing.baseUrl) !== baseUrl) {
      throw badRequest("已修改供应商 Base URL，请重新输入对应的 API Key 或选择清空后再保存");
    }

    const protocol = input.protocol ?? existing?.protocol ?? "openai";
    const sanitized = input.models !== undefined ? sanitizeModelsInput(input.models) : (existing?.models ?? []);
    // Anthropic Messages 只承载文本对话，媒体模型须走 OpenAI 兼容供应商。
    const models = protocol === "anthropic" ? sanitized.map(item => ({ ...item, type: "text" as const })) : sanitized;

    const record: StoredProvider = storedProviderSchema.parse({
      id: existing?.id ?? randomUUID(),
      name: rawName,
      protocol,
      baseUrl,
      apiKey: resolvedApiKey,
      enabled: input.enabled ?? existing?.enabled ?? true,
      models,
      createdAt: existing?.createdAt ?? now,
      updatedAt: now,
    });

    if (existingIndex >= 0) {
      state.providers[existingIndex] = record;
    } else {
      state.providers.push(record);
    }

    await writeStateUnlocked(state);
    return toProviderView(record);
  });
}

export async function removeOfflineProvider(id: string): Promise<{ removed: boolean }> {
  if (isProviderVaultAuthorityExpected()) {
    return await requireProviderVaultAuthority().remove(id);
  }
  return serial(async () => {
    const targetId = id.trim();
    if (!targetId) return { removed: false };
    const state = await readStateUnlocked();
    const nextProviders = state.providers.filter(item => item.id !== targetId);
    if (nextProviders.length === state.providers.length) return { removed: false };
    await writeStateUnlocked({ providers: nextProviders });
    return { removed: true };
  });
}

type RemoteModel = {
  id: string;
  label: string;
  type: OfflineModelType;
  reasoningLevels?: ThinkingLevel[];
  supportedProtocols?: OpenAiWireProtocol[];
};

function parseRemoteModelsPayload(rawText: string): RemoteModel[] {
  let parsed: unknown;
  try {
    parsed = JSON.parse(rawText);
  } catch {
    throw badRequest("上游返回的模型列表不是合法的 JSON");
  }
  const items: unknown[] = Array.isArray(parsed)
    ? parsed
    : parsed && typeof parsed === "object" && Array.isArray((parsed as { data?: unknown }).data)
      ? ((parsed as { data: unknown[] }).data ?? [])
      : parsed && typeof parsed === "object" && Array.isArray((parsed as { models?: unknown }).models)
        ? ((parsed as { models: unknown[] }).models ?? [])
        : [];

  const seen = new Set<string>();
  const result: RemoteModel[] = [];
  for (const entry of items) {
    const rawId =
      typeof entry === "string"
        ? entry
        : entry && typeof entry === "object" && typeof (entry as { id?: unknown }).id === "string"
          ? (entry as { id: string }).id
          : entry && typeof entry === "object" && typeof (entry as { name?: unknown }).name === "string"
            ? (entry as { name: string }).name
            : "";
    const id = rawId.trim();
    if (!id || !/^[^,\s]+$/.test(id) || id.length > maxCustomModelIdLength || seen.has(id)) continue;
    seen.add(id);
    const compat = resolveUpstreamCompatModel(id);
    const reasoningLevels = parseUpstreamReasoningLevels(entry);
    const supportedProtocols = parseUpstreamSupportedProtocols(entry);
    result.push({
      id,
      label: compat.label.slice(0, 128) || id.slice(0, 128),
      type: isEmbeddingModelId(id) ? "embedding" : compat.type,
      ...(reasoningLevels ? { reasoningLevels } : {}),
      ...(supportedProtocols ? { supportedProtocols } : {}),
    });
    if (result.length >= 512) break;
  }
  return result;
}

export async function fetchRemoteProviderModels(
  input: {
    id?: string;
    protocol?: OfflineProviderProtocol;
    baseUrl?: string;
    apiKey?: string;
    clearApiKey?: boolean;
  },
  signal?: AbortSignal,
): Promise<RemoteModel[]> {
  const vaultMode = isProviderVaultAuthorityExpected();
  const authority = vaultMode ? requireProviderVaultAuthority() : undefined;
  let storedLegacy: StoredProvider | undefined;
  let storedVault: ProviderVaultView | undefined;
  if (input.id) {
    if (authority) {
      storedVault = (await authority.list()).find(item => item.id === input.id);
    } else {
      storedLegacy = await serial(async () => {
        const state = await readStateUnlocked();
        return state.providers.find(item => item.id === input.id);
      });
    }
  }
  const storedMeta = storedVault ?? storedLegacy;

  const rawBaseUrl = input.baseUrl?.trim() || storedMeta?.baseUrl || "";
  if (!rawBaseUrl) throw badRequest("请先填写供应商 Base URL");
  const normalizedBaseUrl = normalizeProviderBaseUrl(rawBaseUrl);

  const explicitApiKey = input.apiKey?.trim() ?? "";
  let resolvedApiKey = "";
  let useVaultProxy = false;
  if (input.clearApiKey === true) {
    resolvedApiKey = "";
  } else if (explicitApiKey) {
    resolvedApiKey = explicitApiKey;
  } else if (storedVault && normalizeProviderBaseUrl(storedVault.baseUrl) === normalizedBaseUrl) {
    useVaultProxy = true;
  } else if (storedLegacy && normalizeProviderBaseUrl(storedLegacy.baseUrl) === normalizedBaseUrl) {
    resolvedApiKey = storedLegacy.apiKey;
  } else if (storedVault?.hasApiKey || storedLegacy?.apiKey) {
    throw badRequest("已修改供应商 Base URL，请重新输入对应的 API Key 后再获取模型");
  }

  const anthropic = (input.protocol ?? storedMeta?.protocol) === "anthropic";
  const fixedResponses = (input.protocol ?? storedMeta?.protocol) === "openaiResponses";
  const v1BaseUrl = toOpenAiV1BaseUrl(normalizedBaseUrl);
  const candidateUrls: string[] = [];
  const headers: Record<string, string> = {
    Accept: "application/json",
  };
  if (useVaultProxy && authority && storedVault) {
    if (anthropic) {
      const endpoint = authority.proxyEndpoint(storedVault.id, "anthropic");
      candidateUrls.push(`${endpoint.url}/v1/models`);
      headers["anthropic-version"] = "2023-06-01";
      headers["x-api-key"] = endpoint.proxyToken;
    } else {
      const v1Endpoint = authority.proxyEndpoint(storedVault.id, "openai-v1");
      candidateUrls.push(`${v1Endpoint.url}/models`);
      if (v1BaseUrl !== normalizedBaseUrl) {
        candidateUrls.push(`${authority.proxyEndpoint(storedVault.id, "base").url}/models`);
      }
      headers.Authorization = `Bearer ${v1Endpoint.proxyToken}`;
    }
  } else {
    candidateUrls.push(anthropic ? `${toAnthropicBaseUrl(normalizedBaseUrl)}/v1/models` : `${v1BaseUrl}/models`);
    if (!anthropic && v1BaseUrl !== normalizedBaseUrl) {
      candidateUrls.push(`${normalizedBaseUrl}/models`);
    }
    if (anthropic) {
      headers["anthropic-version"] = "2023-06-01";
      if (resolvedApiKey) headers["x-api-key"] = resolvedApiKey;
    } else if (resolvedApiKey) {
      headers.Authorization = `Bearer ${resolvedApiKey}`;
    }
  }

  const timeoutSignal = AbortSignal.timeout(modelsRequestTimeoutMs);
  const combinedSignal = signal ? AbortSignal.any([signal, timeoutSignal]) : timeoutSignal;

  let lastStatus = 0;
  for (let index = 0; index < candidateUrls.length; index += 1) {
    const url = candidateUrls[index]!;
    let response: Response;
    try {
      response = await fetch(url, {
        method: "GET",
        headers,
        redirect: "error",
        signal: combinedSignal,
      });
    } catch (error) {
      if (signal?.aborted) throw signal.reason ?? error;
      throw Object.assign(
        new Error(useVaultProxy ? "服务暂时不可用，请稍后再试" : "无法连接供应商地址，请检查 Base URL 与网络状态"),
        { status: 503 },
      );
    }
    lastStatus = response.status;
    if (response.status === 404 && index + 1 < candidateUrls.length) {
      await response.body?.cancel().catch(() => {});
      continue;
    }
    if (useVaultProxy && response.status === 503 && response.headers.get(providerProxyErrorHeader) === "1") {
      await response.body?.cancel().catch(() => {});
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
    }
    if (!response.ok) {
      await response.body?.cancel().catch(() => {});
      throw Object.assign(new Error(`获取上游模型列表失败（HTTP ${response.status}）`), { status: 502 });
    }
    const text = await readResponseTextLimited(response, maxModelsResponseBytes);
    const models = parseRemoteModelsPayload(text);
    return (anthropic || fixedResponses) ? models.map(item => ({ ...item, type: "text" as const })) : models;
  }

  throw Object.assign(new Error(`获取上游模型列表失败（HTTP ${lastStatus}）`), { status: 502 });
}

const fallbackContextWindow = 262144;

type RuntimeProvider =
  | (StoredProvider & { vaultBacked: false })
  | (ProviderVaultView & { vaultBacked: true });

async function readRuntimeProviders(): Promise<RuntimeProvider[]> {
  if (isProviderVaultAuthorityExpected()) {
    const views = await requireProviderVaultAuthority().list();
    return views.map(item => ({ ...item, vaultBacked: true as const }));
  }
  return serial(async () => (await readStateUnlocked()).providers.map(item => ({ ...item, vaultBacked: false as const })));
}

export function customProviderScopeKey(provider: Pick<StoredProvider, "id" | "baseUrl" | "protocol" | "updatedAt">): string {
  return `custom:${provider.id}\0${provider.baseUrl}\0${provider.protocol}\0${provider.updatedAt}`;
}

function toCustomTextModelEntry(provider: RuntimeProvider, model: OfflineProviderModel): ResolvedCustomTextModel {
  const compat = resolveUpstreamCompatModel(model.id);
  let targetBaseUrl = provider.baseUrl;
  let targetV1BaseUrl = toOpenAiV1BaseUrl(provider.baseUrl);
  let targetApiKey = provider.vaultBacked ? "" : provider.apiKey;
  if (provider.vaultBacked) {
    const authority = requireProviderVaultAuthority();
    const anthropicEndpoint = authority.proxyEndpoint(provider.id, "anthropic");
    const openAiEndpoint = authority.proxyEndpoint(provider.id, "openai-v1");
    targetBaseUrl = anthropicEndpoint.url;
    targetV1BaseUrl = openAiEndpoint.url;
    targetApiKey = openAiEndpoint.proxyToken;
  }
  const scopeKey = customProviderScopeKey(provider);
  const defaultStreaming = compat.type === "text" ? compat.streaming : true;
  const defaultToolCalls = compat.type === "text" ? compat.toolCalls : true;
  const defaultMaxOutput = compat.type === "text" ? compat.maxOutputTokens : 16384;
  const cachedMeta = upstreamLevels.get(provider.id);
  const supportedProtocols = provider.protocol === "openai" ? cachedMeta?.protocols.get(model.id) : undefined;
  const preferredProtocol = provider.protocol === "anthropic" ? undefined : officialWireProtocol(model.id);
  const protocolMode: OpenAiProtocolMode | undefined = provider.protocol === "anthropic"
    ? undefined
    : provider.protocol === "openaiCompletions"
      ? "openai-completions"
      : provider.protocol === "openaiResponses"
        ? "openai-responses"
        : "auto";
  const resolvedProtocol: "openai-completions" | "openai-responses" | "anthropic-messages" = provider.protocol === "anthropic"
    ? "anthropic-messages"
    : resolveOpenAiProtocolOrder({
        scopeKey,
        modelId: model.id,
        protocol: protocolMode,
        preferredProtocol: preferredProtocol ?? officialWireProtocol(model.id),
        supportedProtocols,
      })[0]!;
  return {
    providerId: provider.id,
    providerName: provider.name,
    upstreamModelId: model.id,
    baseUrl: targetBaseUrl,
    v1BaseUrl: targetV1BaseUrl,
    apiKey: targetApiKey,
    scopeKey,
    viaVaultProxy: provider.vaultBacked,
    model: {
      providerLabel: provider.name,
      customProviderId: provider.id,
      protocol: resolvedProtocol,
      ...(protocolMode ? { protocolMode } : {}),
      ...(preferredProtocol ? { preferredProtocol } : {}),
      ...(supportedProtocols?.length ? { supportedProtocols } : {}),
      modelId: customModelKey(provider.id, model.id),
      label: model.label || compat.label || model.id,
      streaming: model.streaming ?? defaultStreaming,
      toolCalls: model.toolCalls ?? defaultToolCalls,
      // 上下文与最大输出：手动声明优先，其次官方目录的模型上限，都没有时用通用默认值。
      contextWindow: model.contextWindow ?? officialContextWindow(model.id) ?? fallbackContextWindow,
      maxOutputTokens: model.maxOutputTokens ?? officialMaxOutputTokens(model.id) ?? defaultMaxOutput,
      // 手动声明优先，其次上游模型列表的声明，再查官方目录；都没有时为空，由客户端用通用档位。
      reasoningLevels: model.reasoningLevels ?? cachedMeta?.levels.get(model.id) ?? officialThinkingLevels(model.id) ?? [],
      category: provider.name,
    },
  };
}

function buildMediaModelEntry(
  provider: Pick<StoredProvider, "id" | "name">,
  model: OfflineProviderModel,
  mediaType: "image" | "video" | "audio",
): MediaModel & { customProviderId?: string } {
  const compat = resolveUpstreamCompatModel(model.id);
  const label = model.label || compat.label || model.id;
  const modelId = customModelKey(provider.id, model.id);

  if (mediaType === "image") {
    return {
      providerLabel: provider.name,
      customProviderId: provider.id,
      category: provider.name,
      modelId,
      label,
      type: "image",
      protocol: "openaiImages",
      vendor: "openaiImages",
      endpointStyle: "auto",
      mode: ["text", "singleImage", "multiReference"],
      imageSizes: ["1024x1024", "1536x1024", "1024x1536"],
      imageRatios: ["1:1", "3:2", "2:3"],
    };
  }

  if (mediaType === "video" && compat.type === "video" && findVideoChannelAdapter(model.id)) {
    // 已登记渠道适配器的模型能力即上游插件的协议矩阵，自定义供应商直连同一插件时不能套用通用时长与分辨率。
    return {
      providerLabel: provider.name, customProviderId: provider.id, category: provider.name, modelId, label,
      type: "video", protocol: "newApiVideoAsync", ...(compat.vendor ? { vendor: compat.vendor } : {}), endpointStyle: "auto",
      mode: compat.modes, durationResolutionMap: compat.durationResolutionMap, ...(compat.audio === undefined ? {} : { audio: compat.audio }),
    };
  }

  if (mediaType === "video") {
    const vendor = resolveModelVendor(model.id, "video", "newApiVideoAsync");
    return {
      providerLabel: provider.name,
      customProviderId: provider.id,
      category: provider.name,
      modelId,
      label,
      type: "video",
      protocol: "newApiVideoAsync",
      vendor,
      endpointStyle: "auto",
      mode:
        vendor === "seedance"
          ? [
              "text",
              "singleImage",
              "startFrameOptional",
              "startEndRequired",
              "endFrameOptional",
              ["imageReference:9", "videoReference:3", "audioReference:3"],
            ]
          : ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional"],
      durationResolutionMap: [{ duration: [5, 10], resolution: ["768p", "1080p", "2K"] }],
      ...(vendor === "seedance" ? { audio: "optional" as const } : {}),
    };
  }

  // 音乐与语音同属音频模型，按模型能力区分；缺少音乐能力档案的音乐模型无法校验参数，按语音处理。
  // 音乐能力的 modelId 须与目录标识一致，前端与校验按目录标识核对；执行时再换回上游模型 ID。
  const capability = compat.type === "audio" && compat.protocol === "newApiMusicAsync" ? getDirectMusicCapabilities(model.id) : undefined;
  const music = capability ? { ...capability, modelId } : undefined;
  const protocol = music ? "newApiMusicAsync" : "openaiSpeech";
  const vendor = resolveModelVendor(model.id, "audio", protocol);
  return {
    providerLabel: provider.name,
    customProviderId: provider.id,
    category: provider.name,
    modelId,
    label,
    type: "audio",
    protocol,
    vendor,
    endpointStyle: "auto",
    ...(music ? { music } : {}),
    ...(vendor === "seedAudio" ? { sampleRates: [8000, 16000, 22050, 24000, 32000, 44100, 48000] } : {}),
  };
}

// 目录标识定位供应商与模型；旧媒体任务只记录了上游模型 ID，凭任务保存的供应商 ID 恢复。
function findCustomModel<T extends RuntimeProvider>(providers: T[], modelId: string, requiredProviderId?: string) {
  const key = parseCustomModelKey(modelId.trim());
  const providerId = key?.providerId ?? requiredProviderId;
  if (!providerId || (requiredProviderId && providerId !== requiredProviderId)) return null;
  const provider = providers.find(item => item.id === providerId && item.enabled);
  const target = key?.modelId ?? modelId.trim();
  const model = provider?.models.find(item => item.id === target);
  return provider && model ? { provider, model } : null;
}

// 上游模型列表里声明的思考强度，按供应商缓存在内存里；配置变化（updatedAt）或过期后重新拉取，拉取失败时沿用旧结果并稍后重试。
// ACT: 只放内存、不落盘，应用重启后首次列模型时再拉；上游不可达时回退到官方目录与通用档位。
const upstreamLevelsTtlMs = 10 * 60 * 1000;
const upstreamLevelsRetryMs = 60 * 1000;
const upstreamLevelsTimeoutMs = 5000;
const upstreamLevels = new Map<string, {
  version: number;
  expires: number;
  levels: Map<string, ThinkingLevel[]>;
  protocols: Map<string, OpenAiWireProtocol[]>;
}>();
const upstreamLevelsPending = new Map<string, Promise<void>>();

// 在文件锁外调用：拉取上游列表本身也要读配置，放在锁里会互相等待。
async function ensureUpstreamLevels(providers: RuntimeProvider[]) {
  await Promise.all(providers.map(provider => {
    const cached = upstreamLevels.get(provider.id);
    if (cached?.version === provider.updatedAt && cached.expires > Date.now()) return;
    let pending = upstreamLevelsPending.get(provider.id);
    if (!pending) {
      const previousLevels = cached?.version === provider.updatedAt ? cached.levels : new Map<string, ThinkingLevel[]>();
      const previousProtocols = cached?.version === provider.updatedAt ? cached.protocols : new Map<string, OpenAiWireProtocol[]>();
      pending = fetchRemoteProviderModels({ id: provider.id }, AbortSignal.timeout(upstreamLevelsTimeoutMs))
        .then(models => ({
          ttl: upstreamLevelsTtlMs,
          levels: new Map(models.flatMap(item => item.reasoningLevels ? [[item.id, item.reasoningLevels] as const] : [])),
          protocols: new Map(models.flatMap(item => item.supportedProtocols ? [[item.id, item.supportedProtocols] as const] : [])),
        }))
        .catch(() => ({ ttl: upstreamLevelsRetryMs, levels: previousLevels, protocols: previousProtocols }))
        .then(({ ttl, levels, protocols }) => {
          upstreamLevels.set(provider.id, { version: provider.updatedAt, expires: Date.now() + ttl, levels, protocols });
        })
        .finally(() => upstreamLevelsPending.delete(provider.id));
      upstreamLevelsPending.set(provider.id, pending);
    }
    return pending;
  }));
}

export async function listEnabledCustomTextModels(): Promise<ResolvedCustomTextModel[]> {
  const relayActive = isCloudRelayActive();
  const [allProviders, magpieModels] = await Promise.all([
    readRuntimeProviders(),
    listMagpieTextModels({ relayActive }),
  ]);
  const providers = allProviders.filter(provider => provider.enabled && provider.id !== magpieProviderId);
  await ensureUpstreamLevels(providers.filter(provider => provider.models.some(model => model.type === "text")));
  const offlineModels = providers.flatMap(provider =>
    provider.models.filter(model => model.type === "text").map(model => toCustomTextModelEntry(provider, model)));
  return [...offlineModels, ...magpieModels];
}

export async function resolveCustomTextModel(
  modelId: string,
  requiredProviderId?: string,
): Promise<ResolvedCustomTextModel | null> {
  if (requiredProviderId === magpieProviderId || (requiredProviderId === undefined && isMagpieModelId(modelId))) {
    return resolveMagpieTextModel(modelId, requiredProviderId, { relayActive: isCloudRelayActive() });
  }
  const found = findCustomModel(await readRuntimeProviders(), modelId, requiredProviderId);
  if (found?.model.type !== "text") return null;
  await ensureUpstreamLevels([found.provider]);
  return toCustomTextModelEntry(found.provider, found.model);
}

export async function getMagpieBridgeState(): Promise<{
  connected: boolean;
  generation: string;
  defaultModel: string | null;
  models: ResolvedMagpieTextModel["model"][];
}> {
  const snapshot = await readMagpieBridge({ relayActive: isCloudRelayActive() });
  return {
    connected: snapshot.connected,
    generation: snapshot.generation,
    defaultModel: snapshot.connected ? (snapshot.defaultCatalogModelId ?? null) : null,
    models: snapshot.connected ? snapshot.models.map(entry => entry.model) : [],
  };
}

export async function listEnabledCustomMediaModels(): Promise<(MediaModel & { customProviderId?: string })[]> {
  const providers = await readRuntimeProviders();
  return providers.filter(provider => provider.enabled && provider.protocol !== "anthropic").flatMap(provider =>
    provider.models.flatMap(model => model.type === "text" || model.type === "embedding" ? [] : [buildMediaModelEntry(provider, model, model.type)]));
}

export type ResolvedCustomEmbeddingModel = { modelId: string; label: string; providerLabel: string; upstreamModelId: string; v1BaseUrl: string; apiKey: string; viaVaultProxy?: boolean };

function toCustomEmbeddingModel(provider: RuntimeProvider, model: OfflineProviderModel): ResolvedCustomEmbeddingModel {
  let targetV1BaseUrl = toOpenAiV1BaseUrl(provider.baseUrl);
  let targetApiKey = provider.vaultBacked ? "" : provider.apiKey;
  if (provider.vaultBacked) {
    const endpoint = requireProviderVaultAuthority().proxyEndpoint(provider.id, "openai-v1");
    targetV1BaseUrl = endpoint.url;
    targetApiKey = endpoint.proxyToken;
  }
  return {
    modelId: customModelKey(provider.id, model.id), label: model.label, providerLabel: provider.name,
    upstreamModelId: model.id, v1BaseUrl: targetV1BaseUrl, apiKey: targetApiKey,
    ...(provider.vaultBacked ? { viaVaultProxy: true } : {}),
  };
}

// 向量模型只走 OpenAI 兼容协议的 /v1/embeddings，Anthropic 协议的供应商没有向量接口。
export async function listEnabledCustomEmbeddingModels(): Promise<ResolvedCustomEmbeddingModel[]> {
  const providers = await readRuntimeProviders();
  return providers.filter(provider => provider.enabled && provider.protocol !== "anthropic")
    .flatMap(provider => provider.models.filter(model => model.type === "embedding").map(model => toCustomEmbeddingModel(provider, model)));
}

export async function resolveCustomEmbeddingModel(modelId: string): Promise<ResolvedCustomEmbeddingModel | null> {
  const found = findCustomModel(await readRuntimeProviders(), modelId);
  if (!found || found.provider.protocol === "anthropic" || found.model.type !== "embedding") return null;
  return toCustomEmbeddingModel(found.provider, found.model);
}

export async function resolveCustomMediaModel(
  modelId: string,
  mediaType: "image" | "video" | "audio",
  requiredProviderId?: string,
): Promise<ResolvedCustomMediaModel | null> {
  const found = findCustomModel(await readRuntimeProviders(), modelId, requiredProviderId);
  if (!found || found.provider.protocol === "anthropic" || found.model.type !== mediaType) return null;
  let targetBaseUrl = found.provider.baseUrl;
  let targetApiKey = found.provider.vaultBacked ? "" : found.provider.apiKey;
  if (found.provider.vaultBacked) {
    const endpoint = requireProviderVaultAuthority().proxyEndpoint(found.provider.id, "media");
    targetBaseUrl = endpoint.url;
    targetApiKey = endpoint.proxyToken;
  }
  return {
    providerId: found.provider.id,
    providerName: found.provider.name,
    upstreamModelId: found.model.id,
    origin: toProviderOrigin(found.provider.baseUrl),
    baseUrl: targetBaseUrl,
    apiKey: targetApiKey,
    model: buildMediaModelEntry(found.provider, found.model, mediaType),
  };
}
