import { Router } from "express";
import { z } from "zod";
import { cloudIdSchema } from "@/utils/cloud/projects";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ id: cloudIdSchema });

export default Router().get("/", validateFields(schema.shape, "query"), (req, res) => {
  res.json(success(u.cloud.runtime(req).tasks.get(u.cloud.session(req).userId, schema.parse(req.query).id, u.cloud.access(req, "read"))));
});
