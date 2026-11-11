import express from "express";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { resolve } from "node:path";
import { mkdir, readFile, readdir, rm, writeAtomic } from "@coda/file";
import { getMissingBrowserFeatures } from "@coda/web/browserCapabilities";
import { languageRequest, translateError, translateMessage } from "@coda/server-kit/i18n";
import { getRuntimePlatform, setRuntimeHost } from "@coda/server/platform";
import config from "../../../../electrobun.config";

const fromSource = import.meta.path.endsWith(".ts");
const resources = fromSource ? resolve(import.meta.dirname, "../../../../build") : import.meta.dirname;
const directory = resolve(process.env.CODA_MOBILE_DATA_DIR ?? resolve(resources, "mobile/data"));
const exportDirectory = resolve(process.env.TMPDIR ?? resolve(directory, "cache"), "codaExports");
const token = randomUUID();
const exportId = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
const app = express();
let origin = "";

setRuntimeHost("mobile");
process.env.CODA_DATA_DIR = directory;
// 远程连接模块会间接加载 utils/conf，须在设置数据目录后再导入。
const { createRemoteConnection } = await import("@coda/server/remoteConnection");
await mkdir(exportDirectory, { recursive: true });
const connection = await createRemoteConnection(directory, { deviceName: process.env.CODA_MOBILE_DEVICE_NAME || "Coda Bot Android", appVersion: config.app.version });
// ACT: 临时导出不属于项目数据；应用被系统终止后，下次启动清理未完成的导出。
for (const entry of await readdir(exportDirectory, { withFileTypes: true })) {
  if (entry.isFile() && exportId.test(entry.name)) await rm(resolve(exportDirectory, entry.name));
}

app.disable("x-powered-by");
app.use(languageRequest);
app.use((request, response, next) => {
  if (`http://${request.get("host")}` !== origin || (request.get("origin") && request.get("origin") !== origin)) {
    response.sendStatus(403);
    return;
  }
  response.setHeader("Content-Security-Policy", "frame-ancestors 'none'; object-src 'none'; base-uri 'self'");
  response.setHeader("Referrer-Policy", "strict-origin-when-cross-origin");
  response.setHeader("Cache-Control", "no-store");
  // ACT: 一次启动凭据换同源 Cookie，覆盖 Axios、SSE、节点脚本和媒体请求，无须逐个修改前端接口。
  if (request.method === "GET" && request.path === "/" && request.query.token === token) {
    response.cookie("codaMobile", token, { httpOnly: true, sameSite: "strict", path: "/" });
    response.redirect(request.query.probe === "1" ? "/?mobile=1&probe=1" : `/?mobile=1${connection.remote ? "&remote=1" : ""}`);
    return;
  }
  if (!(request.get("cookie") ?? "").split(";").some(value => value.trim() === `codaMobile=${token}`)) {
    response.sendStatus(401);
    return;
  }
  next();
});

app.get("/", (request, response, next) => {
  if (request.query.probe !== "1") {
    if (connection.remote && request.query.remote !== "1") {
      const query = new URLSearchParams(request.originalUrl.split("?")[1]);
      query.set("mobile", "1");
      query.set("remote", "1");
      return void response.redirect(`/?${query}`);
    }
    return next();
  }
  // ACT: 旧内核先执行独立小页面，避免 Vue 或依赖在能力检测前就抛错。
  // 旧内核无法解析检测函数时仍有 ES5 基线结果，原生壳据此提示更新系统 WebView。
  response.type("html").send(`<!doctype html><html><head><meta charset="utf-8"><title>Coda Bot</title></head><body><script>window.codaBrowserProbe={missing:["Browser capability probe"],userAgent:navigator.userAgent};</script><script>window.codaBrowserProbe={missing:(${getMissingBrowserFeatures.toString()})(),userAgent:navigator.userAgent};</script></body></html>`);
});

