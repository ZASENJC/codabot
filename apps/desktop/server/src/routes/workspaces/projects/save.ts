import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

const schema = z.strictObject({
  projects: z.array(z.strictObject({
    directory: z.string().min(1).max(4096),
    name: z.string().trim().min(1).max(200),
    projectId: z.uuid().optional(),
    lastOpenedAt: z.number().int().nonnegative(),
  })).max(500),
});

// 只有本机页面可以登记最近项目；接力和设备互联的页面只能读取。
export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  if (!u.workspace.isLocalWorkspaceRequest(req)) throw Object.assign(new Error("只有本机客户端可以登记项目"), { status: 403 });
  res.json(success(await u.workspaceProjects.saveKnownProjects(schema.parse(req.body).projects)));
});
