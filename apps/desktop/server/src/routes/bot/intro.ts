import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

// 按 bot 名称生成开场白与启动推荐，保存后返回；失败时页面可重试。
const inputSchema = z.object({ file: u.bot.botFileSchema, modelId: z.string().min(1).max(256) });

export default Router().post("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const { file, modelId } = inputSchema.parse(req.body);
  const home = await u.bot.botHome();
  const { bot, bots } = await u.bot.findBot(home, file);
  if (bot.isDefault) throw Object.assign(new Error("默认 Coda 的开场推荐是固定的"), { status: 400 });
  const members = bot.members && bots.filter(item => bot.members!.includes(item.file)).map(item => item.name);
  const controller = new AbortController();
  const abort = () => controller.abort();
  res.once("close", abort);
  try {
    const intro = await u.bot.generateBotIntro(home, modelId, bot.name, members, controller.signal);
    await u.bot.updateBotRegistry(home, registry => {
      registry.bots[file] = { ...registry.bots[file] ?? { timers: [] }, intro };
    });
    res.json(success(intro));
  } finally {
    res.off("close", abort);
  }
});
