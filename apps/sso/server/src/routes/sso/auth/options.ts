import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const querySchema = z.strictObject({
  tenant_hint: z.enum(["coda", "siteA", "siteB"]),
});

export default Router().get("/", validateFields(querySchema.shape, "query"), async (req, res) => {
  const { tenant_hint } = querySchema.parse(req.query);
  res.json(success(await u.sso.runtime(req).identity.options(tenant_hint)));
});
