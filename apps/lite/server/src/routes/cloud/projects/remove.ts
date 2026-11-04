import { Router } from "express";
import { z } from "zod";
import { cloudIdSchema } from "@/utils/cloud/projects";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const schema = z.strictObject({ projectId: cloudIdSchema });

export default Router().delete("/", validateFields(schema.shape), (req, res) => {
  const runtime = u.cloud.runtime(req);
  const input = schema.parse(req.body);
  const userId = u.cloud.session(req).userId;
  runtime.projects.get(userId, input.projectId, u.cloud.access(req, "manage"));
  if (runtime.tasks.isBusy(input.projectId)) throw Object.assign(new Error("项目仍有任务正在结束，请稍后操作"), { status: 409 });
  runtime.projects.remove(userId, input.projectId, u.cloud.access(req, "manage"));
  res.json(success());
});
