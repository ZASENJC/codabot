import { Router } from "express";
import { z } from "zod";
import { cloudPreferencesSchema } from "@/utils/cloud/settings";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ preferences: cloudPreferencesSchema, expectedRevision: z.union([z.uuid(), z.literal("")]) });

export default Router().put("/", validateFields(schema.shape), (req, res) => {
  const input = schema.parse(req.body);
  res.json(success(u.cloud.runtime(req).settings.save(u.cloud.session(req).userId, input.preferences, input.expectedRevision)));
});
