import { Router } from "express";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

// 新增或修改 bot 的例行任务（传 id 为修改），返回该 bot 的全部例行任务。
const inputSchema = u.bot.timerInputSchema.extend({ file: u.bot.botFileSchema });

export default Router().post("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const { file, ...timer } = inputSchema.parse(req.body);
  const home = await u.bot.botHome();
  await u.bot.findBot(home, file);
  res.json(success(await u.bot.saveBotTimer(home, file, timer, u.workspace.isLocalWorkspaceRequest(req))));
});
