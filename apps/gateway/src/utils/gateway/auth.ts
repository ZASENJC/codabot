import type { Request } from "express";
import type { OidcAccessTokenClaims } from "@coda/identity/oidc";
import { assertHttpsOrLoopbackOrigin, normalizeClientIp } from "@coda/server-kit/net";
import type { GatewayContext } from "./context";
import { declaredEndpointsOf, parseSiteGroupHeaders } from "@coda/identity/endpoints";
import { credentialSourcesFor, type ErrorFormat } from "./protocols/registry";

// 客户端按自身协议放置 Coda 访问令牌：Bearer 通用；Anthropic 入口另认 x-api-key，Gemini 入口另认 x-goog-api-key 与 ?key=。
// 值的校验逻辑相同；?key= 只在这里读取，网关日志与派发路径都不带原始查询串。
function readAccessToken(req: Request): string | undefined {
  const bearer = /^Bearer\s+(.+)$/i.exec(req.get("authorization") ?? "")?.[1]?.trim();
  if (bearer) return bearer;
  const sources = credentialSourcesFor(req);
  const header = (name: string) => req.get(name)?.trim() || undefined;
  if (sources.includes("x-api-key") && header("x-api-key")) return header("x-api-key");
  if (sources.includes("x-goog-api-key") && header("x-goog-api-key")) return header("x-goog-api-key");
  const queryKey = new URL(req.originalUrl || req.url, "http://gateway.invalid").searchParams.getAll("key");
  if (sources.includes("query-key") && queryKey.length === 1 && queryKey[0]?.trim()) return queryKey[0].trim();
  return undefined;
}

