import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

export default Router().post("/", validateFields({ directory: z.string().min(1).max(4096), taskId: z.uuid() }), async (req, res) => {
  const result = await u.cloud.runtime(req).tasks.recover(u.cloud.session(req), req.body.directory, req.body.taskId, u.cloud.access(req, "produce"));
  res.set("Cache-Control", "no-store").json(success(result));
});
