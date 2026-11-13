import { Router } from "express";
import { join } from "node:path";
import { z } from "zod";
import u from "@/utils";
import { rm, unlink } from "@coda/file";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

// 删除 bot 或群聊：同时删除会话、专属文件夹（cd-<uuid>）与登记的启动推荐、例行任务和分组位置；正在回复时拒绝；默认 Coda 无法删除。
const inputSchema = z.object({ file: u.bot.botFileSchema });

export default Router().delete("/", validateFields(inputSchema.shape), async (req, res) => {
  u.mcpControl.assertAppRequest(req);
  const { file } = inputSchema.parse(req.body);
  const home = await u.bot.botHome();
  const { bot } = await u.bot.findBot(home, file);
  if (bot.isDefault) throw Object.assign(new Error("默认 Coda 无法删除"), { status: 403 });
  const { path } = await u.workspaceFile.resolveWorkspacePath(home, `.agent/sessions/${file}`);
  const botDir = join(home, bot.storeId);
  if (u.agent.getActiveAgentSession(path)) throw Object.assign(new Error("它正在回复，请等回复结束后再删除"), { status: 409 });
  // 与运行时持同一把会话文件锁：删除期间新的回复拿不到锁（409），不会在删到一半时加载会话。
  // 先删会话与专属文件夹再清登记；shared/ 与 assets/ 下的共享内容保留。
  const release = u.workspaceFile.lockWorkspaceFiles([path, botDir]);
  try {
    // 群聊的线程、单个 Coda 在各个群里的线程一并删除；线程正在运行时返回 409，会话保持不动。
    await u.bot.removeGroupThreads(home, file);
    await unlink(path);
    await rm(botDir, { recursive: true, force: true });
    // 它自己名下与群聊里的记忆一并删除；主人的记忆保留。
    u.memoryStore.removeMemoryScopes([`agent:${file}`, `room:${file}`]);
    const hasRemainingFish = await u.bot.updateBotRegistry(
      home,
      registry => {
        u.bot.forgetBot(registry, file);
        return Object.values(registry.bots).some(meta => meta.preset === "fish");
      },
      registry => u.bot.pruneUnusedBotAvatars(home, registry),
    );
    if (bot.preset === "fish" || !hasRemainingFish) {
      await u.plugins.setToolEnabled("fishPet", false).catch(() => {});
    }
  } finally {
    release();
  }
  res.json(success(null));
});
