import { stat } from "@coda/file";
import { spawn } from "node:child_process";
import { extname, resolve } from "node:path";
import { Router } from "express";
import { z } from "zod";
import u from "@/utils";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import { getRuntimePlatform } from "@/lib/platform";

// 只把已知文档和媒体交给系统关联程序；快捷方式、脚本、无后缀及未知类型只能在文件夹中显示。
const documentExtensions = new Set([
  ".txt", ".md", ".markdown", ".json", ".csv", ".tsv", ".log", ".pdf",
  ".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif", ".bmp", ".tif", ".tiff", ".ico",
  ".mp3", ".wav", ".flac", ".ogg", ".m4a", ".aac", ".opus",
  ".mp4", ".m4v", ".mov", ".webm", ".mkv", ".avi", ".srt", ".vtt",
  ".docx", ".xlsx", ".pptx", ".odt", ".ods", ".odp",
]);

const router = Router();

export default router.post("/", validateFields({ directory: z.string().min(1).max(4096), path: z.string().max(4096) }), async (req, res) => {
  const desktop = u.desktop.getDesktopRuntime(req);
  const hasNativeMethod = typeof desktop?.openPath === "function";
  const native = hasNativeMethod || getRuntimePlatform().nativeDevelopment;
  if (!native || !u.workspace.isLocalWorkspaceRequest(req)) {
    throw Object.assign(new Error("仅支持桌面客户端或本机开发页面直接打开文件"), { status: 403 });
  }
  const { path } = await u.workspaceFile.resolveWorkspaceFile(req, req.body.directory, req.body.path);
  const info = await stat(path);
  const ext = extname(path).toLowerCase();
  if (!info.isFile() || !documentExtensions.has(ext) || (process.platform !== "win32" && (info.mode & 0o111) !== 0)) {
    throw Object.assign(new Error("此文件类型不支持直接打开，请右键选择在文件夹中打开"), { status: 403 });
  }
  if (hasNativeMethod) {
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
