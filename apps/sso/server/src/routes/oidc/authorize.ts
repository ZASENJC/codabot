import { Router } from "express";
import u from "@/utils";
import { OidcError } from "@/utils/sso/oidc";

export default Router().get("/", async (req, res) => {
  const runtime = u.sso.runtime(req);
  const authReq = await runtime.oidc.validateAuthorizeRequest(req.query as Record<string, unknown>);
  const rawToken = runtime.http.tryReadToken(req);

  const errorRedirect = (oauthError: string, description: string) => {
    const redirect = new URL(authReq.redirectUri);
    redirect.searchParams.set("error", oauthError);
    redirect.searchParams.set("error_description", description);
    redirect.searchParams.set("state", authReq.state);
    res.redirect(302, redirect.toString());
  };

  const needsReauthTicket = authReq.prompts.includes("login") || authReq.maxAge !== undefined;

  const loginUrl = (mode?: "login" | "consent" | "select", previousSessionId?: string) => {
    const target = new URL(`${runtime.sites.ssoOrigin}/sso`);
    const params = new URLSearchParams(req.query as Record<string, string>);
    if (mode) params.set("mode", mode);
    if (mode === "login" || (mode === undefined && needsReauthTicket)) {
      params.set("reauth_ticket", runtime.oidc.createReauthTicket(authReq, previousSessionId));
    }
    target.search = params.toString();
    return target.toString();
  };

  if (!rawToken) {
    if (authReq.prompts.includes("none")) {
      errorRedirect("login_required", "当前未登录");
      return;
    }
    res.redirect(302, loginUrl(authReq.prompts.includes("login") ? "login" : undefined));
    return;
  }

  let current;
  try {
    current = await runtime.identity.authenticate(rawToken);
  } catch (error) {
    const status = (error as { status?: number })?.status ?? 500;
    if (status >= 500) throw error;
    if (authReq.prompts.includes("none")) {
      errorRedirect("login_required", "登录已过期");
      return;
    }
    res.redirect(302, loginUrl("login"));
    return;
  }

  // 已有会话时先让用户确认继续使用当前账号或改用其他账号；页面确认后去掉 select_account 再回到本端点。
  if (authReq.prompts.includes("select_account") && !authReq.prompts.includes("login")) {
    res.redirect(302, loginUrl("select"));
    return;
  }

  if (!(await runtime.oidc.verifySessionFreshness(authReq, current.id))) {
    if (authReq.prompts.includes("none")) {
      errorRedirect("login_required", "需要重新登录");
      return;
    }
    res.redirect(302, loginUrl("login", current.id));
    return;
  }

  if (!authReq.client.allowedTenants.includes(current.tenant)) {
    errorRedirect("access_denied", "当前账号类型不支持登录此应用");
    return;
  }

  const needsConsent =
    authReq.prompts.includes("consent") ||
    (authReq.client.requireConsent && !(await runtime.oidc.hasConsent(current.userId, authReq.client.clientId, authReq.scope)));

  if (needsConsent) {
    if (authReq.prompts.includes("none")) {
      errorRedirect("consent_required", "需要用户授权同意");
      return;
    }
    res.redirect(302, loginUrl("consent"));
    return;
  }

  const code = await runtime.oidc.issueAuthorizationCode({
    client: authReq.client,
    userId: current.userId,
    sessionId: current.id,
    tenant: current.tenant,
    redirectUri: authReq.redirectUri,
    scope: authReq.scope,
    audience: authReq.audience,
    codeChallenge: authReq.codeChallenge,
    nonce: authReq.nonce,
  });

  const redirect = new URL(authReq.redirectUri);
  redirect.searchParams.set("code", code);
  redirect.searchParams.set("state", authReq.state);
  if (!redirect.hostname) throw new OidcError("invalid_request", "回调地址无效");
  res.redirect(302, redirect.toString());
});
