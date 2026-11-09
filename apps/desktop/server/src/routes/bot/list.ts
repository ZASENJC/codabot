import { Router } from "express";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

// bot、群聊与分组：名称、最近一条消息、是否正在回复、启动推荐与例行任务；页面轮询它显示后台进展。
export default Router().get("/", async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const home = await u.bot.botHome();
  // 默认 Coda 首次使用时在这里创建（页面进入 Coda 后立即读列表），被外部删掉时也在这里补回。
  await u.bot.ensureDefaultBot(home);
  const [bots, registry] = await Promise.all([u.bot.listBots(home), u.bot.readBotRegistry(home)]);
  const files = bots.map(bot => bot.file);
  const folders = u.bot.visibleFolders(registry.folders, files);
  const dockOrder = u.bot.visibleDockOrder(registry.dockOrder, folders, files);
  res.set("Cache-Control", "no-store").json(success({ bots, folders, dockOrder }));
});
