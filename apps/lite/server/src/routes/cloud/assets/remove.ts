import { Router } from "express";
import { z } from "zod";
import { cloudIdSchema } from "@/utils/cloud/projects";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ projectId: cloudIdSchema, id: cloudIdSchema });

export default Router().delete("/", validateFields(schema.shape), async (req, res) => {
  const input = schema.parse(req.body);
  await u.cloud.runtime(req).assets.remove(u.cloud.session(req).userId, input.projectId, input.id, u.cloud.access(req, "manage"));
  res.json(success());
});
