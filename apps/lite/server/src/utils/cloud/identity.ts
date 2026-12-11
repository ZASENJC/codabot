import { createHash, timingSafeEqual } from "node:crypto";
import { z } from "zod";
import {
  createOidcClient,
  createOidcRandom,
  createPkcePair,
  createSafeOutboundFetch,
  readJwtKid,
  readResponseTextLimited,
  verifyEs256Jwt,
} from "@coda/identity/oidc";
import type { OidcPublicJwk, TenantId } from "@coda/identity/oidc";
import { identityTokenHash } from "@coda/identity/service";
import { tenantLabels, type IdentitySession, type SiteEntitlement, type SiteModelMetadata, type SiteModelPricing, type TextWireProtocol } from "@coda/identity/types";
import { dedupAndSortGatewayModels } from "@coda/music-server/modelCatalog";
import { modelCatalogEntrySchema } from "@coda/providers/compat";
import type { CloudDatabase } from "@/utils/cloud/database";
import type { ProjectChannel } from "@/utils/cloud/types";

const uuidRegex = /^[0-9a-f]{8}-[0-9a-f]{4}-[1-8][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i;
const nonceFormatRegex = /^[A-Za-z0-9_-]{43}$/;
const tenantSchema = z.enum(["coda", "siteA", "siteB"]);
const maxSsoResponseBytes = 2 * 1024 * 1024;
// 站点模型在多个分组时每组各占一条，权益响应按桌面端同样放宽到 8 MiB。
const maxSsoEntitlementBytes = 8 * 1024 * 1024;

export type CallbackErrorCode = "invalid_callback" | "expired" | "access_denied" | "upstream_error";

const rawGatewayModelsSchema = z.object({
  data: z.array(z.object({
    id: z.string().min(1).max(256),
    coda: z.object({
      id: z.string().optional(),
      upstreamModelId: z.string().optional(),
      group: z.string().optional(),
      groupLabel: z.string().optional(),
      isPrimary: z.boolean().optional(),
      mediaType: z.string().optional(),
      supportedEndpoints: z.array(z.string()).optional(),
      endpointConstrained: z.boolean().optional(),
      preferredEndpoint: z.string().optional(),
      groupRatio: z.number().optional(),
      pricing: z.record(z.string(), z.unknown()).nullable().optional(),
      vendor: z.string().nullable().optional(),
      subscriptionOnly: z.boolean().optional(),
      spec: z.record(z.string(), z.unknown()).nullable().optional(),
    }).optional(),
    label: z.string().optional(),
    modelSpec: z.unknown().optional(),
    metadata: z.record(z.string(), z.unknown()).optional(),
  })),
});

function extractGatewayErrorDetail(rawText: string): { code?: string; message?: string; noCharge?: boolean } {
  try {
    const parsed = JSON.parse(rawText) as {
      code?: unknown;
      message?: unknown;
      no_charge?: unknown;
      error?: {
        code?: unknown;
        message?: unknown;
        no_charge?: unknown;
        details?: Array<{ reason?: unknown; metadata?: Record<string, unknown> }>;
      };
    };
    let code: string | undefined;
    if (typeof parsed?.error?.code === "string" && parsed.error.code.trim()) code = parsed.error.code.trim();
    else if (typeof parsed?.code === "string" && parsed.code.trim()) code = parsed.code.trim();
    else {
      const reason = parsed?.error?.details?.find(item => typeof item?.reason === "string" && item.reason.trim())?.reason;
      if (typeof reason === "string") code = reason.trim();
    }
    const rawMsg = typeof parsed?.error?.message === "string"
      ? parsed.error.message
      : (typeof parsed?.message === "string" ? parsed.message : undefined);
    const message = rawMsg?.replace(/[\x00-\x1f\x7f-\x9f]/g, " ").trim().slice(0, 200) || undefined;
    let noCharge = parsed?.error?.no_charge === true || parsed?.no_charge === true;
    if (!noCharge && Array.isArray(parsed?.error?.details)) {
      noCharge = parsed.error.details.some(item => {
        const flag = item?.metadata?.no_charge;
        return flag === true || flag === "true" || flag === "1";
      });
    }
    return { ...(code ? { code } : {}), ...(message ? { message } : {}), ...(noCharge ? { noCharge: true } : {}) };
  } catch {
    return {};
  }
}

function parseRetryAfterSeconds(headers: Headers): number | undefined {
  const raw = headers.get("retry-after")?.trim();
  if (!raw || !/^\d{1,6}$/.test(raw)) return undefined;
  const seconds = Number(raw);
  return Number.isSafeInteger(seconds) && seconds > 0 ? seconds : undefined;
}

export function mapGatewayErrorMessage(
  status: number,
  code?: string,
  upstreamMessage?: string,
  retryAfterSeconds?: number,
): string | undefined {
  const msg = upstreamMessage?.trim() || undefined;
  switch (code) {
    case "site_insufficient_quota":
      return msg ? `合作站点余额不足，请到该站点充值（${msg}）` : "合作站点余额不足，请到该站点充值";
    case "insufficient_points":
      return "积分不足，请充值后再试";
    case "session_revoked":
      return "登录会话已失效，请重新登录";
    case "site_session_expired":
      return "合作站点登录状态已失效，请重新用该站点登录";
    case "missing_api_key":
    case "invalid_api_key":
      return "登录凭证已失效，请重新登录";
    case "user_disabled":
      return "账号已停用";
    case "model_not_found":
      return "模型已下线，请重选";
    case "endpoint_not_supported":
      return "该模型不支持当前协议";
    case "too_many_concurrent_requests":
      return "并发请求数已达上限，请稍后再试";
    case "rate_limited":
      return "请求过于频繁，请稍后再试";
    case "upstream_rate_limited":
      return retryAfterSeconds ? `模型上游请求限流，请在 ${retryAfterSeconds} 秒后重试` : "模型上游请求限流，请稍后再试";
    case "upstream_invalid_request":
      return msg || "请求内容被模型上游拒绝，请调整后重试";
    case "upstream_error":
      return status === 502 ? "服务暂时不可用，请稍后再试" : (msg || "模型上游暂时异常，请稍后再试");
    case "site_unavailable":
      return "合作站点暂不可用，请稍后再试";
    case "upstream_unavailable":
      return "模型上游暂不可用，请稍后再试";
    case "duplicate_request":
    case "request_conflict":
      return "重复请求正在处理或已提交，请勿重复发送";
    default:
      return status === 402 ? "积分不足，请充值后再试" : undefined;
  }
}

function mapTextEndpoint(endpoint: string): TextWireProtocol | undefined {
  const normalized = endpoint.trim().toLowerCase();
  if (normalized === "openai" || normalized === "openai-completions") return "openai-completions";
  if (normalized === "openai-response" || normalized === "openai-responses") return "openai-responses";
  if (normalized === "anthropic" || normalized === "anthropic-messages") return "anthropic-messages";
  if (normalized === "gemini" || normalized === "google-generative-ai") return "google-generative-ai";
  return undefined;
}

function isEmbeddingModelId(id: string): boolean {
  const lower = id.trim().toLowerCase();
  return !lower.includes("rerank") && (
    lower.includes("embed")
    || lower.startsWith("voyage-")
    || ["bge-", "gte-", "e5-"].some(prefix =>
      lower.startsWith(prefix) || ["/", "_", "-"].some(sep => lower.includes(`${sep}${prefix}`)),
    )
  );
}

function projectCodaPricing(rawPricing: Record<string, unknown> | null | undefined, groupRatio?: number): SiteModelPricing | undefined {
  const ratio = typeof groupRatio === "number" && Number.isFinite(groupRatio) && groupRatio > 0
    ? groupRatio
    : (typeof rawPricing?.ratio === "number" && Number.isFinite(rawPricing.ratio) && rawPricing.ratio > 0 ? rawPricing.ratio : undefined);
  if (!rawPricing) return undefined;
  if (typeof rawPricing.perCall === "number" && Number.isFinite(rawPricing.perCall) && rawPricing.perCall >= 0) {
    return { callPrice: rawPricing.perCall, quotaType: 1, ...(ratio !== undefined ? { groupRatio: ratio } : {}) };
  }
  if (
    typeof rawPricing.input === "number" && Number.isFinite(rawPricing.input) && rawPricing.input >= 0 &&
    typeof rawPricing.output === "number" && Number.isFinite(rawPricing.output) && rawPricing.output >= 0
  ) {
    return {
      tokenPrices: {
        input: rawPricing.input,
        output: rawPricing.output,
        ...(typeof rawPricing.cacheRead === "number" && Number.isFinite(rawPricing.cacheRead) && rawPricing.cacheRead >= 0 ? { cacheRead: rawPricing.cacheRead } : {}),
        ...(typeof rawPricing.cacheWrite === "number" && Number.isFinite(rawPricing.cacheWrite) && rawPricing.cacheWrite >= 0 ? { cacheWrite: rawPricing.cacheWrite } : {}),
      },
      quotaType: 0,
      ...(ratio !== undefined ? { groupRatio: ratio } : {}),
    };
  }
  if (typeof rawPricing.unsupported === "string" && rawPricing.unsupported.trim()) {
    return { unsupportedReason: rawPricing.unsupported.trim(), quotaType: 0, ...(ratio !== undefined ? { groupRatio: ratio } : {}) };
  }
  return undefined;
}

function fallbackModelLabel(entryId: string, upstreamModelId?: string): string {
  const upstream = upstreamModelId?.trim();
  if (upstream) return upstream;
  const at = entryId.lastIndexOf("@");
  if (at > 0) {
    const head = entryId.slice(0, at).trim();
    if (head) return head;
  }
  return entryId;
}

function synthesizeCatalogSpec(
  entryId: string,
  mediaType: string,
  rawSpec?: Record<string, unknown> | null,
  upstreamModelId?: string,
) {
  const label = typeof rawSpec?.label === "string" && rawSpec.label.trim()
    ? rawSpec.label.trim()
    : fallbackModelLabel(entryId, upstreamModelId);
  const pick = (keys: readonly string[]) => {
    const out: Record<string, unknown> = {};
    if (!rawSpec) return out;
    for (const key of keys) {
      if (rawSpec[key] !== undefined && rawSpec[key] !== null) out[key] = rawSpec[key];
    }
    return out;
  };
  let candidate: Record<string, unknown> | undefined;
  if (mediaType === "text") {
    candidate = {
      id: entryId,
      label,
      type: "text",
      protocol: "openaiChatCompletions",
      streaming: typeof rawSpec?.streaming === "boolean" ? rawSpec.streaming : true,
      toolCalls: typeof rawSpec?.toolCalls === "boolean" ? rawSpec.toolCalls : true,
      ...pick(["contextWindow", "maxOutputTokens", "reasoningLevels"]),
    };
  } else if (mediaType === "image") {
    candidate = {
      id: entryId,
      label,
      type: "image",
      protocol: "openaiImages",
      ...pick(["vendor", "endpointStyle", "modes", "imageSizes", "imageRatios", "qualities", "outputFormats", "maxReferences", "supportsMask"]),
    };
  } else if (mediaType === "video") {
    candidate = {
      id: entryId,
      label,
      type: "video",
      protocol: "newApiVideoAsync",
      ...pick(["vendor", "endpointStyle", "modes", "durationResolutionMap", "audio"]),
    };
  } else if (mediaType === "audio") {
    const protocol = rawSpec?.protocol === "newApiMusicAsync" ? "newApiMusicAsync" : "openaiSpeech";
    candidate = {
      id: entryId,
      label,
      type: "audio",
      protocol,
      ...pick(["vendor", "endpointStyle", "voices", "formats", "sampleRates", "maxReferences", "music"]),
    };
  } else {
    return undefined;
  }
  const parsed = modelCatalogEntrySchema.safeParse(candidate);
  if (parsed.success) return parsed.data;
  if (mediaType === "text") {
    return modelCatalogEntrySchema.parse({ id: entryId, label, type: "text", protocol: "openaiChatCompletions", streaming: true, toolCalls: true });
  }
  return undefined;
}

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function sameString(left: string, right: string): boolean {
  const a = Buffer.from(left, "utf8");
  const b = Buffer.from(right, "utf8");
  return a.length === b.length && a.length > 0 && timingSafeEqual(a, b);
}

function callbackFailure(reasonCode: CallbackErrorCode, status = 401): Error & { status: number; reasonCode: CallbackErrorCode } {
  return Object.assign(new Error(reasonCode), { status, reasonCode });
}

function readRootOrigin(value: string, name: string): string {
  if (!value) throw new Error(`${name} 必须配置`);
  let url: URL;
  try { url = new URL(value); }
  catch { throw new Error(`${name} 必须是合法的 URL`); }
  const isLoopback = ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
  if (
    url.origin !== value ||
    url.username ||
    url.password ||
    url.search ||
    url.hash ||
    url.pathname !== "/" ||
    (isLoopback
      ? process.env.NODE_ENV === "production" || (url.protocol !== "https:" && url.protocol !== "http:")
      : url.protocol !== "https:")
  ) {
    throw new Error(`${name} 必须是 HTTPS 根地址；仅非生产本机调试允许 loopback HTTP`);
  }
  return value;
}

export function createCloudIdentity(
  store: CloudDatabase["identityStore"],
  database: CloudDatabase,
  options: { cloudOrigin: string; ssoOrigin?: string; gatewayOrigin?: string; workbenchClientSecret?: string } = {
    cloudOrigin: process.env.CODA_CLOUD_ORIGIN ?? "",
    ssoOrigin: process.env.CODA_SSO_ORIGIN,
    gatewayOrigin: process.env.CODA_GATEWAY_ORIGIN,
    workbenchClientSecret: process.env.CODA_WORKBENCH_CLIENT_SECRET,
  },
) {
  const cloudOrigin = options.cloudOrigin.trim();
  const ssoOrigin = readRootOrigin((options.ssoOrigin ?? process.env.CODA_SSO_ORIGIN)?.trim() ?? "", "CODA_SSO_ORIGIN");
  // 网关可部署在独立域名；未配置时与 SSO 同源。
  const gatewayValue = (options.gatewayOrigin ?? process.env.CODA_GATEWAY_ORIGIN)?.trim();
  const gatewayOrigin = gatewayValue ? readRootOrigin(gatewayValue, "CODA_GATEWAY_ORIGIN") : ssoOrigin;
  const clientSecret = options.workbenchClientSecret ?? process.env.CODA_WORKBENCH_CLIENT_SECRET ?? "";
  if (clientSecret.length < 16 || clientSecret !== clientSecret.trim()) {
    throw new Error("工作台必须配置长度至少 16 位且无首尾空白的 CODA_WORKBENCH_CLIENT_SECRET");
  }

  const fetchRequest = createSafeOutboundFetch([ssoOrigin], maxSsoResponseBytes, { timeoutMs: 15000 });
  const gatewayFetchRequest = createSafeOutboundFetch([gatewayOrigin], maxSsoEntitlementBytes, { timeoutMs: 20000 });
  const oidcIssuer = `${ssoOrigin}/oidc`;
  const redirectUri = `${cloudOrigin}/api/cloud/auth/callback`;
  const oidcClient = createOidcClient({
    issuer: oidcIssuer,
    clientId: "codaWorkbench",
    clientSecret,
    redirectUri,
    fetchRequest,
  });

  let cachedJwks: { keys: OidcPublicJwk[]; expiresAt: number } | undefined;
  let pendingJwks: Promise<OidcPublicJwk[]> | undefined;
  const checks = new Map<string, Promise<IdentitySession>>();
  const gatewayTokens = new Map<string, { token: string; expiresAt: number }>();
  const flowLocks = new Set<string>();

  async function loadJwks(force = false): Promise<OidcPublicJwk[]> {
    if (!force && cachedJwks && cachedJwks.expiresAt > Date.now()) return cachedJwks.keys;
    if (pendingJwks) return pendingJwks;
    const fetching = oidcClient.jwks().then(res => {
      cachedJwks = { keys: res.keys, expiresAt: Date.now() + 60000 };
      return res.keys;
    }).finally(() => {
      if (pendingJwks === fetching) pendingJwks = undefined;
    });
    pendingJwks = fetching;
    return fetching;
  }

  const jwksForcedRefreshCooldownMs = 30_000;
  let lastForcedJwksAt = 0;

  // 只有令牌 kid 不在缓存中、且距上次强制刷新超过冷却时间时才重新拉取，防止无效令牌放大对 SSO 的请求。
  async function keysForToken(token: string): Promise<OidcPublicJwk[]> {
    const keys = await loadJwks(false);
    const kid = readJwtKid(token);
    if (!kid || keys.some(key => key.kid === kid) || Date.now() - lastForcedJwksAt < jwksForcedRefreshCooldownMs) return keys;
    lastForcedJwksAt = Date.now();
    return loadJwks(true);
  }

  async function verifyWorkbenchJwt(token: string, audience: "codaWorkbench" | "codaGateway" = "codaWorkbench") {
    return verifyEs256Jwt({ token, keys: await keysForToken(token), issuer: oidcIssuer, audience, expectedTyp: "at+jwt" });
  }

  async function verifyWorkbenchIdToken(token: string, expectedNonce: string) {
    return verifyEs256Jwt({ token, keys: await keysForToken(token), issuer: oidcIssuer, audience: "codaWorkbench", expectedTyp: "JWT", expectedNonce });
  }

  function sessionTenant(session: Pick<IdentitySession, "profile">): TenantId {
    if (session.profile.issuer !== oidcIssuer) {
      throw Object.assign(new Error("登录身份签发方无效，请重新登录"), { status: 401 });
    }
    const parsed = tenantSchema.safeParse(session.profile.tenant);
    if (!parsed.success) {
      throw Object.assign(new Error("登录租户信息缺失，请重新登录"), { status: 401 });
    }
    return parsed.data;
  }

  async function beginLogin(loginNonce: string, tenantHint?: TenantId, prompt?: "select_account" | "login") {
    if (!nonceFormatRegex.test(loginNonce)) {
      throw Object.assign(new Error("登录防伪随机数无效"), { status: 400 });
    }
    const pkce = createPkcePair();
    const state = createOidcRandom();
    const nonce = createOidcRandom();
    const flowId = sha256Hex(`oidcFlow:${state}`);
    const expiresAt = Date.now() + 10 * 60 * 1000;
    await store.saveChallenge({
      id: flowId,
      issuer: oidcIssuer,
      challenge: {
        token: JSON.stringify({
          stage: "init",
          state,
          nonce,
          codeVerifier: pkce.verifier,
          loginNonceHash: sha256Hex(`loginNonce:${loginNonce}`),
        }),
        expiresAt,
        methods: [],
      },
      attempts: 0,
    });
    const authorizeUrl = oidcClient.buildAuthorizeUrl({
      state,
      nonce,
      codeChallenge: pkce.challenge,
      scope: "openid profile email offline_access coda.workbench coda.gateway",
      tenantHint,
      audience: "codaWorkbench",
      ...(prompt ? { prompt } : {}),
    });
    return { authorizeUrl };
  }

  async function completeCallback(query: {
    code?: string;
    state?: string;
    iss?: string;
    error?: string;
    error_description?: string;
  }): Promise<{ commitTicket: string }> {
    if (!query.state || !nonceFormatRegex.test(query.state)) {
      throw callbackFailure("invalid_callback", 400);
    }
    if (!query.iss || query.iss !== oidcIssuer) {
      throw callbackFailure("invalid_callback", 400);
    }
    const hasCode = Boolean(query.code);
    const hasError = Boolean(query.error);
    if ((hasCode && hasError) || (!hasCode && !hasError)) {
      throw callbackFailure("invalid_callback", 400);
    }
    const flowId = sha256Hex(`oidcFlow:${query.state}`);
    if (flowLocks.has(flowId)) throw callbackFailure("invalid_callback", 409);
    flowLocks.add(flowId);
    try {
      const flow = await store.getChallenge(flowId);
      if (!flow || flow.issuer !== oidcIssuer || flow.challenge.expiresAt <= Date.now()) {
        if (flow) await store.deleteChallenge(flowId);
        throw callbackFailure("expired", 401);
      }
      let saved: { stage: string; state: string; nonce: string; codeVerifier: string; loginNonceHash: string };
      try {
        saved = JSON.parse(flow.challenge.token) as typeof saved;
      } catch {
        await store.deleteChallenge(flowId);
        throw callbackFailure("expired", 401);
      }
      if (saved.stage !== "init" || !sameString(query.state, saved.state)) {
        throw callbackFailure("invalid_callback", 401);
      }
      await store.deleteChallenge(flowId);
      if (query.error) {
        throw callbackFailure("access_denied", 401);
      }

      let tokenRes;
      try {
        tokenRes = await oidcClient.exchangeCode({
          code: query.code!,
          codeVerifier: saved.codeVerifier,
          audience: "codaWorkbench",
        });
      } catch (err) {
        const status = (err as { status?: number })?.status ?? 500;
        throw callbackFailure(status >= 500 ? "upstream_error" : "access_denied", status);
      }
      if (!tokenRes.id_token) {
        throw callbackFailure("upstream_error", 502);
      }
      let idClaims;
      let accessClaims;
      try {
        idClaims = await verifyWorkbenchIdToken(tokenRes.id_token, saved.nonce);
        accessClaims = await verifyWorkbenchJwt(tokenRes.access_token);
      } catch {
        throw callbackFailure("access_denied", 401);
      }
      if (
        !uuidRegex.test(idClaims.sub) ||
        idClaims.sub !== accessClaims.sub ||
        !idClaims.sid ||
        idClaims.sid !== accessClaims.sid ||
        idClaims.tenant !== accessClaims.tenant ||
        idClaims.azp !== "codaWorkbench" ||
        accessClaims.azp !== "codaWorkbench" ||
        !accessClaims.scope.split(" ").includes("coda.workbench")
      ) {
        throw callbackFailure("access_denied", 401);
      }

      const sessionExpiresAt = Date.now() + 7 * 24 * 3600 * 1000;
      const username = idClaims.preferred_username?.trim() || idClaims.email?.trim() || idClaims.sub;
      const displayName = idClaims.name?.trim() || username;
      const stagedSession: Omit<IdentitySession, "id"> = {
        userId: idClaims.sub,
        profile: {
          issuer: oidcIssuer,
          subject: idClaims.sub,
          username,
          displayName,
          tenant: idClaims.tenant,
        },
        credentials: {
          accessToken: tokenRes.access_token,
          expiresAt: Date.now() + tokenRes.expires_in * 1000,
          refreshToken: tokenRes.refresh_token,
          refreshExpiresAt: sessionExpiresAt,
          sessionId: idClaims.sid,
        },
        expiresAt: sessionExpiresAt,
      };

      const commitTicket = createOidcRandom();
      const ticketId = sha256Hex(`oidcCommit:${commitTicket}`);
      await store.saveChallenge({
        id: ticketId,
        issuer: oidcIssuer,
        challenge: {
          token: JSON.stringify({
            stage: "ready",
            loginNonceHash: saved.loginNonceHash,
            stagedSession,
          }),
          expiresAt: Date.now() + 60 * 1000,
          methods: [],
        },
        attempts: 0,
      });
      return { commitTicket };
    } finally {
      flowLocks.delete(flowId);
    }
  }

  async function commitCallback(commitTicket: string, loginNonce: string) {
    if (!nonceFormatRegex.test(commitTicket) || !nonceFormatRegex.test(loginNonce)) {
      throw Object.assign(new Error("登录确认凭据无效"), { status: 400 });
    }
    const ticketId = sha256Hex(`oidcCommit:${commitTicket}`);
    if (flowLocks.has(ticketId)) throw Object.assign(new Error("登录正在确认"), { status: 409 });
    flowLocks.add(ticketId);
    try {
      const record = await store.getChallenge(ticketId);
      if (!record || record.issuer !== oidcIssuer || record.challenge.expiresAt <= Date.now()) {
        if (record) await store.deleteChallenge(ticketId);
        throw Object.assign(new Error("登录确认已过期，请重新登录"), { status: 401 });
      }
      let parsed: { stage: string; loginNonceHash: string; stagedSession: Omit<IdentitySession, "id"> };
      try {
        parsed = JSON.parse(record.challenge.token) as typeof parsed;
      } catch {
        await store.deleteChallenge(ticketId);
        throw Object.assign(new Error("登录确认记录无效"), { status: 401 });
      }
      const expectedHash = sha256Hex(`loginNonce:${loginNonce}`);
      if (parsed.stage !== "ready" || !sameString(expectedHash, parsed.loginNonceHash)) {
        throw Object.assign(new Error("登录请求与当前页面不匹配，请重新登录"), { status: 401 });
      }
      await store.deleteChallenge(ticketId);
      const token = createOidcRandom();
      const id = identityTokenHash(token);
      const session: IdentitySession = { id, ...parsed.stagedSession };
      if (!(await store.saveSession(session, true))) {
        throw new Error("工作台登录会话保存失败");
      }
      return {
        kind: "authenticated" as const,
        token,
        expiresAt: session.expiresAt,
        user: {
          id: session.userId,
          username: session.profile.username,
          displayName: session.profile.displayName,
        },
      };
    } finally {
      flowLocks.delete(ticketId);
    }
  }

  async function refreshStoredSessionUnlocked(id: string): Promise<IdentitySession> {
    const session = await store.getSession(id);
    if (!session || session.expiresAt <= Date.now() || !uuidRegex.test(session.userId) || !session.credentials.sessionId) {
      await store.deleteSession(id);
      throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
    }
    const expectedTenant = sessionTenant(session);
    if (session.credentials.expiresAt <= Date.now() + 60000) {
      if (!session.credentials.refreshToken) {
        await store.deleteSession(id);
        throw Object.assign(new Error("登录已过期，请重新登录"), { status: 401 });
      }
      let refreshed;
      try {
        refreshed = await oidcClient.refreshToken({
          refreshToken: session.credentials.refreshToken,
          audience: "codaWorkbench",
        });
      } catch (error) {
        const oauthError = (error as { oauthError?: unknown })?.oauthError;
        if ((error as { status?: number })?.status === 401 || oauthError === "invalid_target") {
          gatewayTokens.delete(id);
          await store.deleteSession(id);
        }
        if (oauthError === "invalid_target") {
          throw Object.assign(new Error("登录权限已更新，请重新登录"), { status: 401, code: "invalid_target" });
        }
        throw error;
      }
      const nextRefreshToken = refreshed.refresh_token ?? session.credentials.refreshToken;
      if (refreshed.refresh_token && refreshed.refresh_token !== session.credentials.refreshToken) {
        session.credentials = {
          ...session.credentials,
          refreshToken: refreshed.refresh_token,
        };
        if (!(await store.saveSession(session, false))) {
          throw Object.assign(new Error("登录已退出"), { status: 401 });
        }
      }
      const claims = await verifyWorkbenchJwt(refreshed.access_token);
      if (
        claims.sub !== session.userId ||
        claims.sid !== session.credentials.sessionId ||
        claims.tenant !== expectedTenant ||
        claims.azp !== "codaWorkbench" ||
        !claims.scope.split(" ").includes("coda.workbench")
      ) {
        await store.deleteSession(id);
        throw Object.assign(new Error("登录身份不一致，请重新登录"), { status: 401 });
      }
      session.credentials = {
        accessToken: refreshed.access_token,
        expiresAt: Date.now() + refreshed.expires_in * 1000,
        refreshToken: nextRefreshToken,
        refreshExpiresAt: session.credentials.refreshExpiresAt,
        sessionId: claims.sid,
      };
      if (!(await store.saveSession(session, false))) {
        throw Object.assign(new Error("登录已退出"), { status: 401 });
      }
    }
    const claims = await verifyWorkbenchJwt(session.credentials.accessToken);
    if (
      claims.sub !== session.userId ||
      claims.sid !== session.credentials.sessionId ||
      claims.tenant !== expectedTenant ||
      claims.azp !== "codaWorkbench" ||
      !claims.scope.split(" ").includes("coda.workbench")
    ) {
      await store.deleteSession(id);
      throw Object.assign(new Error("登录凭据无效，请重新登录"), { status: 401 });
    }
    return session;
  }

  async function refreshStoredSession(id: string): Promise<IdentitySession> {
    if (!/^[a-f0-9]{64}$/.test(id)) throw Object.assign(new Error("登录已失效"), { status: 401 });
    const pending = checks.get(id);
    if (pending) return pending;
    const checking = serializeSession(id, () => refreshStoredSessionUnlocked(id));
    checks.set(id, checking);
    try {
      return await checking;
    } finally {
      if (checks.get(id) === checking) checks.delete(id);
    }
  }

  async function verifyIntrospectedSession(id: string, session: IdentitySession): Promise<void> {
    let expectedTenant: TenantId;
    try {
      expectedTenant = sessionTenant(session);
    } catch (error) {
      await store.deleteSession(id);
      throw error;
    }
    const intro = await oidcClient.introspect(session.credentials.accessToken);
    if (
      !intro.active ||
      intro.sub !== session.userId ||
      intro.sid !== session.credentials.sessionId ||
      intro.aud !== "codaWorkbench" ||
      intro.client_id !== "codaWorkbench" ||
      intro.tenant !== expectedTenant ||
      !intro.scope?.split(" ").includes("coda.workbench")
    ) {
      await store.deleteSession(id);
      throw Object.assign(new Error("登录会话已失效，请重新登录"), { status: 401 });
    }
  }

  async function authenticateStoredSession(id: string, authOptions: { requireIntrospect?: boolean } = {}): Promise<IdentitySession> {
    const session = await refreshStoredSession(id);
    if (authOptions.requireIntrospect) {
      await verifyIntrospectedSession(id, session);
    }
    return session;
  }

  function authenticate(token: string, authOptions: { requireIntrospect?: boolean } = {}) {
    return authenticateStoredSession(identityTokenHash(token), authOptions);
  }

  async function gatewayAccessToken(sessionId: string): Promise<string> {
    if (!/^[a-f0-9]{64}$/.test(sessionId)) throw Object.assign(new Error("登录已失效"), { status: 401 });
    return serializeSession(sessionId, async () => {
      const session = await refreshStoredSessionUnlocked(sessionId);
      await verifyIntrospectedSession(sessionId, session);
      const cached = gatewayTokens.get(sessionId);
      if (cached && cached.expiresAt > Date.now() + 60000) {
        return cached.token;
      }
      if (!session.credentials.refreshToken) {
        throw Object.assign(new Error("工作台会话缺少刷新令牌，请重新登录"), { status: 401 });
      }
      let refreshed;
      try {
        refreshed = await oidcClient.refreshToken({
          refreshToken: session.credentials.refreshToken,
          audience: "codaGateway",
        });
      } catch (error) {
        const oauthError = (error as { oauthError?: string })?.oauthError;
        const status = (error as { status?: number })?.status;
        if (oauthError === "invalid_target") {
          gatewayTokens.delete(sessionId);
          await store.deleteSession(sessionId);
          throw Object.assign(new Error("登录权限已更新，请重新登录"), { status: 401, code: "invalid_target" });
        }
        if (status === 401) {
          gatewayTokens.delete(sessionId);
          await store.deleteSession(sessionId);
        }
        throw error;
      }
      session.credentials = {
        ...session.credentials,
        refreshToken: refreshed.refresh_token ?? session.credentials.refreshToken,
      };
      if (!(await store.saveSession(session, false))) {
        throw Object.assign(new Error("工作台会话已失效"), { status: 401 });
      }
      const claims = await verifyWorkbenchJwt(refreshed.access_token, "codaGateway");
      const expectedTenant = sessionTenant(session);
      if (
        claims.sub !== session.userId ||
        claims.sid !== session.credentials.sessionId ||
        claims.tenant !== expectedTenant ||
        claims.azp !== "codaWorkbench" ||
        !claims.scope.split(" ").includes("coda.gateway")
      ) {
        await store.deleteSession(sessionId);
        throw Object.assign(new Error("网关访问令牌声明不匹配"), { status: 401 });
      }
      const expiresAt = Date.now() + refreshed.expires_in * 1000;
      gatewayTokens.set(sessionId, { token: refreshed.access_token, expiresAt });
      return refreshed.access_token;
    });
  }

  async function authenticateBearer(accessToken: string, authOptions: { requireIntrospect?: boolean } = {}): Promise<IdentitySession & { isDevice: true; deviceToken: string }> {
    const claims = await verifyWorkbenchJwt(accessToken);
    if (!uuidRegex.test(claims.sub) || !claims.sid) {
      throw Object.assign(new Error("访问令牌主体无效"), { status: 401 });
    }
    if (claims.azp !== "codaDesktop") {
      throw Object.assign(new Error("Bearer 路径仅限桌面设备客户端使用"), { status: 403 });
    }
    if (!claims.scope.split(" ").includes("coda.workbench")) {
      throw Object.assign(new Error("访问令牌缺少工作台权限"), { status: 403 });
    }
    let username = claims.sub;
    let displayName = claims.sub;
    if (authOptions.requireIntrospect) {
      const intro = await oidcClient.introspect(accessToken);
      if (
        !intro.active ||
        intro.sub !== claims.sub ||
        intro.sid !== claims.sid ||
        intro.aud !== "codaWorkbench" ||
        intro.client_id !== "codaDesktop" ||
        intro.tenant !== claims.tenant ||
        !intro.scope?.split(" ").includes("coda.workbench")
      ) {
        throw Object.assign(new Error("客户端登录凭据已失效"), { status: 401 });
      }
      if (intro.username) username = intro.username;
      if (intro.displayName) displayName = intro.displayName;
    }
    database.upsertShadowUser(claims.sub);
    return {
      id: claims.sid,
      userId: claims.sub,
      profile: { issuer: oidcIssuer, subject: claims.sub, username, displayName, tenant: claims.tenant },
      credentials: { accessToken, expiresAt: claims.exp * 1000, sessionId: claims.sid },
      expiresAt: claims.exp * 1000,
      isDevice: true,
      deviceToken: claims.sid,
    };
  }

  async function logout(token: string) {
    const id = identityTokenHash(token);
    gatewayTokens.delete(id);
    const session = await store.getSession(id);
    await store.deleteSession(id);
    if (!session?.credentials.refreshToken) {
      return { upstreamSignedOut: true, relayTokensRevoked: true };
    }
    try {
      await oidcClient.revoke(session.credentials.refreshToken);
      return { upstreamSignedOut: true, relayTokensRevoked: true };
    } catch {
      return { upstreamSignedOut: false, relayTokensRevoked: true };
    }
  }

  async function sessionUser(token: string) {
    const session = await store.getSession(identityTokenHash(token));
    return session?.userId;
  }

  async function storedSession(token: string) {
    return store.getSession(identityTokenHash(token));
  }

  function assertDeviceAccess(data: { sessionId: string; channel?: ProjectChannel; deviceId?: string }) {
    if (data.channel !== "device") return;
    if (!data.deviceId) {
      throw Object.assign(new Error("旧设备任务缺少授权关联，已停止执行"), { status: 409, taskAccessRevoked: true });
    }
  }

  async function entitlement(session: IdentitySession): Promise<SiteEntitlement> {
    const current = session.credentials.refreshToken
      ? await authenticateStoredSession(session.id)
      : session;
    const tenant = sessionTenant(current);
    let response: Response | undefined;
    let text = "";
    for (let attempt = 0; attempt < 2; attempt++) {
      const gatewayToken = await gatewayAccessToken(current.id);
      response = await gatewayFetchRequest(`${gatewayOrigin}/v1/models`, {
        method: "GET",
        headers: {
          Authorization: `Bearer ${gatewayToken}`,
          Accept: "application/json",
        },
        redirect: "error",
      }).catch(() => {
        throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
      });
      text = await readResponseTextLimited(response, maxSsoEntitlementBytes);
      if (response.status !== 401) break;
      const { code: errCode } = extractGatewayErrorDetail(text);
      if (errCode === "session_revoked") {
        gatewayTokens.delete(current.id);
        await store.deleteSession(current.id);
        throw Object.assign(new Error("登录会话已失效，请重新登录"), { status: 401, code: "session_revoked" });
      }
      if (errCode === "site_session_expired") {
        throw Object.assign(new Error("合作站点登录状态已失效，请重新用该站点登录"), { status: 401, code: "site_session_expired" });
      }
      if (errCode === "missing_api_key" || errCode === "invalid_api_key") {
        gatewayTokens.delete(current.id);
        if (attempt === 0) continue;
        throw Object.assign(new Error("登录凭证已过期，请重新登录"), { status: 401, code: errCode });
      }
      throw Object.assign(new Error("登录凭证校验失败，请重新登录"), { status: 401, ...(errCode ? { code: errCode } : {}) });
    }
    if (!response || !response.ok) {
      const status = response?.status ?? 503;
      const { code: errCode, message: errMessage } = extractGatewayErrorDetail(text);
      const retryAfterSeconds = response ? parseRetryAfterSeconds(response.headers) : undefined;
      const mappedMessage = mapGatewayErrorMessage(status, errCode, errMessage, retryAfterSeconds);
      if (errCode === "site_insufficient_quota") {
        throw Object.assign(new Error(mappedMessage!), { status: 402, code: "site_insufficient_quota" });
      }
      if (status === 402 || errCode === "insufficient_points") {
        throw Object.assign(new Error(mappedMessage ?? "积分不足，请充值后再试"), { status: 402, code: "insufficient_points" });
      }
      if (status === 403 && errCode === "user_disabled") {
        throw Object.assign(new Error(mappedMessage ?? "账号已停用"), { status: 403, code: "user_disabled" });
      }
      if (errCode === "upstream_invalid_request") {
        throw Object.assign(new Error(mappedMessage ?? "请求内容被模型上游拒绝，请稍后再试"), { status: status >= 400 && status < 500 ? status : 400, code: errCode });
      }
      if (status === 429) {
        throw Object.assign(new Error(mappedMessage ?? "请求过于频繁，请稍后再试"), {
          status: 429,
          ...(errCode ? { code: errCode } : {}),
          ...(retryAfterSeconds ? { retryAfterSeconds } : {}),
        });
      }
      if (status === 502 && errCode === "upstream_error") {
        throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, code: "upstream_error" });
      }
      if (status >= 500) {
        throw Object.assign(new Error(mappedMessage ?? "服务暂时不可用，请稍后再试"), { status: 503, ...(errCode ? { code: errCode } : {}) });
      }
      throw Object.assign(new Error(mappedMessage ?? errMessage ?? "获取模型列表失败"), { status: status === 401 ? 401 : 502, ...(errCode ? { code: errCode } : {}) });
    }
    let parsed: z.infer<typeof rawGatewayModelsSchema>;
    try {
      parsed = rawGatewayModelsSchema.parse(JSON.parse(text));
    } catch {
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502 });
    }
    const rawModelIds: string[] = [];
    const rawModelMetadata: Record<string, SiteModelMetadata> = {};
    for (const item of parsed.data) {
      const id = item.id.trim();
      if (!id || rawModelMetadata[id]) continue;
      if (item.coda) {
        const mediaType = item.coda.mediaType?.trim() || "text";
        // ACT: Rust 网关 MVP 仅开放文本模型，过滤暂不可用的媒体与向量条目。
        if (mediaType !== "text" || isEmbeddingModelId(id)) continue;
        const upstreamModelId = item.coda.upstreamModelId?.trim() || undefined;
        const modelSpec = synthesizeCatalogSpec(id, mediaType, item.coda.spec, upstreamModelId);
        if (!modelSpec) continue;
        const supportedProtocols = [...new Set(
          (item.coda.supportedEndpoints ?? [])
            .map(mapTextEndpoint)
            .filter((value): value is TextWireProtocol => value !== undefined),
        )];
        const preferredProtocol = item.coda.preferredEndpoint ? mapTextEndpoint(item.coda.preferredEndpoint) : undefined;
        const pricing = projectCodaPricing(item.coda.pricing, item.coda.groupRatio);
        const group = item.coda.group?.trim() || undefined;
        const groupLabel = item.coda.groupLabel?.trim() || undefined;
        const displayGroup = groupLabel ?? group;
        const vendor = item.coda.vendor?.trim() || undefined;
        rawModelIds.push(id);
        rawModelMetadata[id] = {
          ...(groupLabel ? { category: groupLabel } : {}),
          ...(group ? { group } : {}),
          ...(displayGroup ? { groups: [displayGroup] } : {}),
          ...(vendor ? { vendor } : {}),
          ...(upstreamModelId ? { upstreamModelId } : {}),
          ...(item.coda.isPrimary !== undefined ? { isPrimary: item.coda.isPrimary } : {}),
          ...(item.coda.endpointConstrained !== undefined ? { endpointConstrained: item.coda.endpointConstrained } : {}),
          ...(pricing ? { pricing } : {}),
          ...(supportedProtocols.length ? { supportedProtocols } : {}),
          ...(preferredProtocol ? { preferredProtocol } : {}),
          modelSpec,
        };
      } else {
        if (isEmbeddingModelId(id)) continue;
        const rawSpec = item.modelSpec ?? item.metadata?.modelSpec;
        const validated = modelCatalogEntrySchema.safeParse(rawSpec);
        if (!validated.success || validated.data.id !== id || validated.data.type !== "text") continue;
        rawModelIds.push(id);
        rawModelMetadata[id] = { ...(item.metadata as SiteModelMetadata | undefined), modelSpec: validated.data };
      }
    }
    const modelIds = dedupAndSortGatewayModels(rawModelIds, rawModelMetadata);
    const modelMetadata: Record<string, SiteModelMetadata> = {};
    for (const id of modelIds) {
      if (rawModelMetadata[id]) modelMetadata[id] = rawModelMetadata[id]!;
    }
    return {
      status: "active",
      plan: { code: tenant, name: tenantLabels[tenant] },
      modelIds,
      modelMetadata,
      quota: null,
      manageUrl: tenant === "coda" ? ssoOrigin : "",
      rechargeUrl: "",
    };
  }

  const sessionQueues = new Map<string, Promise<unknown>>();

  function serializeSession<T>(sessionId: string, run: () => Promise<T>) {
    const previous = sessionQueues.get(sessionId) ?? Promise.resolve();
    const result = previous.then(run, run);
    const settled = result.catch(() => {});
    sessionQueues.set(sessionId, settled);
    void settled.then(() => { if (sessionQueues.get(sessionId) === settled) sessionQueues.delete(sessionId); });
    return result;
  }

  return {
    ssoOrigin,
    gatewayOrigin,
    oidcIssuer,
    fetchRequest,
    sessionTenant,
    beginLogin,
    completeCallback,
    commitCallback,
    authenticate,
    authenticateStoredSession,
    authenticateBearer,
    gatewayAccessToken,
    sessionUser,
    storedSession,
    logout,
    entitlement,
    assertDeviceAccess,
    id: "oidc" as const,
  };
}

export type CloudIdentity = ReturnType<typeof createCloudIdentity>;
