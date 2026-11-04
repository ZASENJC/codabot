import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({
  decision: z.enum(["approve", "deny"]),
  authorizeQuery: z.record(z.string().max(64), z.string().max(4096)),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const runtime = u.sso.runtime(req);
  const session = u.sso.session(req);
  const { decision, authorizeQuery } = schema.parse(req.body);
  const authReq = await runtime.oidc.validateAuthorizeRequest(authorizeQuery);
  if (!authReq.client.allowedTenants.includes(session.tenant)) {
    throw Object.assign(new Error("当前账号类型不支持授权此应用"), { status: 403 });
  }
  const redirect = new URL(authReq.redirectUri);
  if (decision === "deny") {
    redirect.searchParams.set("error", "access_denied");
    redirect.searchParams.set("error_description", "用户已拒绝授权");
    redirect.searchParams.set("state", authReq.state);
    res.json(success({ redirectTo: redirect.toString() }));
    return;
  }
  if (!(await runtime.oidc.verifySessionFreshness(authReq, session.id))) {
    throw Object.assign(new Error("需要重新登录后再授权"), { status: 401 });
  }
  if (authReq.client.requireConsent) {
    await runtime.oidc.grantConsent(session.userId, authReq.client.clientId, authReq.scope);
  }
  const code = await runtime.oidc.issueAuthorizationCode({
    client: authReq.client,
    userId: session.userId,
    sessionId: session.id,
    tenant: session.tenant,
    redirectUri: authReq.redirectUri,
    scope: authReq.scope,
    audience: authReq.audience,
    codeChallenge: authReq.codeChallenge,
    nonce: authReq.nonce,
  });
  redirect.searchParams.set("code", code);
  redirect.searchParams.set("state", authReq.state);
  res.json(success({ redirectTo: redirect.toString() }));
});
