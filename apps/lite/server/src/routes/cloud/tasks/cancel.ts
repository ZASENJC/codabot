import { Router } from "express";
import { z } from "zod";
import { cloudIdSchema } from "@/utils/cloud/projects";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ projectId: cloudIdSchema, requestIds: z.array(cloudIdSchema).min(1).max(100) });

export default Router().post("/", validateFields(schema.shape), (req, res) => {
  const input = schema.parse(req.body);
  u.cloud.runtime(req).tasks.cancel(u.cloud.session(req).userId, input.projectId, input.requestIds, u.cloud.access(req, "produce"));
  res.json(success());
});
