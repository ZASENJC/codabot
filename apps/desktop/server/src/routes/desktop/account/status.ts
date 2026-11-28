import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ siteId: z.enum(["coda", "siteA", "siteB"]).optional() });

export default Router().get("/", validateFields(schema.shape, "query"), async (req, res) => {
  u.desktopAccount.guard(req);
  res.json(success(await u.desktopAccount.status(schema.parse(req.query).siteId)));
});
