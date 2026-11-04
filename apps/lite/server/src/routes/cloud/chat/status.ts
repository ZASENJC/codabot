import { Router } from "express";
import { z } from "zod";
import { cloudIdSchema } from "@/utils/cloud/projects";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ projectId: cloudIdSchema, requestId: cloudIdSchema });
export default Router().get("/", validateFields(schema.shape, "query"), (req, res) => {
  const input = schema.parse(req.query);
  res.json(success(u.cloud.runtime(req).chat.get(u.cloud.session(req).userId, input.projectId, input.requestId, u.cloud.access(req, "read"))));
});
