import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

// 新建分组（name + items）或重命名分组（id + name）；成员必须是不重复的已有 bot 或群聊。
const inputSchema = z.object({
  id: u.bot.folderIdSchema.optional(),
  name: u.bot.folderNameSchema,
  items: z.array(u.bot.botFileSchema).min(1).max(500).optional(),
});

export default Router().post("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const { id, name, items } = inputSchema.parse(req.body);
  const invalid = (message: string) => Object.assign(new Error(message), { status: 400 });
  const home = await u.bot.botHome();
  if (id) {
    if (items) throw invalid("重命名分组时不能同时修改成员");
    await u.bot.renameBotFolder(home, id, name);
    res.json(success(null));
    return;
  }
  if (!items) throw invalid("新建分组需要至少一位成员");
  const bots = await u.bot.listBots(home);
  if (new Set(items).size !== items.length || items.some(file => !bots.some(bot => bot.file === file))) {
    throw invalid("分组成员必须是不重复的已有 Coda，请刷新后重试");
  }
  res.json(success(await u.bot.createBotFolder(home, name, items)));
});
