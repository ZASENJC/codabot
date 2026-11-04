import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({
  tenant_hint: z.enum(["coda", "siteA", "siteB"]),
  email: z.email().max(254),
  turnstileToken: z.string().min(1).max(8192).optional(),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const runtime = u.sso.runtime(req);
  const { tenant_hint, ...input } = schema.parse(req.body);
  await runtime.identity.sendRegistrationCode(tenant_hint, input);
  res.json(success({ sent: true }));
});
