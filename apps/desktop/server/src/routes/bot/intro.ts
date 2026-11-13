import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { translateError, translateMessage } from "@/lib/i18n";

// 按 bot 名称生成开场白与启动推荐，以 NDJSON 流返回：text 是模型的文本增量，intro 是校验并保存后的结果，最后是 done 或 error。
// bot 不存在、默认 Coda 等开始前的错误照常以 JSON 返回；失败时页面可重试。
const inputSchema = z.object({ file: u.bot.botFileSchema, modelId: z.string().min(1).max(256) });

export default Router().post("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const { file, modelId } = inputSchema.parse(req.body);
  const home = await u.bot.botHome();
  const { bot, bots } = await u.bot.findBot(home, file);
  if (bot.isDefault) throw Object.assign(new Error("默认 Coda 的开场推荐是固定的"), { status: 400 });
  const members = bot.members && bots.filter(item => bot.members!.includes(item.file)).map(item => item.name);
  res.set({ "Content-Type": "application/x-ndjson; charset=utf-8", "Cache-Control": "no-cache, no-transform", "X-Accel-Buffering": "no" });
  res.flushHeaders();
  const send = (event: object) => { if (!res.destroyed && !res.writableEnded) res.write(`${JSON.stringify(event)}\n`); };
  const controller = new AbortController();
  const abort = () => controller.abort();
  res.once("close", abort);
  const personaSnapshot = bot.persona;
  const existingFiles = new Set(bots.map(item => item.file));
  const membersSnapshot = bot.members?.join(",") ?? "";
  try {
    const effectiveModel = await u.bot.resolveRunnableBotModelConfig(home, { modelId }, controller.signal);
    const intro = await u.bot.generateBotIntro(home, effectiveModel.modelId, bot.name, members, controller.signal, delta => send({ type: "text", delta }), personaSnapshot);
    await u.bot.updateBotRegistry(home, registry => {
      const current = registry.bots[file] ?? { timers: [] };
      if ((current.persona ?? undefined) !== (personaSnapshot ?? undefined)) return;
      const currentMembers = current.members?.filter(member => existingFiles.has(member)).join(",") ?? "";
      if (currentMembers !== membersSnapshot) return;
      registry.bots[file] = { ...current, intro };
    });
    send({ type: "intro", ...intro });
    send({ type: "done" });
  } catch (error) {
    send({ type: "error", message: error instanceof Error ? translateError(error) : translateMessage("生成启动推荐失败，请重试") });
  } finally {
    res.off("close", abort);
    res.end();
  }
});
