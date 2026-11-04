import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({
  logoutTicket: z.string().min(16).max(8192).optional(),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const runtime = u.sso.runtime(req);
  const { logoutTicket } = schema.parse(req.body ?? {});
  const redirectTo = logoutTicket ? await runtime.oidc.verifyLogoutTicket(logoutTicket) : undefined;
  const rawToken = runtime.http.tryReadToken(req);
  if (!rawToken) {
    runtime.http.clearSession(res);
    res.json(success({ upstreamSignedOut: true, ...(redirectTo ? { redirectTo } : {}) }));
    return;
  }
  let result;
  try {
    result = await runtime.identity.logout(rawToken);
  } catch (error) {
    runtime.http.clearSession(res);
    throw error;
  }
  runtime.http.clearSession(res);
  res.json(success({ ...result, ...(redirectTo ? { redirectTo } : {}) }));
});
