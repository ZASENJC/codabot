import { Router } from "express";
import { z } from "zod";
import { identityVerificationSchema } from "@coda/identity/validation";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = identityVerificationSchema.extend({
  tenant_hint: z.enum(["coda", "siteA", "siteB"]),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const runtime = u.sso.runtime(req);
  const { tenant_hint, ...input } = schema.parse(req.body);
  const result = await runtime.identity.verify(tenant_hint, runtime.http.readToken(req, true), input);
  res.json(success(runtime.http.replyLogin(res, result)));
});
