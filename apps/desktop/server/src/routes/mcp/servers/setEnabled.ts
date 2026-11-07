import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { error, success } from "@/lib/responseFormat";

const router = Router();

export default router.post("/", validateFields({
  id: z.uuid(),
  enabled: z.boolean().optional(),
  codaEnabled: z.boolean().optional(),
}), async (req, res) => {
  if (!u.workspace.isLocalWorkspaceRequest(req)) return res.status(403).json(error("请在桌面端或服务器本机管理 MCP", null, 403));
  if (req.body.enabled === undefined && req.body.codaEnabled === undefined) {
    return res.status(400).json(error("请提供要修改的启用状态", null, 400));
  }
  res.json(success(await u.mcpServers.setMcpServerEnabled(req.body.id, { enabled: req.body.enabled, codaEnabled: req.body.codaEnabled })));
});
