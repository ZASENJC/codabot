import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";
import { readDesktopManifestAllowOffline } from "@/utils/desktop/manifest";

// bot 家目录：页面以它为目录复用 /api/agent 的会话读取、改名、删除与答题接口。
export default Router().get("/", async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const directory = await u.bot.botHome();
  const { projectId } = await readDesktopManifestAllowOffline(directory);
  res.set("Cache-Control", "no-store").json(success({ directory, projectId }));
});
