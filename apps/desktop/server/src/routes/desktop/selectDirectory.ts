import { realpath } from "@coda/file";
import { Router } from "express";
import u from "@/utils";
import { getRuntimePlatform } from "@/lib/platform";
import { success } from "@/lib/responseFormat";

const router = Router();

export default router.post("/", async (req, res) => {
  const desktop = u.desktop.getDesktopRuntime(req);
  if (typeof desktop?.selectDirectory !== "function") {
    if (!getRuntimePlatform().nativeDevelopment) throw Object.assign(new Error("当前宿主不支持选择本机目录"), { status: 404 });
    return res.json(success({ directory: await u.workspace.selectDevelopmentDirectory() }));
  }
  const selected = await desktop.selectDirectory();
  const directory = selected ? await realpath(selected) : null;
  res.json(success({ directory }));
});
