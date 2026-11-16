import { randomBytes } from "node:crypto";
import { z } from "zod";
import { partnerApiPrefix, partnerErrorCode, type PartnerClient } from "./partnerSignature";
import type { FederatedLoginCallback, FederatedLoginRequest, IdentityCredentials, IdentityLoginResult, SiteModelProvider } from "./types";

// Coda 合作站点协议登录：用户在站点托管页登录并授权 `coda.models`，Coda 用授权码 + PKCE 经 S2S 签名换取 `pts_` 会话。
// 这是 OAuth 2.0，不是 OIDC：没有 id_token，防重放靠 state + PKCE + 一次性授权码；Coda 不接触站点密码。
// 权益、模型目录、刷新与退出仍走站点适配器（`pts_` 凭据由适配器签名调用）。
const authorizePath = "/oauth/coda/authorize";
const modelsScope = "coda.models";
// 站点会话 12 小时轮换刷新；Coda 站点会话上限与密码登录一致为 7 天，到期重新跳转授权。
const siteSessionMs = 7 * 24 * 3600 * 1000;

const tokenReplySchema = z.object({
  user: z.object({
    id: z.number().int().positive(),
    username: z.string().min(1).max(256),
    display_name: z.string().max(256).optional(),
  }),
  session: z.string().regex(/^pts_[A-Za-z0-9_-]{8,508}$/),
  session_expires_at: z.number().int().positive(),
});

function fail(message: string, status: number) {
  return Object.assign(new Error(message), { status });
}

export function createPartnerSiteProvider({ siteProvider, client }: {
  siteProvider: SiteModelProvider;
  client: PartnerClient;
}): SiteModelProvider {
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
    async federatedAuthorizationUrl({ state, codeChallenge, redirectUri }: FederatedLoginRequest) {
      const target = new URL(authorizePath, siteProvider.issuer);
      target.search = new URLSearchParams({
        response_type: "code",
        client_id: client.signer.clientId,
        redirect_uri: redirectUri,
        scope: modelsScope,
        state,
        code_challenge: codeChallenge,
        code_challenge_method: "S256",
      }).toString();
      return target.toString();
    },
    async completeFederatedLogin({ code, codeVerifier, redirectUri }: FederatedLoginCallback): Promise<IdentityLoginResult> {
      const reply = await client.call("POST", `${partnerApiPrefix}/oauth/token`, {
        body: {
          request_id: randomBytes(24).toString("base64url"),
          grant_type: "authorization_code",
          code,
          redirect_uri: redirectUri,
          code_verifier: codeVerifier,
        },
      });
      if (reply.status !== 200) {
        const code = partnerErrorCode(reply.data);
        if (code === "invalid_grant" || reply.status === 400) throw fail("登录授权已失效，请重新登录", 400);
        if (code === "user_disabled") throw fail("站点账号已停用", 401);
        if (reply.status === 429) throw fail("请求过于频繁，请稍后再试", 429);
        throw fail("站点身份服务暂时不可用", 503);
      }
      const parsed = tokenReplySchema.safeParse(reply.data);
      if (!parsed.success) throw fail("站点身份服务响应无效", 502);
      const now = Date.now();
      if (parsed.data.session_expires_at * 1000 <= now + 60_000) throw fail("站点身份服务响应无效", 502);
      const credentials: IdentityCredentials = {
        accessToken: parsed.data.session,
        expiresAt: parsed.data.session_expires_at * 1000,
        refreshExpiresAt: now + siteSessionMs,
      };
      // 主体与密码登录相同取站点用户 ID，老用户进入同一个 Coda 账号；宿主随后经 `/models/self` 实时核对。
      return {
        kind: "authenticated",
        credentials,
        profile: {
          issuer: siteProvider.issuer,
          subject: String(parsed.data.user.id),
          username: parsed.data.user.username,
          displayName: parsed.data.user.display_name || parsed.data.user.username,
        },
      };
    },
  };
}
