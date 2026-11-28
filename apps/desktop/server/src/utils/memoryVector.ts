import { randomUUID } from "node:crypto";
import { parseCustomModelKey } from "@coda/contracts/customModel";
import { readResponseTextLimited } from "@coda/identity/oidc";
import conf from "@/utils/conf";
import * as desktopAccount from "@/utils/desktop/account";
import { accountEpochHeader, accountProxyErrorHeader, accountTenantHeader } from "@/utils/desktop/accountVaultAuthority";
import * as desktopProviders from "@/utils/desktop/providers";
import { providerProxyErrorHeader } from "@/utils/desktop/providerVaultAuthority";
import { isCloudRelayActive } from "@/utils/mobileLink/cloudRelay";
import { isMemoryEnabled } from "@/utils/personalization";
import { hybridSearch, pendingEmbeddings, saveEmbeddings, searchMemories } from "@/utils/memoryStore";

// 记忆的向量检索（docs/memoryAndContext.md）：主人在「设置 → 个性化」选了向量模型才启用，选的是账号模型时经 SSO /v1 网关调用并计费，
// 自定义供应商的向量模型直接请求本机配置的地址。没选、模型不可用或超时时一律退回关键词检索，不阻塞对话。
const queryTimeoutMs = 8000;
const indexTimeoutMs = 60000;
const indexBatch = 32;
const indexRounds = 20;
const failureBackoffMs = 60000;
const maxResponseBytes = 32 * 1024 * 1024;

export function embeddingModelId() {
  const value = conf.get("settings", {}).personalization;
  const id = value && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>).embeddingModelId : undefined;
  return typeof id === "string" && id.trim() ? id.trim() : undefined;
}

function invalidResponse() {
  return Object.assign(new Error("向量模型返回的结果无效"), { status: 502 });
}

// 返回归一化后的向量，点积即余弦相似度；条数、下标、维度对不上或含非有限数时报错，不写入半截结果。
export async function embedTexts(modelId: string, texts: string[], signal?: AbortSignal) {
  if (parseCustomModelKey(modelId) && isCloudRelayActive()) {
    throw Object.assign(new Error("接力连接仅可使用当前登录账号有权限的模型"), { status: 403 });
  }
  const custom = parseCustomModelKey(modelId) ? await desktopProviders.resolveCustomEmbeddingModel(modelId) : undefined;
  if (custom === null) throw Object.assign(new Error("所选的向量模型已停用或已移除，请在设置的个性化里重新选择"), { status: 409 });
  // 网关按 request_id 幂等计费；自定义供应商不一定认识这个参数，不带。
  const accountSession = custom ? undefined : await desktopAccount.siteSession();
  const useAccountProxy = Boolean(accountSession?.viaAccountVaultProxy && accountSession.gatewayProxyBaseUrl);
  const target = custom
    ? { url: `${custom.v1BaseUrl}/embeddings`, apiKey: custom.apiKey, body: { model: custom.upstreamModelId }, extraHeaders: undefined }
    : {
        url: useAccountProxy ? `${accountSession!.gatewayProxyBaseUrl}/v1/embeddings` : `${desktopAccount.gatewayOrigin()}/v1/embeddings`,
        apiKey: accountSession!.credentials.accessToken,
        body: { model: modelId, request_id: randomUUID() },
        extraHeaders: useAccountProxy
          ? {
              [accountTenantHeader]: accountSession!.tenant,
              ...(accountSession!.accountEpoch !== undefined ? { [accountEpochHeader]: String(accountSession!.accountEpoch) } : {}),
            }
          : undefined,
      };
  let response: Response;
  try {
    response = await fetch(target.url, {
      method: "POST",
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
        ...(target.apiKey ? { Authorization: `Bearer ${target.apiKey}` } : {}),
        ...(target.extraHeaders ?? {}),
      },
      body: JSON.stringify({ ...target.body, input: texts, encoding_format: "float" }),
      redirect: "error",
      signal,
    });
  } catch (error) {
    if (signal?.aborted) throw signal.reason ?? error;
    throw Object.assign(
      new Error(custom?.viaVaultProxy || useAccountProxy ? "服务暂时不可用，请稍后再试" : "无法连接向量模型，请检查网络或供应商地址"),
      { status: 503, cause: error },
    );
  }
  if (!response.ok) {
    await response.body?.cancel().catch(() => {});
    if (
      (custom?.viaVaultProxy && response.status === 503 && response.headers.get(providerProxyErrorHeader) === "1") ||
      (useAccountProxy && response.status === 503 && response.headers.get(accountProxyErrorHeader) === "1")
    ) {
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
    }
    if (useAccountProxy && (response.status === 401 || response.status === 403 || response.status === 409) && response.headers.get(accountProxyErrorHeader) === "1") {
      throw Object.assign(new Error("账号登录状态已失效或变更，请重新操作"), { status: response.status });
    }
    throw Object.assign(new Error(`向量模型请求失败（HTTP ${response.status}）`), { status: response.status === 402 ? 402 : 502 });
  }
  let parsed: { data?: { index?: unknown; embedding?: unknown }[] };
  try { parsed = JSON.parse(await readResponseTextLimited(response, maxResponseBytes)); } catch { throw invalidResponse(); }
  if (!Array.isArray(parsed?.data) || parsed.data.length !== texts.length) throw invalidResponse();
  const vectors: Float32Array[] = new Array(texts.length);
  for (const [position, item] of parsed.data.entries()) {
    const index = typeof item?.index === "number" ? item.index : position;
    const values = item?.embedding;
    if (!Number.isInteger(index) || index < 0 || index >= texts.length || vectors[index] || !Array.isArray(values) || !values.length) throw invalidResponse();
    if (vectors[0] && values.length !== vectors[0].length) throw invalidResponse();
    let norm = 0;
    for (const value of values) {
      if (typeof value !== "number" || !Number.isFinite(value)) throw invalidResponse();
      norm += value * value;
    }
    if (!norm) throw invalidResponse();
    const scale = 1 / Math.sqrt(norm);
    vectors[index] = Float32Array.from(values as number[], value => value * scale);
  }
  return vectors;
}

