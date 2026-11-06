import { createPublicKey, verify, type KeyObject } from "node:crypto";
import { z } from "zod";
import { createSafeOutboundFetch, readResponseTextLimited } from "./oidc";
import type { FederatedLoginCallback, FederatedLoginRequest, IdentityCredentials, IdentityLoginResult, SiteModelProvider } from "./types";

// 站点自有 OIDC 身份源（XPeach SSO）跳转登录：授权码 + PKCE 换取访问令牌，再经身份源的凭据桥接取得站点系统访问令牌与 `sk-` 推理密钥。
// 站点权益、模型目录与身份核验仍走 NewAPI 适配器。
const credentialsBridgePath = "/api/v1/peachcode/credentials";
const federatedScope = "openid profile email peachcode:credentials";
// ACT: 不申请身份源刷新令牌（上游只在每次都要求同意时签发），站点凭据本身不过期；会话沿用站点会话 7 天上限，到期重新跳转登录。
const federatedSessionMs = 7 * 24 * 3600 * 1000;
const clockToleranceSeconds = 30;

const discoverySchema = z.object({
  issuer: z.string().min(1).max(512),
  authorization_endpoint: z.string().min(1).max(512),
  token_endpoint: z.string().min(1).max(512),
  jwks_uri: z.string().min(1).max(512),
  authorization_response_iss_parameter_supported: z.boolean().optional(),
});
const tokenResponseSchema = z.object({
  access_token: z.string().min(16).max(16384),
  id_token: z.string().min(1).max(16384),
  token_type: z.string().regex(/^bearer$/i),
});
const jwksSchema = z.object({ keys: z.array(z.unknown()).max(32) });
const rsaJwkSchema = z.object({
  kty: z.literal("RSA"),
  kid: z.string().min(1).max(256),
  n: z.string().min(1).max(2048),
  e: z.string().min(1).max(16),
  use: z.string().optional(),
  alg: z.string().optional(),
});
const idTokenHeaderSchema = z.object({ alg: z.literal("RS256"), kid: z.string().min(1).max(256), typ: z.string().optional() });
const idTokenClaimsSchema = z.object({
  iss: z.string(),
  sub: z.string().min(1).max(256),
  aud: z.union([z.string(), z.array(z.string()).min(1).max(8)]),
  azp: z.string().optional(),
  exp: z.number().int(),
  iat: z.number().int(),
  nonce: z.string(),
});
const bridgeSchema = z.object({
  sso: z.object({ user: z.object({ id: z.string().min(1).max(256) }) }),
  peachcode: z.object({
    userId: z.number().int().positive(),
    username: z.string().min(1).max(256),
    accessToken: z.string().regex(/^[A-Za-z0-9._~+/=-]{16,512}$/),
    apiKey: z.string().regex(/^sk-[A-Za-z0-9_-]{8,256}$/).nullish(),
  }),
});

function fail(message: string, status: number) {
  return Object.assign(new Error(message), { status });
}

function invalidIdToken() {
  return fail("站点登录结果校验失败，请重新登录", 401);
}

