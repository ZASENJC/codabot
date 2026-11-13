// ACT: 只声明用到的 D1 与限流接口，不引入整份 Workers 生成类型；用到更多接口时改用 `wrangler types`。
export interface D1Result<T> { results: T[]; meta: { changes: number } }
export interface D1PreparedStatement {
  bind(...values: unknown[]): D1PreparedStatement;
  run(): Promise<D1Result<Record<string, unknown>>>;
  all<T = Record<string, unknown>>(): Promise<D1Result<T>>;
  first<T = Record<string, unknown>>(): Promise<T | null>;
}
export interface D1Database {
  prepare(query: string): D1PreparedStatement;
  batch<T = Record<string, unknown>>(statements: D1PreparedStatement[]): Promise<D1Result<T>[]>;
}
export interface RateLimit { limit(options: { key: string }): Promise<{ success: boolean }> }
export interface ExecutionContext { waitUntil(promise: Promise<unknown>): void }
export interface Env {
  DB: D1Database;
  IP_LIMIT: RateLimit;
  // 建 issue 的仓库，形如 owner/name，写在 wrangler.jsonc 的 vars 里。
  GITHUB_REPOSITORY: string;
  // 对外可访问的反馈服务根地址，默认 https://feedback.codabot.app。
  PUBLIC_ORIGIN?: string;
  // 只授予该仓库 Issues 读写的细粒度令牌，用 `wrangler secret put GITHUB_TOKEN` 写入；未配置时反馈只入库。
  GITHUB_TOKEN?: string;
}
