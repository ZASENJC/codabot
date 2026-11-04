import { formatSafeErrorSummary } from "@coda/server-kit/response";
import { createApp } from "./app";

const startTime = Date.now();
const port = Number(process.env.CODA_GATEWAY_PORT || 3020);
if (!Number.isInteger(port) || port < 1 || port > 65535) {
  throw new Error("CODA_GATEWAY_PORT 必须是 1–65535 之间的整数");
}
const { app, gateway } = await createApp().catch((error: unknown) => {
  console.error("模型网关启动失败", (error as Error)?.message ?? error);
  process.exit(1);
});

// 状态未知的计费记录每分钟对账一次；reconcile 自身保证同一时刻只有一轮在跑。
const runReconcile = () => gateway.reconcile().catch(error => console.error("网关对账失败", formatSafeErrorSummary(error)));
setInterval(runReconcile, 60_000).unref();
void runReconcile();

const server = app.listen(port, process.env.CODA_GATEWAY_HOST || "0.0.0.0", (error?: Error) => {
  if (error) throw error;
  console.log(`[模型网关启动成功]: http://localhost:${port}`);
  console.log(`[启动耗时]: ${(Date.now() - startTime).toFixed(2)}ms`);
});
// 反向代理复用上游长连接；Bun 默认 5 秒关闭空闲连接，代理恰好复用时会得到 EOF（POST 无法重试）。空闲保持须长于代理侧。
server.keepAliveTimeout = 120_000;
