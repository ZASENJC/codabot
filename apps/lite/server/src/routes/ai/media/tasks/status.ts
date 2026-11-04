import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

export default Router().post("/", validateFields({
  directory: z.string().min(1).max(4096), taskIds: z.array(z.uuid()).min(1).max(100), kind: z.literal("music").optional(),
}), async (req, res) => {
  res.set("Cache-Control", "no-store").json(success(u.cloud.runtime(req).tasks.status(u.cloud.session(req).userId, req.body.directory, req.body.taskIds, u.cloud.access(req, "read"))));
});