let indexing = false;
let indexAgain = false;
let failedAt = 0;

// 后台补齐向量：没有向量、或向量来自别的模型的有效条目按批请求。同一时间只跑一个，期间再触发的合并成跑完后再查一遍；
// 失败后一分钟内不再请求，避免模型不可用时每次读写记忆都去撞。
export function indexMemories() {
  const model = embeddingModelId();
  if (!model || !isMemoryEnabled() || Date.now() - failedAt < failureBackoffMs) return;
  if (indexing) { indexAgain = true; return; }
  indexing = true;
  void (async () => {
    do {
      indexAgain = false;
      for (let round = 0; round < indexRounds; round++) {
        const { rows, generation } = await pendingEmbeddings(model, indexBatch);
        if (!rows.length || embeddingModelId() !== model) break;
        const vectors = await embedTexts(model, rows.map(row => row.content), AbortSignal.timeout(indexTimeoutMs));
        await saveEmbeddings(model, rows.map((row, index) => ({ id: row.id, vector: vectors[index]! })), generation);
      }
    } while (indexAgain && embeddingModelId() === model);
  })().catch(error => {
    failedAt = Date.now();
    console.error("记忆向量索引失败，稍后重试", error);
  }).finally(() => { indexing = false; });
}

// 检索：有查询词且选了向量模型时关键词与向量融合，否则只用关键词；向量检索失败时退回关键词并说明原因。
export async function searchMemoriesHybrid(scopes: string[], query: string, signal?: AbortSignal) {
  const model = embeddingModelId();
  if (!query.trim() || !model || !scopes.length) return { memories: await searchMemories(scopes, query), retrieval: "keyword" as const };
  indexMemories();
  try {
    const timeout = AbortSignal.timeout(queryTimeoutMs);
    const [vector] = await embedTexts(model, [query.trim()], signal ? AbortSignal.any([signal, timeout]) : timeout);
    return { memories: await hybridSearch(scopes, query, model, vector!), retrieval: "hybrid" as const };
  } catch (error) {
    if (signal?.aborted) throw error;
    const reason = error instanceof Error ? error.message : String(error);
    return { memories: await searchMemories(scopes, query), retrieval: "keyword" as const, degraded: `向量检索暂不可用（${reason}），已改用关键词检索` };
  }
}
