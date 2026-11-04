import { Router } from "express";
import { z } from "zod";
import { identityTokenHash } from "@coda/identity/service";
import u from "@/utils";
import { OidcError } from "@/utils/sso/oidc";

const querySchema = z.strictObject({
  client_id: z.string().min(1).max(128).optional(),
  post_logout_redirect_uri: z.string().min(1).max(2048).optional(),
  state: z.string().min(1).max(512).optional(),
  id_token_hint: z.string().min(1).max(16384).optional(),
});

export default Router().get("/", async (req, res) => {
  const runtime = u.sso.runtime(req);
  const parsed = querySchema.safeParse(req.query ?? {});
  if (!parsed.success) throw new OidcError("invalid_request", "登出请求参数无效");
  const { client_id: clientId, post_logout_redirect_uri: postLogoutRedirectUri, state, id_token_hint: idTokenHint } = parsed.data;

  const hintClaims = idTokenHint ? await runtime.oidc.verifyIdTokenHint(idTokenHint, clientId) : undefined;
  if (idTokenHint && !hintClaims) {
    throw new OidcError("invalid_request", "id_token_hint 无效");
  }

  const effectiveClientId = clientId ?? hintClaims?.azp;
  let redirectTarget = `${runtime.sites.ssoOrigin}/sso`;
  let logoutTicket: string | undefined;
  if (postLogoutRedirectUri) {
    if (!effectiveClientId) throw new OidcError("invalid_request", "携带 post_logout_redirect_uri 时必须指定 client_id 或 id_token_hint");
    const client = await runtime.oidc.getClient(effectiveClientId);
    if (!client || !runtime.oidc.matchPostLogoutRedirectUri(client, postLogoutRedirectUri)) {
      throw new OidcError("invalid_request", "post_logout_redirect_uri 未登记");
    }
    const targetUrl = new URL(postLogoutRedirectUri);
    if (state) targetUrl.searchParams.set("state", state);
    redirectTarget = targetUrl.toString();
    logoutTicket = runtime.oidc.createLogoutTicket(effectiveClientId, postLogoutRedirectUri, state);
  }

  const rawToken = runtime.http.tryReadToken(req);
  if (!rawToken) {
    res.redirect(302, redirectTarget);
    return;
  }

  const currentSessionId = identityTokenHash(rawToken);
  if (hintClaims && hintClaims.sid === currentSessionId) {
    try {
      await runtime.identity.logout(rawToken);
    } finally {
      runtime.http.clearSession(res);
    }
    res.redirect(302, redirectTarget);
    return;
  }

  const confirmUrl = new URL(`${runtime.sites.ssoOrigin}/sso`);
  confirmUrl.searchParams.set("mode", "logout");
  if (logoutTicket) confirmUrl.searchParams.set("logout_ticket", logoutTicket);
  res.redirect(302, confirmUrl.toString());
});
