import { assertHttpsOrLoopbackOrigin } from "@coda/server-kit/net";
import type { SsoDatabase } from "@/utils/sso/database";

// 跨端接力的链路：server 为 Web 工作台服务器原生中继，worker 为 Cloudflare Workers 中继。由管理员在后台切换，未配置时为 server。
export type RelayRoute = { mode: "server" | "worker"; workerOrigin: string };

export async function readRelayRoute(sql: SsoDatabase["sql"]): Promise<RelayRoute> {
  const rows = await sql`SELECT "value" FROM "ssoConfig" WHERE "key" = 'relay'` as { value: Partial<RelayRoute> }[];
  const value = rows[0]?.value;
  const workerOrigin = typeof value?.workerOrigin === "string" ? value.workerOrigin : "";
  return { mode: value?.mode === "worker" && workerOrigin ? "worker" : "server", workerOrigin };
}

export function normalizeWorkerOrigin(raw: string) {
  if (!raw) return "";
  try { return assertHttpsOrLoopbackOrigin(raw, "Worker 中继地址").origin; }
  catch (error) { throw Object.assign(error instanceof Error ? error : new Error("Worker 中继地址无效"), { status: 400 }); }
}
