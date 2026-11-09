import { lstat } from "@coda/file";
import { resolve } from "node:path";
import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { error, success } from "@/lib/responseFormat";

export default Router().post("/", validateFields({
  name: u.plugins.toolNameSchema,
  action: z.string().trim().min(1).max(100),
  input: z.record(z.string(), z.json()).optional(),
}), async (req, res) => {
  if (!u.workspace.isLocalWorkspaceRequest(req)) return res.status(403).json(error("请在桌面端或服务器本机管理工具", null, 403));
  const { name, action, input } = req.body as { name: string; action: string; input?: Record<string, unknown> };
  const release = u.workspaceFile.lockWorkspaceFiles([resolve(u.plugins.toolsDirectory, `${name}.tool.js`)]);
  const controller = new AbortController();
  const abort = () => { if (!res.writableEnded) controller.abort(); };
  req.on("aborted", abort);
  res.on("close", abort);
  try {
    const disabled = await lstat(resolve(u.plugins.toolsDirectory, `${name}.disabled`)).catch((err: NodeJS.ErrnoException) => {
      if (err.code === "ENOENT") return null;
      throw err;
    });
    if (disabled) {
      if (name === "fishPet" && action === "status") {
        return res.json(success({ running: false, enabled: false }));
      }
      if (name === "fishPet" && ["open", "openOverlay", "toggle"].includes(action)) {
        await u.plugins.setToolEnabled("fishPet", true);
      } else {
        return res.status(403).json(error("工具已禁用", null, 403));
      }
    }
    const { plugin, metadata } = await u.plugins.loadTool(name);
    if (!plugin.manage) return res.status(400).json(error("工具不支持管理操作", null, 400));
    const config = u.plugins.validateToolConfig(plugin, u.plugins.getToolConfig(metadata));
    const result = await plugin.manage(action, input ?? {}, {
      config,
      dataDirectory: await u.plugins.toolDataDirectory(name),
      signal: controller.signal,
      async saveConfig(next) {
        controller.signal.throwIfAborted();
        const parsed = u.plugins.validateToolConfig(plugin, next);
        u.conf.set("toolConfigs", { ...u.conf.get("toolConfigs", {}), [name]: parsed });
        return parsed;
      },
    });
    if (!controller.signal.aborted) res.json(success(result));
  } finally {
    req.off("aborted", abort);
    res.off("close", abort);
    release();
  }
});
