import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import { getRuntimePlatform } from "@/lib/platform";

// 向已创建的群聊新增成员（必须是已存在的单个 Coda，群成员总数最多 12 位）。
const inputSchema = z.object({
  file: u.bot.botFileSchema,
  members: z.array(u.bot.botFileSchema).min(1).max(u.bot.maxGroupMembers),
});

export default Router().post("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  if (getRuntimePlatform().mobile) {
    throw Object.assign(new Error("手机首版只支持独立聊天，群聊协作请在电脑端使用"), { status: 403 });
  }
  const { file, members } = inputSchema.parse(req.body);
  const home = await u.bot.botHome();
  const { bot, bots } = await u.bot.findBot(home, file);
  if (!bot.members) {
    throw Object.assign(new Error("只有已创建的群聊才能新增成员"), { status: 400 });
  }
  const validSingleFiles = new Set(bots.filter(item => !item.members).map(item => item.file));
  await u.bot.addBotGroupMembers(home, file, members, validSingleFiles);
  res.json(success((await u.bot.findBot(home, file)).bot));
});
