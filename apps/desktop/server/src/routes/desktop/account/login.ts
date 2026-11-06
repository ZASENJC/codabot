import { Router } from "express";
import { z } from "zod";
import { identityLoginSchema } from "@coda/identity/validation";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = identityLoginSchema.extend({
  siteId: z.enum(["coda", "siteA", "siteB"]),
});

export default Router().post("/", validateFields(schema.shape, "body"), async (req, res) => {
  u.desktopAccount.guard(req);
  const { siteId, ...input } = schema.parse(req.body);
  res.json(success(await u.desktopAccount.login(siteId, input)));
});
