import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({
  id: z.string().trim().min(1).max(64),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  u.desktopAccount.guard(req);
  const { id } = schema.parse(req.body);
  const result = await u.desktopProviders.removeOfflineProvider(id);
  res.set("Cache-Control", "no-store").json(success(result, "供应商已删除"));
});
