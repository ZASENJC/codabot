import { resolve } from "node:path";
import { readdir, readFile } from "@coda/file";
import { createSsoDatabase as connectSsoDatabase, type SsoMigration } from "@coda/sso-data/database";

export { lockSessionGraph, lockUserGraph, type SsoDatabase } from "@coda/sso-data/database";

export { createSafeOutboundFetch, isPrivateOrReservedIp } from "@coda/identity/oidc";

export { assertHttpsOrLoopbackOrigin } from "@coda/server-kit/net";

async function loadMigrationFiles(): Promise<SsoMigration[]> {
  const fromSource = import.meta.path.endsWith(".ts");
  const dir = resolve(import.meta.dirname, fromSource ? "../../migrations" : "./migrations");
  const entries = (await readdir(dir)).filter(name => /^m(\d{3})[A-Za-z0-9]+\.sql$/.test(name)).sort((a, b) => a.localeCompare(b));
  if (!entries.length) throw new Error("未找到任何 SQL 迁移文件");
  const list: SsoMigration[] = [];
  for (const file of entries) {
    const match = /^m(\d{3})([A-Za-z0-9]+)\.sql$/.exec(file)!;
    const id = Number(match[1]);
    const name = file.replace(/\.sql$/, "");
    const sqlText = await readFile(resolve(dir, file), "utf8");
    list.push({ id, name, sql: sqlText });
  }
  return list;
}

// 数据库结构由 SSO 负责：每次启动先执行迁移与初始化，网关进程只连接已初始化的库。
export async function createSsoDatabase(input: { databaseUrl: string; secret: string; ssoOrigin: string }) {
  return connectSsoDatabase({ ...input, migrations: await loadMigrationFiles() });
}
