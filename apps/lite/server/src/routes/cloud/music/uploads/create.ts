import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import { cloudIdSchema } from "@/utils/cloud/projects";
import u from "@/utils";

const schema = z.strictObject({ projectId: cloudIdSchema, requestId: cloudIdSchema, assetId: cloudIdSchema });
export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  res.json(success(await u.cloud.runtime(req).musicUploads.create(u.cloud.session(req), schema.parse(req.body), u.cloud.access(req, "produce"))));
});
