import express from "express";
import { resolve } from "node:path";
import type { Request, Response, NextFunction } from "express";
import { getRuntimePlatform } from "@coda/server-kit/platform";
import buildRoute from "./core";
import { errorFromCause } from "./lib/responseFormat";
import { languageRequest } from "./lib/i18n";
import { setPluginRoots } from "./utils/plugins";

const webWorkbenchPaths = ["/api/settings", "/api/nodes", "/api/ext", "/api/ai"];

// 轻量端多用户后端：/api/cloud 与线上 Web 工作台沿用的桌面接口子集；不加载本机文件系统、插件安装与 Agent 本机工具。
export async function createApp({
  dataDirectory,
  appVersion = "",
  webRoot,
  nodesRoot = "",
  extRoot = "",
}: {
  dataDirectory: string;
  appVersion?: string;
  // 线上 Web 工作台构建目录（apps/desktop/web 的 web 模式产物）。
  webRoot?: string;
  // 内置节点与文件扩展的构建目录，线上 Web 只读提供。
  nodesRoot?: string;
  extRoot?: string;
}) {
  setPluginRoots({ nodes: nodesRoot, ext: extRoot });
  // conf 与云端数据库由下方动态加载，必须先确定整个进程共用的数据目录。
  process.env.CODA_DATA_DIR = resolve(dataDirectory);
  const app = express();
  app.locals.appVersion = appVersion;
  const { initialize } = await import("./utils/cloud");
  const runtime = await initialize(app, { dataDirectory });
  app.use(languageRequest);
  // 接力模式下页面与接口转给所选桌面，必须在请求体解析与静态资源之前，保留原始请求体。
  app.use(runtime.relayProxy);
  // 上传成功、失败和鉴权错误都关闭连接，避免未消费的尾随字节被当成同一连接的下一请求。
  app.use("/api/cloud/assets/upload", (_req, res, next) => {
    res.set("Connection", "close");
    next();
  });
  app.use("/api/cloud", runtime.middleware);
  // 线上 Web 工作台沿用桌面前端的接口地址，经同一套登录与身份校验。
  for (const path of webWorkbenchPaths) app.use(path, runtime.middleware);
  app.use("/api/ai/generate", express.json({ limit: "10mb" }));
  app.use("/api/cloud/ai/generate", express.json({ limit: "40mb" }));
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
