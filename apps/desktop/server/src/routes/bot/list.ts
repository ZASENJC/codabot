import { Router } from "express";
import { join } from "node:path";
import { stat } from "@coda/file";
import u from "@/utils";
import { success } from "@/lib/responseFormat";

// bot、群聊与分组：名称、最近一条消息、是否正在回复、启动推荐与例行任务；页面轮询它显示后台进展。
export default Router().get("/", async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const home = await u.bot.botHome();
  // 默认 Coda 首次使用时在这里创建（页面进入 Coda 后立即读列表），被外部删掉时也在这里补回。
  await u.bot.ensureDefaultBot(home);
  const [bots, registry] = await Promise.all([u.bot.listBots(home), u.bot.readBotRegistry(home)]);
  // 未核验同账号身份的配对设备只看到卡牌基础信息：丢弃主人的最近消息、例行任务、工作区、插件与人设，状态改用 sessions/devices/<botFile>；
  // 同账号接力已核验本人身份，返回桌面主会话的真实摘要与预览。配置修改入口本身仍由请求层拦截。
  const visible = u.mobileLink.isIsolatedDeviceRequest(req)
    ? await Promise.all(bots.map(async bot => {
        const thread = join(home, ".agent", "sessions", u.bot.restrictedThreadName(bot.file));
        const info = await stat(thread).catch(() => undefined);
        return {
          file: bot.file, storeId: bot.storeId, name: bot.name, preview: "", modified: info ? info.mtime.toISOString() : bot.modified,
          running: Boolean(u.agent.getActiveAgentSession(thread)), timers: [], members: bot.members,
          isDefault: bot.isDefault, avatar: bot.avatar, preset: bot.preset, intro: bot.intro,
        };
      }))
    : bots;
  const files = visible.map(bot => bot.file);
  const folders = u.bot.visibleFolders(registry.folders, files);
  const dockOrder = u.bot.visibleDockOrder(registry.dockOrder, folders, files);
  res.set("Cache-Control", "no-store").json(success({ bots: visible, folders, dockOrder }));
});
