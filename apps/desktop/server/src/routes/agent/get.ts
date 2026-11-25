import { Router } from "express";
import { relative } from "node:path";
import { realpath } from "@coda/file";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

export default Router().get("/", validateFields({
  directory: z.string().min(1).max(4096), sessionFile: z.string().regex(/^[\w-]+\.jsonl$/), leafId: z.string().min(1).max(1024).optional(),
}, "query"), async (req, res) => {
  const { directory, sessionFile, leafId } = req.query as { directory: string; sessionFile: string; leafId?: string };
  const { directory: cwd, path } = await u.workspaceFile.resolveWorkspaceFile(req, directory, `.agent/sessions/${sessionFile}`);
  // 共享连接读 Coda 家目录时先核对顶层合法 botFile（阻止借此读取委派子会话或隐藏会话）；
  // 未核验同账号身份的配对设备透明映射到 sessions/devices/ 独立线程，同账号接力直接读取桌面主会话。
  if (u.mobileLink.isMobileLinkRequest(req)) {
    const home = await realpath(u.workspace.botHomeDirectory()).catch(() => undefined);
    if (home && relative(home, cwd) === "") {
      await u.bot.findBot(home, sessionFile);
      if (u.mobileLink.isPairedDeviceRequest(req)) {
        const thread = await u.bot.ensureRestrictedThread(home, sessionFile);
        const mapped = await u.workspaceFile.resolveWorkspaceFile(req, directory, `.agent/sessions/${thread}`);
        res.set("Cache-Control", "no-store").json(success(await u.agent.getAgentSession(mapped.directory, mapped.path, leafId)));
        return;
      }
    }
  }
  res.set("Cache-Control", "no-store").json(success(await u.agent.getAgentSession(cwd, path, leafId)));
});
