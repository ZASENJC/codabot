import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ limit: z.coerce.number().int().min(1).max(100).default(50), offset: z.coerce.number().int().min(0).max(100000).default(0) });

export default Router().get("/", validateFields(schema.shape, "query"), (req, res) => {
  const input = schema.parse(req.query);
  res.json(success(u.cloud.runtime(req).projects.list(u.cloud.session(req).userId, input.limit, input.offset)));
});
