import { resolve } from "node:path";
import { createApp } from "./app";
import type { CloudRuntime } from "./utils/cloud";
import config from "../../../../electrobun.config";

const startTime = Date.now();
const port = Number(process.env.CODA_SERVER_PORT || 3000);
if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error("CODA_SERVER_PORT 必须是 1–65535 之间的整数");
// 源码位于 apps/lite/server/src，生产构建位于 build/liteServer，均从文件位置定位根目录。
const fromSource = import.meta.path.endsWith(".ts");
const appDirectory = resolve(import.meta.dirname, fromSource ? "../../../.." : "../..");
const app = await createApp({
  dataDirectory: process.env.CODA_DATA_DIR ?? resolve(appDirectory, "data"),
  webRoot: resolve(appDirectory, "build/webWorkbench"),
  nodesRoot: resolve(appDirectory, "build/nodes"),
  extRoot: resolve(appDirectory, "build/ext"),
  appVersion: config.app.version,
}).catch(() => {
  console.error("云端服务启动失败");
  process.exit(1);
});
const server = app.listen(port, process.env.CODA_SERVER_HOST || "0.0.0.0", (error?: Error) => {
  if (error) throw error;
  console.log(`[轻量端服务启动成功]: http://localhost:${port}`);
  console.log(`[启动耗时]: ${(Date.now() - startTime).toFixed(2)}ms`);
});
// 桌面接力长连接（WebSocket）挂在同一监听端口上。
(app.locals.cloudRuntime as CloudRuntime).relay.attach(server);
// 反向代理复用上游长连接；Bun 默认 5 秒关闭空闲连接，代理恰好复用时会得到 EOF（POST/PUT 无法重试）。空闲保持须长于代理侧。
server.keepAliveTimeout = 120_000;
