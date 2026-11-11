import express from "express";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { createInterface } from "node:readline";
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
// 自动同步主工作区会重启手机入口：本机仍有回复或媒体任务时不切换；预留期间拒绝新任务，请求结束即释放（已切换时接口已转发到远端）。
// 活动计数须在 createApp() 设置数据目录后才能加载，加载前视为忙碌。
let countActivity = () => 1;
let switching = false;
const connection = await createRemoteConnection(directory, {
  deviceName: process.env.CODA_MOBILE_DEVICE_NAME || "Coda Bot Android", appVersion: config.app.version,
  reserveSwitch: () => !switching && countActivity() === 0 && (switching = true),
  releaseSwitch: () => { switching = false; },
});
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

// 安卓没有更新清单：官网按 R2 里的 APK 文件名给出最新版本，更新说明由发布脚本以同名 .md 放在 APK 旁。
// 页面每次启动查询一次；只读公开地址，不带凭据、不跟随重定向。ACT: 地址与官网下载页一致写死，换域名时同步修改。
const latestReleaseUrl = "https://codabot.app/api/latest";
const releaseBaseUrl = "https://dl.codabot.app/desktop/";
const releaseVersion = /^\d+\.\d+\.\d+(?:-(?:dev|alpha|beta|rc)\.[1-9]\d*)?$/;
const isNewerVersion = (left: string, right: string) => Bun.semver.order(left.replace("-dev.", "-0."), right.replace("-dev.", "-0.")) > 0;
const maxReleaseBytes = 64 * 1024;
async function readPublicText(url: string): Promise<string | undefined> {
  const response = await fetch(url, { redirect: "error", signal: AbortSignal.timeout(10_000) });
  if (response.status === 404) { await response.body?.cancel(); return undefined; }
  if (!response.ok) { await response.body?.cancel(); throw new Error(`HTTP ${response.status}`); }
  if (Number(response.headers.get("content-length")) > maxReleaseBytes) { await response.body?.cancel(); throw new Error("响应过大"); }
  // 边读边计字节，超限立即取消，不先整体缓冲。
  const chunks: Uint8Array[] = [];
  let size = 0;
  for await (const chunk of response.body ?? []) {
    size += chunk.byteLength;
    if (size > maxReleaseBytes) { await response.body?.cancel(); throw new Error("响应过大"); }
    chunks.push(chunk);
  }
  return new TextDecoder().decode(Buffer.concat(chunks, size));
}
app.get("/api/mobile/update", async (_request, response) => {
  const current = config.app.version;
  let latest: { version?: unknown; size?: unknown; uploaded?: unknown } | undefined;
  try {
    latest = (JSON.parse(await readPublicText(latestReleaseUrl) ?? "{}") as { platforms?: { androidArm64?: typeof latest } }).platforms?.androidArm64;
  } catch (error) {
    console.warn("检查安卓更新失败", error instanceof Error ? error.message : error);
    response.status(503).json({ message: translateMessage("暂时无法检查更新，请稍后再试") });
    return;
  }
  const version = latest?.version;
  if (typeof version !== "string" || !releaseVersion.test(version) || !releaseVersion.test(current) || !isNewerVersion(version, current)) {
    response.json({ current, available: false });
    return;
  }
  const notes = await readPublicText(`${releaseBaseUrl}coda-${version}-android-arm64.md`).catch(() => undefined);
  response.json({
    current, available: true, version,
    size: typeof latest?.size === "number" ? latest.size : null,
    uploaded: typeof latest?.uploaded === "string" ? latest.uploaded : null,
    url: `${releaseBaseUrl}coda-${version}-android-arm64.apk`,
    notes: notes ?? "",
  });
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

// 只在原生宿主安装握手，源码 dev 不依赖 stdin；任务入口在第一个 await 前取得共享请求租约。
const { countBackgroundActivity, setBackgroundActivityHost } = await import("@coda/server/activity");
countActivity = countBackgroundActivity;
let acceptingWork = false;
let lifecycleRevision = 0;
let idleRevision = -1;
let reportedActivity = -1;
let preparationId = 0;
const preparations = new Map<number, (ready: boolean) => void>();
const reportActivity = () => {
  const count = countBackgroundActivity();
  if (count !== reportedActivity) {
    reportedActivity = count;
    console.log(`CODA_MOBILE_ACTIVITY=${count}`);
  }
  // 入口已关闭且本事件循环内的准备/运行计数同时归零，才允许原生停止；旧的计数 0 没有退出权限。
  if (!acceptingWork && lifecycleRevision > 0 && count === 0 && idleRevision !== lifecycleRevision) {
    idleRevision = lifecycleRevision;
    console.log(`CODA_MOBILE_IDLE=${lifecycleRevision}`);
  }
};
if (process.env.CODA_MOBILE_NATIVE === "1") {
  setBackgroundActivityHost({
    changed: reportActivity,
    async acquire() {
      if (!acceptingWork) throw Object.assign(new Error("应用正在关闭，请回到应用后重试"), { status: 503 });
      // 已进入本机路由、尚未取得租约的旧请求也要拦下：切换已保存（connection.remote）后不再启动本机任务。
      if (switching || connection.remote) throw Object.assign(new Error("正在切换设备连接，请稍后重试"), { status: 503 });
      const id = ++preparationId;
      await new Promise<void>((resolve, reject) => {
        const timeout = setTimeout(() => finish(false), 5000);
        const finish = (ready: boolean) => {
          clearTimeout(timeout);
          preparations.delete(id);
          if (ready) resolve();
          else reject(Object.assign(new Error("无法确认安卓后台服务，请回到应用后重试"), { status: 503 }));
        };
        preparations.set(id, finish);
        console.log(`CODA_MOBILE_PREPARE=${id}`);
      });
      // 原生确认期间可能已退出；尚未进入业务逻辑时明确拒绝，不启动或取消任何既有任务。
      if (!acceptingWork) throw Object.assign(new Error("应用正在关闭，请回到应用后重试"), { status: 503 });
      if (switching || connection.remote) throw Object.assign(new Error("正在切换设备连接，请稍后重试"), { status: 503 });
    },
  });
  createInterface({ input: process.stdin }).on("line", line => {
    try {
      const value: unknown = JSON.parse(line);
      if (!value || typeof value !== "object") return;
      const control = value as { type?: unknown; revision?: unknown; attached?: unknown; id?: unknown; ready?: unknown };
      if (control.type === "lifecycle" && typeof control.revision === "number" && Number.isSafeInteger(control.revision)
        && control.revision > lifecycleRevision && typeof control.attached === "boolean") {
        lifecycleRevision = control.revision;
        acceptingWork = control.attached;
        reportActivity();
      } else if (control.type === "prepared" && typeof control.id === "number" && typeof control.ready === "boolean") {
        preparations.get(control.id)?.(control.ready);
      }
    } catch (error) { console.error("安卓生命周期消息无效", error); }
  }).on("close", () => {
    acceptingWork = false;
    for (const finish of preparations.values()) finish(false);
    console.error("安卓生命周期通道已关闭，拒绝启动新任务");
  }).on("error", error => {
    acceptingWork = false;
    for (const finish of preparations.values()) finish(false);
    console.error("安卓生命周期通道失败，拒绝启动新任务", error);
  });
}

const server = app.listen(0, "127.0.0.1");
await once(server, "listening");
const address = server.address();
if (!address || typeof address === "string") throw new Error("无法获取本地服务端口");
origin = `http://127.0.0.1:${address.port}`;
console.log(`CODA_MOBILE_URL=${origin}/?token=${token}`);
reportActivity();
// 轮询只用于异步任务完成后的通知/排空，不参与任务启动与是否安全退出的判断。
setInterval(reportActivity, 1000);
server.on("error", error => { console.error(error); process.exit(1); });
process.on("SIGTERM", () => { connection.stop(); server.close(() => process.exit(0)); });
