import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import u from "@/utils";

const querySchema = z.strictObject({
  login_nonce: z.string().regex(/^[A-Za-z0-9_-]{43}$/),
  tenant_hint: z.enum(["coda", "siteA", "siteB"]).optional(),
});

export default Router().get("/", validateFields(querySchema.shape, "query"), async (req, res) => {
  const runtime = u.cloud.runtime(req);
  const { login_nonce, tenant_hint } = querySchema.parse(req.query);
  const { authorizeUrl } = await runtime.identity.beginLogin(login_nonce, tenant_hint);
  res.redirect(302, authorizeUrl);
});
