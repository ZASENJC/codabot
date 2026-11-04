import { resolve } from "node:path";
import { createApp } from "./app";
import config from "../../../../electrobun.config";

const startTime = Date.now();
const port = Number(process.env.CODA_SSO_PORT || 3010);
if (!Number.isInteger(port) || port < 1 || port > 65535) {
  throw new Error("CODA_SSO_PORT 必须是 1–65535 之间的整数");
}
const fromSource = import.meta.path.endsWith(".ts");
const appDirectory = resolve(import.meta.dirname, fromSource ? "../../../.." : "../..");
const app = await createApp({
  appVersion: config.app.version,
  ssoWebRoot: resolve(appDirectory, "build/cloudSsoWeb"),
}).catch((error: unknown) => {
  console.error("Cloud SSO 启动失败", (error as Error)?.message ?? error);
  process.exit(1);
});

const server = app.listen(port, process.env.CODA_SSO_HOST || "0.0.0.0", (error?: Error) => {
  if (error) throw error;
  console.log(`[Cloud SSO 启动成功]: http://localhost:${port}`);
  console.log(`[启动耗时]: ${(Date.now() - startTime).toFixed(2)}ms`);
});
// 反向代理复用上游长连接；Bun 默认 5 秒关闭空闲连接，代理恰好复用时会得到 EOF（POST 无法重试）。空闲保持须长于代理侧。
server.keepAliveTimeout = 120_000;
