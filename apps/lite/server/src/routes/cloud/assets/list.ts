import { Router } from "express";
import { z } from "zod";
import { cloudIdSchema } from "@/utils/cloud/projects";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ projectId: cloudIdSchema, limit: z.coerce.number().int().min(1).max(100).default(50), offset: z.coerce.number().int().min(0).max(100000).default(0) });

export default Router().get("/", validateFields(schema.shape, "query"), (req, res) => {
  const input = schema.parse(req.query);
  res.json(success(u.cloud.runtime(req).assets.list(u.cloud.session(req).userId, input.projectId, input.limit, input.offset, u.cloud.access(req, "read"))));
});
