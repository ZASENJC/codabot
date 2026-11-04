import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import { cloudIdSchema } from "@/utils/cloud/projects";
import u from "@/utils";

const schema = z.strictObject({ projectId: cloudIdSchema, requestId: cloudIdSchema, id: z.string().min(1).max(22), page: z.number().int().min(1).max(1000) });
export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  res.json(success(await u.cloud.runtime(req).musicBilibili.extract(u.cloud.session(req), schema.parse(req.body), u.cloud.access(req, "produce"))));
});
