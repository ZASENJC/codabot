import { Router } from "express";
import { z } from "zod";
import { identityRegistrationSchema } from "@coda/identity/validation";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = identityRegistrationSchema.extend({
  tenant_hint: z.enum(["coda", "siteA", "siteB"]),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const runtime = u.sso.runtime(req);
  const { tenant_hint, ...input } = schema.parse(req.body);
  await runtime.identity.register(tenant_hint, input);
  res.json(success({ registered: true }));
});
