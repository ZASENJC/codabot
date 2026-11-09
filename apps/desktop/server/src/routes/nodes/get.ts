import u from "@/utils";
import { readdir } from "@coda/file";
import { Router } from "express";
import { success } from "@/lib/responseFormat";
import { translateMessage } from "@/lib/i18n";

const router = Router();

export default router.get("/", async (req, res) => {
  res.setHeader("Cache-Control", "no-store");
  const canConfigure = u.workspace.isLocalWorkspaceRequest(req);
  const files = await readdir(u.nodePlugins.nodesDirectory, { withFileTypes: true }).catch((err: NodeJS.ErrnoException) => {
    if (err.code === "ENOENT") return [];
    throw err;
  });
  const nodes = await Promise.all(files
    .filter((file) => file.isFile() && /^[a-z][a-zA-Z0-9]*\.umd\.js$/.test(file.name))
    .sort((left, right) => left.name.localeCompare(right.name))
    .map(async (file) => {
      const name = file.name.slice(0, -7);
      const metadata = await u.nodePlugins.readNode(name).catch((err: NodeJS.ErrnoException) => {
        if (err.code === "ENOENT") return null;
        return { name, displayName: name, description: "", version: "", author: "", readme: "", repository: "", license: "", environments: [], configRules: [], loadError: translateMessage(err instanceof Error ? err.message : "节点文件无法读取") };
      });
      if (metadata === null) return null;
      let config: Record<string, unknown> = {};
      let configError = "";
      if (canConfigure) {
        try { config = u.nodePlugins.getNodeConfig(metadata); }
        catch (err) { configError = translateMessage(err instanceof Error ? err.message : "节点配置无效"); }
      }
      return {
        loadError: "",
        ...metadata,
        ...(configError ? { loadError: configError } : {}),
        builtin: req.app.locals.builtinPlugins.node.has(name),
        url: `/api/nodes/files?name=${name}`,
        enabled: !files.some((entry) => entry.name === `${name}.disabled`),
        config,
        canConfigure,
      };
    }));
  res.json(success(nodes.filter((node) => node !== null)));
});
