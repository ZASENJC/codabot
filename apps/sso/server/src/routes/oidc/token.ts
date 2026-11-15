import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { OidcError, parseClientBasicAuth } from "@/utils/sso/oidc";

const bodySchema = z.strictObject({
  grant_type: z.enum(["authorization_code", "refresh_token"]),
  client_id: z.string().min(1).max(128).optional(),
  code: z.string().min(1).max(256).optional(),
  redirect_uri: z.string().min(1).max(2048).optional(),
  code_verifier: z.string().min(43).max(128).optional(),
  refresh_token: z.string().min(1).max(256).optional(),
  scope: z.string().min(1).max(512).optional(),
  audience: z.string().min(1).max(128).optional(),
});

export default Router().post("/", async (req, res) => {
  const runtime = u.sso.runtime(req);
  const { oidc } = runtime;
  const rawBody = (req.body ?? {}) as Record<string, unknown>;
  if (rawBody.client_secret !== undefined) {
    throw new OidcError("invalid_request", "机密客户端仅支持 client_secret_basic 认证");
  }
  const parsed = bodySchema.safeParse(rawBody);
  if (!parsed.success) {
    const grantType = rawBody.grant_type;
    if (typeof grantType === "string" && !["authorization_code", "refresh_token"].includes(grantType)) {
      throw new OidcError("unsupported_grant_type", "仅支持 authorization_code 与 refresh_token");
    }
    throw new OidcError("invalid_request", "令牌请求参数无效");
  }
  const body = parsed.data;
  const basic = parseClientBasicAuth(req);
  if (basic && body.client_id && basic.clientId !== body.client_id) {
    throw new OidcError("invalid_client", "client_id 不一致", 401, "Basic");
  }
  const clientId = basic?.clientId ?? body.client_id ?? "";
  if (!clientId) throw new OidcError("invalid_client", "缺少 client_id", 401, "Basic");
  let client: Awaited<ReturnType<typeof oidc.authenticateClient>>;
  try {
    client = await oidc.authenticateClient(clientId, basic?.clientSecret);
    runtime.limitOidcClient(client, "/token");
  } catch (err) {
    if (body.grant_type === "refresh_token" && !(err instanceof OidcError) && err && typeof err === "object") {
      Object.assign(err, { refreshUnconsumed: true as const });
    }
    throw err;
  }

  if (body.grant_type === "authorization_code") {
    if (!body.code || !body.redirect_uri || !body.code_verifier) {
      throw new OidcError("invalid_request", "缺少授权码交换参数");
    }
    res.json(await oidc.exchangeAuthorizationCode({
      client,
      code: body.code,
      redirectUri: body.redirect_uri,
      codeVerifier: body.code_verifier,
    }));
    return;
  }

  if (!body.refresh_token) throw new OidcError("invalid_request", "缺少 refresh_token");
  res.json(await oidc.rotateRefreshToken({
    client,
    refreshToken: body.refresh_token,
    scope: body.scope,
    audience: body.audience,
  }));
});
