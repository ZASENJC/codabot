import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

// 删除 bot 的例行任务，返回剩余的例行任务。
const inputSchema = z.object({ file: u.bot.botFileSchema, id: u.bot.timerSchema.shape.id });

export default Router().delete("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const { file, id } = inputSchema.parse(req.body);
  res.json(success(await u.bot.removeBotTimer(await u.bot.botHome(), file, id)));
});
