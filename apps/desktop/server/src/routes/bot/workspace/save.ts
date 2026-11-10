import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

// 设定绑定或解绑单个 Coda 的默认文件夹工作区（directory 为空或 null 时解绑，恢复默认 ~/.coda/cd-<uuid>）。
const inputSchema = z.object({
  file: u.bot.botFileSchema,
  directory: z.string().trim().max(4096).nullable().optional(),
});

export default Router().post("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const { file, directory } = inputSchema.parse(req.body);
  const home = await u.bot.botHome();
  const { bot } = await u.bot.findBot(home, file);
  if (bot.members) throw Object.assign(new Error("群聊主持不直接绑定工作区，请为群成员分别设置"), { status: 400 });
  const normalized = await u.bot.normalizeBotWorkspace(
    home,
    file,
    directory ? u.bot.expandTildeDirectory(directory) : null,
    target => u.workspace.resolveWorkspace(req, target),
  );
  await u.bot.saveBotWorkspace(home, file, normalized);
  res.json(success((await u.bot.findBot(home, file)).bot));
});
