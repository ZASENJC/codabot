import { Router } from "express";
import { z } from "zod";
import { cloudIdSchema } from "@/utils/cloud/projects";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ projectId: cloudIdSchema, requestId: cloudIdSchema, modelId: z.string().trim().min(1).max(256), prompt: z.string().trim().min(1).max(32000) });
export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const input = schema.parse(req.body);
  res.status(202).json(success(await u.cloud.runtime(req).chat.send(u.cloud.session(req), input.projectId, input.requestId, input.modelId, input.prompt, u.cloud.access(req, "produce"))));
});
