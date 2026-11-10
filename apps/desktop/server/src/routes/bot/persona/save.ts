import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

// 设置、从角色卡文件导入或重置单个 Coda 的专属角色人设（可选同步改名）。
const inputSchema = z.object({
  file: u.bot.botFileSchema,
  action: z.enum(["set", "import", "reset"]).optional(),
  path: z.string().trim().min(1).max(1024).optional(),
  persona: u.bot.botPersonaSchema.nullable().optional(),
  name: z.string().trim().min(1).max(40).optional(),
  renameToCard: z.boolean().optional(),
});

export default Router().post("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const { file, action, path, persona, name, renameToCard } = inputSchema.parse(req.body);
  const home = await u.bot.botHome();
  const { bot } = await u.bot.findBot(home, file);
  const resolvedAction = action ?? (path ? "import" : persona ? "set" : "reset");
  await u.bot.applyBotPersona(home, bot, {
    action: resolvedAction,
    path,
    persona: persona ?? undefined,
    name,
    renameToCard,
  });
  res.json(success((await u.bot.findBot(home, file)).bot));
});