app.get("/api/mobile/runtime", (_request, response) => {
  response.json({ bun: Bun.version, platform: process.platform, arch: process.arch, environment: getRuntimePlatform() });
});
app.post("/api/mobile/exports", express.raw({ type: "application/octet-stream", limit: "100mb" }), async (request, response) => {
  if (!Buffer.isBuffer(request.body)) {
    response.status(400).json({ message: translateMessage("导出内容必须是文件数据") });
    return;
  }
  const id = randomUUID();
  const path = resolve(exportDirectory, id);
  await writeAtomic(path, request.body, { mode: 0o600 });
  // ACT: 复用现有文件接口的 100 MB 上限；更大导出需改为流式暂存。
  setTimeout(() => { void rm(path, { force: true }).catch(console.error); }, 30 * 60 * 1000).unref();
  response.json({ url: `/api/mobile/exports/${id}` });
});
app.route("/api/mobile/exports/:id")
  .all((request, response, next) => {
    if (!exportId.test(request.params.id)) return void response.sendStatus(400);
    next();
  })
  .get((request, response, next) => {
    response.type("application/octet-stream").sendFile(resolve(exportDirectory, request.params.id), error => {
      if (error) next(error);
    });
  })
  .delete(async (request, response) => {
    await rm(resolve(exportDirectory, request.params.id), { force: true });
    response.sendStatus(204);
  });
app.use("/api/connection", connection.router);

// 首版手机只提供 Coda 界面：已连接电脑时直连代理电脑后端，未连接时使用手机本机已登录账号或已配置供应商的模型对话；
// 「创作」页在 Coda 工作区里提交图片、视频、音乐异步任务，生成结果保存在实际执行的设备上。
app.use((request, response, next) => {
  const path = request.path;
  const supported = /^\/api\/(?:bot(?:\/(?:state|list|create|remove|intro|folder\/(?:save|remove|move)|timer\/(?:save|remove)))?|agent\/(?:get|rename|message|answer)|ai\/models|ai\/media\/(?:models|generate|tasks\/(?:status|list|cancel|recover))|assets\/read|settings\/(?:get|save|personalization\/(?:get|save|clearMemories|embeddingModels))|desktop\/(?:account|providers)\/[^/]+|workspaces\/files\/[^/]+)\/?$/.test(path);
  if ((path.startsWith("/api/") && !supported) || path === "/mcp" || path.startsWith("/mcp/") || path === "/a2a" || path.startsWith("/a2a/")) {
    response.status(403).json({ code: 403, data: null, message: "手机首版仅提供 Coda 聊天" });
    return;
  }
  next();
});
const { createApp } = await import("@coda/server/app");
const coda = await createApp({
  webRoot: resolve(resources, "web"),
  appVersion: config.app.version,
  dataDirectory: directory,
  pluginRevision: fromSource ? undefined : (await readFile(resolve(resources, "revision.txt"), "utf8")).trim(),
});
app.use((request, response, next) => {
  if (!connection.remote) {
    coda(request, response, next);
    return;
  }
  const path = request.path.toLowerCase().replace(/\/$/, "");
  if (!path.startsWith("/api/") && path !== "/api") {
    coda(request, response, next);
    return;
  }
  if (path.startsWith("/api/desktop/account/") || path.startsWith("/api/desktop/providers/")) {
    coda(request, response, next);
    return;
  }
  if (path === "/api/desktop" || path.startsWith("/api/desktop/")) {
    response.status(403).json({ code: 403, data: null, message: translateMessage("请先断开设备连接，再管理本机功能") });
    return;
  }
  connection.proxy!(request, response, next);
});
app.use((error: Error & { status?: number }, _request: express.Request, response: express.Response, next: express.NextFunction) => {
  if (response.headersSent) return next(error);
  console.error(error);
  response.status(error.status ?? 500).json({ message: translateError(error) });
});

const server = app.listen(0, "127.0.0.1");
await once(server, "listening");
const address = server.address();
if (!address || typeof address === "string") throw new Error("无法获取本地服务端口");
origin = `http://127.0.0.1:${address.port}`;
console.log(`CODA_MOBILE_URL=${origin}/?token=${token}`);
// 本机后台工作数（运行中的回复与媒体任务）交给原生壳：大于 0 时保持前台服务，降为 0 且界面已关闭时停止 Bun。
// ACT: 每秒查询一次内存计数，变化时才输出，让原生壳在主人离开应用前进入前台服务（Android 12 起后台不能再启动）；远程模式下工作在电脑上运行，这里始终为 0。
const { countBackgroundActivity } = await import("@coda/server/activity");
let reportedActivity = -1;
const reportActivity = () => {
  const count = countBackgroundActivity();
  if (count === reportedActivity) return;
  reportedActivity = count;
  console.log(`CODA_MOBILE_ACTIVITY=${count}`);
};
reportActivity();
setInterval(reportActivity, 1000);
server.on("error", error => { console.error(error); process.exit(1); });
process.on("SIGTERM", () => { connection.stop(); server.close(() => process.exit(0)); });
