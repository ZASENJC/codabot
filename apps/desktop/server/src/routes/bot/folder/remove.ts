import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

// 解散分组：只删除分组本身，成员回到卡牌栏。
const inputSchema = z.object({ id: u.bot.folderIdSchema });

export default Router().delete("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const { id } = inputSchema.parse(req.body);
  await u.bot.removeBotFolder(await u.bot.botHome(), id);
  res.json(success(null));
});
