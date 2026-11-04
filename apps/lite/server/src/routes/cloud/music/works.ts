import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import { cloudIdSchema } from "@/utils/cloud/projects";
import u from "@/utils";

const schema = z.strictObject({ projectId: cloudIdSchema });
export default Router().get("/", validateFields(schema.shape, "query"), async (req, res) => {
  const { projectId } = schema.parse(req.query);
  res.json(success(await u.cloud.runtime(req).musicSources.list(u.cloud.session(req), projectId, u.cloud.access(req, "produce"))));
});
