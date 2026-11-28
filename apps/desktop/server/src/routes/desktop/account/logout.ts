import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ siteId: z.enum(["coda", "siteA", "siteB"]).optional() });

export default Router().post("/", validateFields(schema.shape, "body"), async (req, res) => {
  u.desktopAccount.guard(req);
  res.json(success(await u.desktopAccount.logout(schema.parse(req.body).siteId)));
});
