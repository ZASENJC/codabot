import type { Request } from "express";
import type { OidcAccessTokenClaims } from "@coda/identity/oidc";
import { assertHttpsOrLoopbackOrigin, normalizeClientIp } from "@coda/server-kit/net";
import type { GatewayContext } from "./context";

// 鉴权与权益：Bearer 令牌实时核验、站点访问授权与模型列表。
export function createAuth(ctx: GatewayContext) {
  const { identity, oidc, rateLimit, globalDownloadOrigins } = ctx;

  async function authenticateRequest(req: Request): Promise<OidcAccessTokenClaims> {
    const known = req.res?.locals.gatewayClaims as OidcAccessTokenClaims | undefined;
    if (known) return known;
    const ip = normalizeClientIp(req.ip);
    rateLimit.beforeAuth(ip);
    const match = /^Bearer\s+(.+)$/i.exec(req.get("authorization") ?? "");
    if (!match?.[1]) {
      rateLimit.authFailed(ip);
      throw Object.assign(new Error("缺少 Bearer 访问令牌"), { status: 401, code: "invalid_api_key" });
    }
    const token = match[1].trim();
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
    try {
      ({ session, entitlement: ent } = await identity.authorizeSiteAccess(claims));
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
    const upstreamModelId = modelMetadata?.upstreamModelId ?? modelId;
    if (upstreamModelId !== modelId && !ent.modelIds.includes(upstreamModelId)) {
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
      credentials: {
        accessToken: apiKey,
        ...(session.credentials.expiresAt ? { expiresAt: session.credentials.expiresAt } : {}),
      },
    };
  }

  async function listModels(claims: OidcAccessTokenClaims) {
    let ent: Awaited<ReturnType<typeof identity.entitlement>>;
    try {
      ent = claims.tenant === "coda"
        ? await identity.entitlement(await identity.authenticateAccessSession(claims))
        : (await identity.authorizeSiteAccess(claims)).entitlement;
    } catch (error) {
      const status = (error as { status?: number })?.status ?? 500;
      if (status === 401) {
        throw Object.assign(new Error("登录会话已失效"), { status: 401, code: "invalid_api_key" });
      }
      throw error;
    }
    return {
      object: "list" as const,
      data: ent.modelIds.map(id => {
        const metadata = ent.modelMetadata?.[id];
        const modelSpec = metadata?.modelSpec;
        const specLabel = modelSpec && typeof modelSpec === "object" && typeof (modelSpec as { label?: unknown }).label === "string"
          ? (modelSpec as { label: string }).label.trim()
          : "";
        return {
          id,
          object: "model" as const,
          created: 0,
          owned_by: claims.tenant,
          label: specLabel || id,
          ...(modelSpec !== undefined ? { modelSpec } : {}),
          ...(metadata !== undefined ? { metadata } : {}),
        };
      }),
    };
  }

  return {
    authenticateRequest,
    resolveSiteTarget,
    listModels,
  };
}

export type GatewayAuth = ReturnType<typeof createAuth>;
