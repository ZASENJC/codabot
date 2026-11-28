import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";
import { getRuntimePlatform } from "@/lib/platform";

const router = Router();

export default router.get("/", async (req, res) => {
  const canManage = u.workspace.isLocalWorkspaceRequest(req);
  const servers = await u.mcpServers.listMcpServers();
  res.json(success({
    servers: canManage ? servers : servers.map(({ id, name, transport, enabled, codaEnabled, status, toolCount }) => ({ id, name, transport, enabled, codaEnabled, status, toolCount })),
    canManage,
    localSupported: !getRuntimePlatform().mobile,
  }));
});
