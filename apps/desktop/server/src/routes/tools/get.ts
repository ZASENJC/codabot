import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

const router = Router();

export default router.get("/", async (req, res) => {
  const canManage = u.workspace.isLocalWorkspaceRequest(req);
  const installed = await u.plugins.listTools();
  const uninstalled = await u.plugins.listOptionalBundledTools(
    req.app.locals.toolsRoot as string | undefined,
    new Set(installed.map(tool => tool.name)),
  );
  const tools = [...installed, ...uninstalled]
    .sort((left, right) => left.name.localeCompare(right.name))
    .map(tool => ({
      ...tool,
      builtin: req.app.locals.builtinPlugins.tool.has(tool.name),
      optional: u.plugins.optionalBundledTools.has(tool.name),
    }));
  res.json(success({ tools: canManage ? tools : tools.map(tool => ({ ...tool, config: {} })), canManage }));
});
