import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

// bot 家目录：页面以它为目录复用 /api/agent 的会话读取、改名、删除与答题接口。
export default Router().get("/", async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  res.set("Cache-Control", "no-store").json(success({ directory: await u.bot.botHome() }));
});
