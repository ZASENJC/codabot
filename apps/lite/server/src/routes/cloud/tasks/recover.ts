import { Router } from "express";
import { z } from "zod";
import { cloudIdSchema } from "@/utils/cloud/projects";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ projectId: cloudIdSchema, requestId: cloudIdSchema });

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const input = schema.parse(req.body);
  res.json(success(await u.cloud.runtime(req).tasks.recover(u.cloud.session(req), input.projectId, input.requestId, u.cloud.access(req, "produce"))));
});
