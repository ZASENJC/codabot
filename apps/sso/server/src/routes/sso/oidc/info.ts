import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

export default Router().get("/", async (req, res) => {
  const runtime = u.sso.runtime(req);
  const session = u.sso.session(req);
  const authReq = await runtime.oidc.validateAuthorizeRequest(req.query as Record<string, unknown>);
  if (!authReq.client.allowedTenants.includes(session.tenant)) {
    throw Object.assign(new Error("当前账号类型不支持授权此应用"), { status: 403 });
  }
  if (!(await runtime.oidc.verifySessionFreshness(authReq, session.id))) {
    throw Object.assign(new Error("需要重新登录后再授权"), { status: 401 });
  }
  const hasSavedConsent = !authReq.client.requireConsent || await runtime.oidc.hasConsent(session.userId, authReq.client.clientId, authReq.scope);
  const promptConsent = authReq.prompts.includes("consent");
  const consented = !promptConsent && hasSavedConsent;
  res.json(success({
    clientId: authReq.client.clientId,
    clientName: authReq.client.name,
    scope: authReq.scope.split(" "),
    requireConsent: authReq.client.requireConsent,
    consented,
    mustPrompt: promptConsent || !hasSavedConsent,
  }));
});
