// ACT: 只声明用到的 D1、限流与缓存接口，避免为两个文件引入 600 KB 的生成类型；用到更多接口时改用 `wrangler types`。
export interface D1PreparedStatement {
  bind(...values: unknown[]): D1PreparedStatement;
  run(): Promise<{ meta: { changes: number } }>;
  all<T = Record<string, unknown>>(): Promise<{ results: T[] }>;
}
export interface D1Database {
  prepare(query: string): D1PreparedStatement;
  batch(statements: D1PreparedStatement[]): Promise<{ results: Record<string, unknown>[] }[]>;
}
export interface RateLimit { limit(options: { key: string }): Promise<{ success: boolean }> }
export interface ExecutionContext { waitUntil(promise: Promise<unknown>): void }
export interface Env {
  DB: D1Database;
  SESSION_LIMIT: RateLimit;
  IP_LIMIT: RateLimit;
  // 管理后台统计接口的共享密钥，与 SSO 的 CODA_TELEMETRY_STATS_SECRET 相同；用 `wrangler secret put STATS_SECRET` 写入。
  STATS_SECRET?: string;
}

declare global {
  interface CacheStorage { readonly default: Cache }
}
