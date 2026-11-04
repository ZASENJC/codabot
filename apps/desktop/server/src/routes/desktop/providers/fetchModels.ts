import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";
import { offlineProviderProtocolSchema } from "@/utils/desktop/providers";

const schema = z.strictObject({
  id: z.string().trim().min(1).max(64).optional(),
  protocol: offlineProviderProtocolSchema.optional(),
  baseUrl: z.string().trim().max(2048).optional(),
  apiKey: z.string().max(4096).optional(),
  clearApiKey: z.boolean().optional(),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  u.desktopAccount.guard(req);
  const input = schema.parse(req.body);
  const models = await u.desktopProviders.fetchRemoteProviderModels(input);
  res.set("Cache-Control", "no-store").json(success(models));
});
