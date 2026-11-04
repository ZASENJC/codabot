import { Router } from "express";
import { z } from "zod";
import { cloudIdSchema, projectNameSchema } from "@/utils/cloud/projects";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ projectId: cloudIdSchema, name: projectNameSchema });

export default Router().put("/", validateFields(schema.shape), (req, res) => {
  const input = schema.parse(req.body);
  res.json(success(u.cloud.runtime(req).projects.rename(u.cloud.session(req).userId, input.projectId, input.name, u.cloud.access(req, "manage"))));
});
