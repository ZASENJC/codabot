import express from "express";
import { resolve } from "node:path";
import type { Request, Response, NextFunction } from "express";
import { getRuntimePlatform } from "@coda/server-kit/platform";
import buildRoute from "./core";
import { errorFromCause } from "./lib/responseFormat";
import { languageRequest } from "./lib/i18n";

const webSettingsPaths = ["/api/settings"];

// 轻量端多用户后端：Coda Cloud、跨端接力浏览器入口与线上 Web 用户设置；不加载工作台画布、本机文件系统与 Agent 工具。
export async function createApp({
  dataDirectory,
  appVersion = "",
  webRoot,
}: {
  dataDirectory: string;
  appVersion?: string;
  // 线上 Web 构建目录（apps/desktop/web 的 web 模式产物）。
  webRoot?: string;
}) {
  // conf 与云端数据库由下方动态加载，必须先确定整个进程共用的数据目录。
  process.env.CODA_DATA_DIR = resolve(dataDirectory);
  const app = express();
  app.locals.appVersion = appVersion;
  const { initialize } = await import("./utils/cloud");
  const runtime = await initialize(app, { dataDirectory });
  app.use(languageRequest);
  app.use("/api/cloud", runtime.middleware);
  // 线上 Web 设置沿用桌面前端的接口地址，经同一套登录与身份校验。
  for (const path of webSettingsPaths) app.use(path, runtime.middleware);
  app.use(express.json({ limit: "1mb" }));
  if (getRuntimePlatform().development) await buildRoute();
  const { default: routes } = await import("./router");
  routes(app);
  // 旧轻量页面注册过 Service Worker：返回自我注销脚本，清掉旧缓存后浏览器回到线上 Web 工作台。
  app.get("/cloudServiceWorker.js", (_req, res) => {
    res.set("Cache-Control", "no-store").type("text/javascript")
      .send("self.addEventListener('install',()=>self.skipWaiting());self.addEventListener('activate',e=>e.waitUntil(caches.keys().then(k=>Promise.all(k.map(n=>caches.delete(n)))).then(()=>self.registration.unregister()).then(()=>self.clients.matchAll()).then(c=>c.forEach(x=>x.navigate(x.url)))));");
  });
  if (webRoot) {
    // 线上只提供 Web 工作台构建产物；页面使用 hash 路由，入口只有根路径。
    app.use("/assets", express.static(resolve(webRoot, "assets"), { dotfiles: "deny", immutable: true, maxAge: "1y" }));
    app.get("/", (req, res, next) => {
      res.set("Cache-Control", "no-store");
      if (req.query.relay !== undefined) return void res.redirect(302, "/");
      // 工作树等绝对路径可能包含点号目录段，仅对已知入口文件放开 dotfiles，静态目录仍为 deny。
      res.sendFile(resolve(webRoot, "index.html"), { dotfiles: "allow" }, cause => { if (cause) next(cause); });
    });
    app.use(express.static(webRoot, { dotfiles: "deny", index: false }));
  }
  app.use((cause: unknown, req: Request, res: Response, next: NextFunction) => {
    if (res.headersSent) return next(cause);
    const body = errorFromCause(cause);
    if (body.code >= 500) {
      console.error("云端请求失败", req.method, req.path, body.code);
      body.message = "服务暂时不可用，请稍后再试";
      body.data = null;
    }
    res.status(body.code).json(body);
  });
  return app;
}
