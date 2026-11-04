import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

// 把 bot 或群聊移进分组；folder 为 null 时移出分组。原分组空了随之删除。
const inputSchema = z.object({ file: u.bot.botFileSchema, folder: u.bot.folderIdSchema.nullable() });

export default Router().post("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const { file, folder } = inputSchema.parse(req.body);
  const home = await u.bot.botHome();
  await u.bot.findBot(home, file);
  await u.bot.moveBotToFolder(home, file, folder);
  res.json(success(null));
});
