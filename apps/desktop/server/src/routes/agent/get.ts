import { Router } from "express";
import { relative } from "node:path";
import { realpath } from "@coda/file";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";

export default Router().get("/", validateFields({
  directory: z.string().min(1).max(4096), sessionFile: z.string().regex(/^[\w-]+\.jsonl$/),
}, "query"), async (req, res) => {
  const { directory, sessionFile } = req.query as { directory: string; sessionFile: string };
  const { directory: cwd, path } = await u.workspaceFile.resolveWorkspaceFile(req, directory, `.agent/sessions/${sessionFile}`);
  // 设备互联与 Web 接力读 Coda 家目录时，合法 botFile 透明映射到 sessions/devices/ 独立线程；
  // 响应里的 file 仍是 botFile（线程文件名相同），前端无需改动。其他 home Agent 操作仍由 restrictedDeviceWorkspace 拦截。
  if (u.mobileLink.isMobileLinkRequest(req)) {
    const home = await realpath(u.workspace.botHomeDirectory()).catch(() => undefined);
    if (home && relative(home, cwd) === "") {
      await u.bot.findBot(home, sessionFile);
      const thread = await u.bot.ensureRestrictedThread(home, sessionFile);
      const mapped = await u.workspaceFile.resolveWorkspaceFile(req, directory, `.agent/sessions/${thread}`);
      res.set("Cache-Control", "no-store").json(success(await u.agent.getAgentSession(mapped.directory, mapped.path)));
      return;
    }
  }
  res.set("Cache-Control", "no-store").json(success(await u.agent.getAgentSession(cwd, path)));
});
