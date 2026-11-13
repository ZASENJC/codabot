import { Router } from "express";
import { z } from "zod";
import { allBotAvatarIds } from "@coda/bot";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

// 设置或重置单个 Coda 的头像（支持内置动态形象、本地图片路径或上传图片 base64）。
const maxAvatarBase64Length = Math.ceil(u.bot.maxBotAvatarBytes / 3) * 4 + 128;

const inputSchema = z.object({
  file: u.bot.botFileSchema,
  action: z.enum(["set", "reset"]).optional(),
  avatar: z.enum(allBotAvatarIds).optional(),
  path: z.string().trim().min(1).max(1024).optional(),
  dataBase64: z.string().trim().min(1).max(maxAvatarBase64Length).optional(),
});

export default Router().post("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const { file, action, avatar, path, dataBase64 } = inputSchema.parse(req.body);
  const home = await u.bot.botHome();
  const { bot } = await u.bot.findBot(home, file);
  const resolvedAction = action ?? (avatar || path || dataBase64 ? "set" : "reset");
  await u.bot.applyBotAvatar(home, bot, {
    action: resolvedAction,
    avatar,
    path,
    dataBase64,
  });
  res.json(success((await u.bot.findBot(home, file)).bot));
});
