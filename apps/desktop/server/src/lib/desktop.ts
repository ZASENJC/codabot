import type { Request, Response, NextFunction } from "express";
import { error } from "@/lib/responseFormat";
import { getRuntimePlatform } from "@/lib/platform";

export default function desktopRequest(req: Request, res: Response, next: NextFunction) {
  const isAccountOrCloud = req.path.startsWith("/account/") || req.path.startsWith("/cloud/");
  const platform = getRuntimePlatform();
  const isServerDesktopRoute = isAccountOrCloud || req.path.startsWith("/relay/") || req.path.startsWith("/providers/");
  const mobileAccount = platform.mobile && (isAccountOrCloud || req.path.startsWith("/providers/"));
  if (!req.app.locals.desktop && !(isServerDesktopRoute && !platform.mobile) && !mobileAccount) {
    return res.status(404).json(error("此接口仅在本机客户端中可用", null, 404));
  }
  if (req.method !== "POST") return next();
  const localOrigin = `http://${req.get("host")}`;
  const origin = req.get("origin");
  // ACT: WebView2 可能省略 Origin；仅缺失时使用带路径分隔符的同源 Referer。
  const isSameOrigin = origin === undefined ? req.get("referer")?.startsWith(`${localOrigin}/`) : origin === localOrigin;
  if (!["127.0.0.1", "localhost", "[::1]"].includes(req.hostname) || !isSameOrigin || req.get("x-coda-desktop") !== "1") {
    return res.status(403).json(error("仅允许本机客户端页面发起操作。", null, 403));
  }
  next();
}
