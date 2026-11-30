import { resolve } from "node:path";
import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { error, success } from "@/lib/responseFormat";
import { callNativePluginManage, isNativeBackgroundPlugin, isNativePluginsManaged } from "@/utils/bot/botAuthority";

const router = Router();

export default router.put("/", validateFields({ name: u.plugins.toolNameSchema, enabled: z.boolean() }), async (req, res) => {
  if (!u.workspace.isLocalWorkspaceRequest(req)) return res.status(403).json(error("请在桌面端或服务器本机管理工具", null, 403));
  const { name, enabled } = req.body as { name: string; enabled: boolean };
  const result = await u.workspaceFile.withWorkspaceFileLock(
    [resolve(u.plugins.toolsDirectory, `${name}.tool.js`)],
    () => u.plugins.setToolEnabled(name, enabled),
  );
  if (isNativePluginsManaged() && isNativeBackgroundPlugin(name)) {
    await callNativePluginManage(name, enabled ? "applyConfig" : "unload", {}).catch(() => {});
  }
  res.json(success(result));
});