// 鉴权与权益：访问令牌实时核验、站点访问授权与模型列表。
export function createAuth(ctx: GatewayContext) {
  const { identity, oidc, rateLimit, globalDownloadOrigins } = ctx;

  async function authenticateRequest(req: Request): Promise<OidcAccessTokenClaims> {
    const known = req.res?.locals.gatewayClaims as OidcAccessTokenClaims | undefined;
    if (known) return known;
    const ip = normalizeClientIp(req.ip);
    rateLimit.beforeAuth(ip);
    const token = readAccessToken(req);
    if (!token) {
      rateLimit.authFailed(ip);
      throw Object.assign(new Error("缺少访问令牌"), { status: 401, code: "invalid_api_key" });
    }
    let claims: OidcAccessTokenClaims;
    try {
      // 先完成 ES256 签名与声明校验以确认 sub，执行单用户限流后再查库实时核验，避免超额请求消耗数据库查询。
      claims = await oidc.verifyAccessToken(token, "codaGateway", { requireScope: "coda.gateway", liveCheck: false });
    } catch (error) {
      const status = (error as { status?: number })?.status;
      if (status === 401 || status === 403) rateLimit.authFailed(ip);
      throw error;
    }
    rateLimit.authenticated(claims.sub);
    try {
      claims = await oidc.verifyAccessToken(token, "codaGateway", { requireScope: "coda.gateway", liveCheck: true });
    } catch (error) {
      const status = (error as { status?: number })?.status;
      if (status === 401 || status === 403) rateLimit.authFailed(ip);
      throw error;
    }
    if (req.res) req.res.locals.gatewayClaims = claims;
    return claims;
  }

  async function resolveSiteTarget(claims: OidcAccessTokenClaims, modelId: string) {
    let session: Awaited<ReturnType<typeof identity.authorizeSiteAccess>>["session"];
    let ent: Awaited<ReturnType<typeof identity.authorizeSiteAccess>>["entitlement"];
    let policyRevisions: Map<string, string> | undefined;
    let groupHeaders: Awaited<ReturnType<typeof identity.authorizeSiteAccess>>["groupHeaders"];
    try {
      ({ session, entitlement: ent, policyRevisions, groupHeaders } = await identity.authorizeSiteAccess(claims));
    } catch (error) {
      const status = (error as { status?: number })?.status ?? 500;
      if (status === 401) {
        throw Object.assign(new Error("登录会话已失效"), { status: 401, code: "invalid_api_key", upstreamNotAccepted: true });
      }
      throw error;
    }
    if (!ent.modelIds.includes(modelId)) {
      throw Object.assign(new Error("当前账号无权调用该模型"), { status: 403, code: "model_not_entitled", upstreamNotAccepted: true });
    }
    const originUrl = assertHttpsOrLoopbackOrigin(session.profile.issuer, "站点 Origin");
    const modelMetadata = ent.modelMetadata?.[modelId];
    // 分组条目按实时权益里登记的真实模型与分组路由，不解析条目 ID，也不接受客户端另传分组。
    const upstreamModelId = modelMetadata?.upstreamModelId?.trim() || modelId;
    if (upstreamModelId !== modelId && !modelMetadata?.group?.trim()) {
      throw Object.assign(new Error("当前账号无权调用该模型"), { status: 403, code: "model_not_entitled", upstreamNotAccepted: true });
    }
    // 跳转登录站点以系统 accessToken 按条目所属分组在站点 /api/token 查找或创建 sk- 令牌；密码登录站点以登录令牌中继。
    const apiKey = identity.resolveSiteApiKey
      ? await identity.resolveSiteApiKey(session, {
          modelId: upstreamModelId,
          group: modelMetadata?.group ?? ent.plan.code,
        })
      : (session.credentials.apiKey ?? session.credentials.accessToken);
    return {
      origin: originUrl.origin,
      apiKey,
      upstreamModelId,
      downloadOrigins: globalDownloadOrigins,
      subject: session.profile.subject,
      modelMetadata,
      policyRevision: policyRevisions?.get(modelId) ?? "0:0",
      groupHeaders: parseSiteGroupHeaders(groupHeaders),
      credentials: {
        accessToken: apiKey,
        ...(session.credentials.expiresAt ? { expiresAt: session.credentials.expiresAt } : {}),
      },
    };
  }

  async function readEntitlement(claims: OidcAccessTokenClaims) {
    try {
      return claims.tenant === "coda"
        ? await identity.entitlement(await identity.authenticateAccessSession(claims))
        : (await identity.authorizeSiteAccess(claims)).entitlement;
    } catch (error) {
      const status = (error as { status?: number })?.status ?? 500;
      if (status === 401) {
        throw Object.assign(new Error("登录会话已失效"), { status: 401, code: "invalid_api_key" });
      }
      throw error;
    }
  }

  // 三种客户端的模型列表格式（设计文档 §7.1）：OpenAI 默认；Anthropic 带 anthropic-version 头时；Gemini 走 /v1beta/models。
  // 条目与 OpenAI 格式同一份权益，只换外层结构。
  async function listModels(claims: OidcAccessTokenClaims, format: ErrorFormat = "openai") {
    const ent = await readEntitlement(claims);
    const models = ent.modelIds.map(id => {
      const metadata = ent.modelMetadata?.[id];
      const modelSpec = metadata?.modelSpec;
      const specLabel = modelSpec && typeof modelSpec === "object" && typeof (modelSpec as { label?: unknown }).label === "string"
        ? (modelSpec as { label: string }).label.trim()
        : "";
      return { id, label: specLabel || id, metadata, modelSpec };
    });
    if (format === "anthropic") {
      return {
        data: models.map(model => ({ type: "model" as const, id: model.id, display_name: model.label, created_at: "1970-01-01T00:00:00Z" })),
        has_more: false,
        first_id: models[0]?.id ?? null,
        last_id: models.at(-1)?.id ?? null,
      };
    }
    if (format === "gemini") {
      return {
        models: models.map(model => {
          const declared = declaredEndpointsOf(model.metadata);
          const methods = [
            ...(declared.includes("gemini") ? ["generateContent", "streamGenerateContent", "countTokens"] : []),
            ...(declared.includes("gemini-embedding") ? ["embedContent", "batchEmbedContents"] : []),
          ];
          return {
            name: `models/${model.id}`,
            baseModelId: model.metadata?.upstreamModelId ?? model.id,
            displayName: model.label,
            ...(methods.length ? { supportedGenerationMethods: methods } : {}),
          };
        }),
      };
    }
    return {
      object: "list" as const,
      data: models.map(model => {
        const publicMetadata = model.metadata
          ? (({ endpointConstrained: _c, entryMediaType: _m, groupEndpoints: _g, ...rest }) => rest)(model.metadata)
          : undefined;
        return {
          id: model.id,
          object: "model" as const,
          created: 0,
          owned_by: claims.tenant,
          label: model.label,
          ...(model.modelSpec !== undefined ? { modelSpec: model.modelSpec } : {}),
          ...(publicMetadata !== undefined ? { metadata: publicMetadata } : {}),
        };
      }),
    };
  }

  return {
    authenticateRequest,
    resolveSiteTarget,
    readEntitlement,
    listModels,
  };
}

export type GatewayAuth = ReturnType<typeof createAuth>;