export function createFederatedSiteProvider({ siteProvider, issuer, clientId, clientSecret, fetchRequest: providedFetch }: {
  siteProvider: SiteModelProvider;
  issuer: string;
  clientId: string;
  clientSecret: string;
  // 默认只放行 issuer 所在 Origin 的安全出站。
  fetchRequest?: typeof fetch;
}): SiteModelProvider {
  const issuerUrl = new URL(issuer);
  const normalizedIssuer = issuerUrl.pathname === "/" ? issuerUrl.origin : `${issuerUrl.origin}${issuerUrl.pathname}`;
  if (normalizedIssuer !== issuer || issuerUrl.username || issuerUrl.password || issuerUrl.search || issuerUrl.hash ||
    (issuerUrl.protocol !== "https:" && !(issuerUrl.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(issuerUrl.hostname)))) {
    throw new Error("站点身份源须为不带末尾斜杠、查询或凭据的 HTTPS 地址；本机调试可使用 HTTP");
  }
  if (!/^[\x21-\x7e]{1,256}$/.test(clientId) || !clientSecret || clientSecret.length > 512) throw new Error("站点身份源客户端配置无效");
  const fetchRequest = providedFetch ?? createSafeOutboundFetch([issuerUrl.origin]);
  const basicAuth = Buffer.from(`${encodeURIComponent(clientId)}:${encodeURIComponent(clientSecret)}`).toString("base64");

  async function call(url: string, init: RequestInit = {}) {
    try {
      return await fetchRequest(url, { ...init, redirect: "error" });
    } catch {
      throw fail("站点身份服务暂时不可用", 503);
    }
  }

  async function readJson(response: Response): Promise<unknown> {
    try {
      return JSON.parse(await readResponseTextLimited(response));
    } catch {
      throw fail("站点身份服务响应无效", 502);
    }
  }

  function onIssuerOrigin(value: string) {
    try {
      const url = new URL(value);
      return url.origin === issuerUrl.origin && !url.username && !url.password && !url.hash;
    } catch {
      return false;
    }
  }

  // 每次登录都重新读取发现文档与 JWKS：登录频率低，不做缓存。
  async function discover() {
    const response = await call(`${issuer}/.well-known/openid-configuration`, { headers: { Accept: "application/json" } });
    if (!response.ok) throw fail("站点身份服务暂时不可用", 503);
    const parsed = discoverySchema.safeParse(await readJson(response));
    if (!parsed.success || parsed.data.issuer !== issuer ||
      ![parsed.data.authorization_endpoint, parsed.data.token_endpoint, parsed.data.jwks_uri].every(onIssuerOrigin)) {
      throw fail("站点身份服务配置无效", 502);
    }
    return parsed.data;
  }

  async function verifyIdToken(jwksUri: string, token: string, nonce: string): Promise<string> {
    const parts = token.split(".");
    if (parts.length !== 3 || parts.some(part => !/^[A-Za-z0-9_-]+$/.test(part))) throw invalidIdToken();
    let header: z.infer<typeof idTokenHeaderSchema>;
    let claims: z.infer<typeof idTokenClaimsSchema>;
    try {
      header = idTokenHeaderSchema.parse(JSON.parse(Buffer.from(parts[0]!, "base64url").toString("utf8")));
      claims = idTokenClaimsSchema.parse(JSON.parse(Buffer.from(parts[1]!, "base64url").toString("utf8")));
    } catch {
      throw invalidIdToken();
    }
    if (header.typ !== undefined && header.typ.toUpperCase() !== "JWT") throw invalidIdToken();

    const response = await call(jwksUri, { headers: { Accept: "application/json" } });
    if (!response.ok) throw fail("站点身份服务暂时不可用", 503);
    const jwks = jwksSchema.safeParse(await readJson(response));
    if (!jwks.success) throw fail("站点身份服务响应无效", 502);
    let jwk: z.infer<typeof rsaJwkSchema> | undefined;
    for (const raw of jwks.data.keys) {
      const parsed = rsaJwkSchema.safeParse(raw);
      if (parsed.success && parsed.data.kid === header.kid && (parsed.data.use ?? "sig") === "sig" && (parsed.data.alg ?? "RS256") === "RS256") {
        jwk = parsed.data;
        break;
      }
    }
    if (!jwk) throw invalidIdToken();
    let key: KeyObject;
    try {
      key = createPublicKey({ key: { kty: "RSA", n: jwk.n, e: jwk.e }, format: "jwk" });
    } catch {
      throw invalidIdToken();
    }
    if ((key.asymmetricKeyDetails?.modulusLength ?? 0) < 2048) throw invalidIdToken();
    if (!verify("RSA-SHA256", Buffer.from(`${parts[0]}.${parts[1]}`, "utf8"), key, Buffer.from(parts[2]!, "base64url"))) throw invalidIdToken();

    const now = Math.floor(Date.now() / 1000);
    const audiences = Array.isArray(claims.aud) ? claims.aud : [claims.aud];
    const azpRequired = audiences.length > 1 || claims.azp !== undefined;
    if (
      claims.iss !== issuer ||
      !audiences.includes(clientId) ||
      (azpRequired && claims.azp !== clientId) ||
      claims.exp <= now - clockToleranceSeconds ||
      claims.iat > now + clockToleranceSeconds ||
      claims.nonce !== nonce
    ) {
      throw invalidIdToken();
    }
    return claims.sub;
  }

  async function readBridgeCredentials(accessToken: string) {
    const response = await call(`${issuerUrl.origin}${credentialsBridgePath}`, {
      method: "POST",
      headers: { Accept: "application/json", Authorization: `Bearer ${accessToken}` },
    });
    if (!response.ok) {
      const body = await readJson(response).catch(() => null) as { error?: unknown } | null;
      if (response.status === 403 && body?.error === "access_denied") throw fail("站点账号已停用", 401);
      if (response.status === 401 || response.status === 403) throw fail("站点未授予读取账号凭据的权限", 502);
      if (response.status === 429) throw fail("请求过于频繁，请稍后再试", 429);
      throw fail("站点身份服务暂时不可用", 503);
    }
    const parsed = bridgeSchema.safeParse(await readJson(response));
    if (!parsed.success) throw fail("站点未返回完整的账号凭据", 502);
    return parsed.data;
  }

  const { register: _register, sendRegistrationCode: _sendRegistrationCode, ...siteMethods } = siteProvider;

  return {
    ...siteMethods,
    async options() {
      return { passwordLogin: false, registration: false, emailVerification: false, federatedLogin: true };
    },
    async login() {
      throw fail("此账号请跳转到账号站点登录", 400);
    },
    async verify() {
      throw fail("此账号请跳转到账号站点登录", 400);
    },
    async federatedAuthorizationUrl({ state, nonce, codeChallenge, redirectUri }: FederatedLoginRequest) {
      const metadata = await discover();
      const target = new URL(metadata.authorization_endpoint);
      // resource 指向 issuer：上游只在资源访问令牌中授予 `peachcode:credentials` 这类非 OIDC 范围。
      target.search = new URLSearchParams({
        response_type: "code",
        client_id: clientId,
        redirect_uri: redirectUri,
        scope: federatedScope,
        state,
        nonce,
        code_challenge: codeChallenge,
        code_challenge_method: "S256",
        resource: issuer,
      }).toString();
      return target.toString();
    },
    async completeFederatedLogin({ code, codeVerifier, nonce, redirectUri, iss }: FederatedLoginCallback): Promise<IdentityLoginResult> {
      const metadata = await discover();
      // RFC 9207：身份源声明支持时回调必须带 iss，且与配置一致。
      if ((metadata.authorization_response_iss_parameter_supported || iss !== undefined) && iss !== issuer) {
        throw fail("登录回调来源不一致，请重新登录", 400);
      }
      const response = await call(metadata.token_endpoint, {
        method: "POST",
        headers: { Accept: "application/json", "Content-Type": "application/x-www-form-urlencoded", Authorization: `Basic ${basicAuth}` },
        body: new URLSearchParams({ grant_type: "authorization_code", code, redirect_uri: redirectUri, code_verifier: codeVerifier }).toString(),
      });
      if (!response.ok) {
        if (response.status === 400) throw fail("登录授权已失效，请重新登录", 400);
        if (response.status === 401) throw fail("站点登录客户端配置无效", 502);
        throw fail("站点身份服务暂时不可用", 503);
      }
      const tokens = tokenResponseSchema.safeParse(await readJson(response));
      if (!tokens.success) throw fail("站点身份服务响应无效", 502);
      const subject = await verifyIdToken(metadata.jwks_uri, tokens.data.id_token, nonce);
      const bridged = await readBridgeCredentials(tokens.data.access_token);
      if (bridged.sso.user.id !== subject) throw fail("登录身份不一致，请重新登录", 401);
      const credentials: IdentityCredentials = {
        accessToken: bridged.peachcode.accessToken,
        siteUserId: bridged.peachcode.userId,
        ...(bridged.peachcode.apiKey ? { apiKey: bridged.peachcode.apiKey } : {}),
        expiresAt: Date.now() + federatedSessionMs,
      };
      // 主体沿用站点用户 ID，与密码登录的站点一致；宿主随后会经 `/api/user/self` 实时核对。
      return {
        kind: "authenticated",
        credentials,
        profile: {
          issuer: siteProvider.issuer,
          subject: String(bridged.peachcode.userId),
          username: bridged.peachcode.username,
          displayName: bridged.peachcode.username,
        },
      };
    },
  };
}
