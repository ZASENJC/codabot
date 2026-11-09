import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

// 保存底部卡牌栏的拖动排列顺序（顶层顺序与分组内成员顺序）。
const inputSchema = z.object({
  dockOrder: z.array(u.bot.dockOrderItemSchema).max(10000).optional(),
  folderId: u.bot.folderIdSchema.optional(),
  folderItems: z.array(u.bot.botFileSchema).min(1).max(500).optional(),
});

export default Router().post("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const { dockOrder, folderId, folderItems } = inputSchema.parse(req.body);
  if (!dockOrder && (!folderId || !folderItems)) {
    throw Object.assign(new Error("请提供要保存的卡片顺序"), { status: 400 });
  }
  const home = await u.bot.botHome();
  await u.bot.saveBotDockOrder(home, { dockOrder, folderId, folderItems });
  res.json(success(null));
});
