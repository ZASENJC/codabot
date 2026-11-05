import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";
import { reasoningLevelsSchema } from "@coda/providers/compat";
import { maxCustomModelIdLength, offlineModelTypeSchema, offlineProviderProtocolSchema } from "@/utils/desktop/providers";

const modelInputSchema = z.strictObject({
  id: z.string().trim().min(1).max(maxCustomModelIdLength, `模型 ID 不能超过 ${maxCustomModelIdLength} 个字符`).regex(/^[^,\s]+$/, "模型 ID 不能包含空格或逗号"),
  label: z.string().trim().max(128).optional(),
  type: offlineModelTypeSchema.optional(),
  streaming: z.boolean().optional(),
  toolCalls: z.boolean().optional(),
  contextWindow: z.number().int().positive().max(10485760).optional(),
  maxOutputTokens: z.number().int().positive().max(1048576).optional(),
  reasoningLevels: reasoningLevelsSchema.optional(),
});

const schema = z.strictObject({
  id: z.string().trim().min(1).max(64).optional(),
  name: z.string().trim().min(1).max(64).optional(),
  protocol: offlineProviderProtocolSchema.optional(),
  baseUrl: z.string().trim().min(1).max(2048).optional(),
  apiKey: z.string().max(4096).optional(),
  clearApiKey: z.boolean().optional(),
  enabled: z.boolean().optional(),
  models: z.array(modelInputSchema).max(512).optional(),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  u.desktopAccount.guard(req);
  const input = schema.parse(req.body);
  const saved = await u.desktopProviders.saveOfflineProvider(input);
  res.set("Cache-Control", "no-store").json(success(saved, "供应商已保存"));
});
