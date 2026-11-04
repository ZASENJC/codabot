import { resolve } from "node:path";
import { createApp } from "./app";
import config from "../../../../electrobun.config";

const startTime = Date.now();
const realPort = Number(process.env.CODA_SERVER_PORT || 3000);
if (!Number.isInteger(realPort) || realPort < 1 || realPort > 65535) throw new Error("CODA_SERVER_PORT 必须是 1–65535 之间的整数");
// 源码位于 apps/desktop/server/src，生产构建位于 build/server，均从文件位置定位根目录。
const fromSource = import.meta.path.endsWith(".ts");
const appDirectory = resolve(import.meta.dirname, fromSource ? "../../../.." : "../..");
const dataDirectory = process.env.CODA_DATA_DIR ?? resolve(appDirectory, "data");
const app = await createApp({
  webRoot: resolve(appDirectory, "build/web"),
  appVersion: config.app.version,
  dataDirectory,
  toolsRoot: resolve(appDirectory, "build/tools"),
  nodesRoot: resolve(appDirectory, "build/nodes"),
  extRoot: resolve(appDirectory, "build/ext"),
  modulesRoot: resolve(appDirectory, "build/modules"),
  // ACT: 暂不安装内置团队，随团队打包一同恢复。
  // agentsRoot: resolve(appDirectory, "build/agents"),
  skillsRoot: resolve(appDirectory, fromSource ? "packages/skills" : "build/skills"),
});
app.listen(realPort, process.env.CODA_SERVER_HOST || "0.0.0.0", async (error?: Error) => {
  if (error) throw error;
  // ACT: 附加服务加载失败只记录日志，不能变成监听后的未处理 rejection，HTTP 路由继续可用。
  const [mcp, mobile, bot] = await Promise.allSettled([import("./utils/mcp/runtime"), import("./utils/mobileLink"), import("./utils/bot/scheduler")]);
  if (bot.status === "fulfilled") bot.value.startBotScheduler();
  else console.error("例行任务调度加载失败：", bot.reason);
  if (mcp.status === "fulfilled") {
    await mcp.value.initializeMcpRuntime(app, `http://127.0.0.1:${realPort}`, resolve(appDirectory, fromSource ? "packages/mcp/src/stdio.ts" : "build/mcp/stdio.js"))
      .catch(error => console.error("MCP 服务启动失败：", error));
  } else console.error("MCP 模块加载失败：", mcp.reason);
  if (mobile.status === "fulfilled") {
    await mobile.value.startMobileLinkRuntime(app).catch(error => console.error("设备互联启动失败：", error));
  } else console.error("设备互联模块加载失败：", mobile.reason);
  console.log(`[服务启动成功]: http://localhost:${realPort}`);
  console.log(`[启动耗时]: ${(Date.now() - startTime).toFixed(2)}ms`);
});
