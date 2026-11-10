import { stat } from "@coda/file";
import { spawn } from "node:child_process";
import { extname, resolve } from "node:path";
import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import { getRuntimePlatform } from "@/lib/platform";

const blockedExtensions = new Set([
  ".exe", ".bat", ".cmd", ".com", ".msi", ".scr", ".pif",
  ".vbs", ".vbe", ".js", ".jse", ".wsf", ".wsh", ".ps1", ".psm1",
  ".reg", ".hta", ".cpl", ".msc", ".jar",
  ".app", ".command", ".tool", ".workflow", ".action", ".pkg", ".dmg",
  ".sh", ".bash", ".zsh", ".csh", ".ksh", ".run", ".bin", ".appimage", ".desktop",
  ".py", ".pyw", ".rb", ".pl",
]);

const router = Router();

export default router.post("/", validateFields({ directory: z.string().min(1).max(4096), path: z.string().max(4096) }), async (req, res) => {
  const desktop = u.desktop.getDesktopRuntime(req);
  const native = !!desktop || getRuntimePlatform().nativeDevelopment;
  if (!native || !u.workspace.isLocalWorkspaceRequest(req)) {
    throw Object.assign(new Error("仅支持桌面客户端或本机开发页面直接打开文件"), { status: 403 });
  }
  const { path } = await u.workspaceFile.resolveWorkspaceFile(req, req.body.directory, req.body.path);
  await stat(path);
  const ext = extname(path).toLowerCase();
  if (ext && blockedExtensions.has(ext)) {
    throw Object.assign(new Error("为保障安全，可执行程序或脚本文件不支持直接运行，请右键选择在文件夹中打开"), { status: 403 });
  }
  if (desktop) {
    if (!desktop.openPath(path)) {
      throw Object.assign(new Error("无法使用默认应用打开此文件"), { status: 500 });
    }
  } else {
    const child = process.platform === "win32"
      ? spawn(resolve(process.env.WINDIR ?? "C:\\Windows", "explorer.exe"), [path], { windowsHide: true, stdio: "ignore" })
      : process.platform === "darwin"
        ? spawn("/usr/bin/open", [path], { stdio: "ignore" })
        : spawn("xdg-open", [path], { stdio: "ignore" });
    await new Promise<void>((resolveSpawn, reject) => {
      child.once("error", reject);
      child.once("spawn", resolveSpawn);
    });
    child.unref();
  }
  res.json(success());
});
