// 基于 D1 rateLimits 表的限频与可信客户端 IP 提取（严格仅采信 CF-Connecting-IP）。

import type { D1Database } from "./workerTypes";

export interface RateLimitResult {
  allowed: boolean;
  count: number;
  resetAt: number;
}

export function extractClientIp(request: Request): string {
  const cfIp = request.headers.get("CF-Connecting-IP")?.trim();
  if (cfIp) {
    return cfIp.slice(0, 64);
  }
  try {
    const hostname = new URL(request.url).hostname.toLowerCase();
    if (hostname === "127.0.0.1" || hostname === "localhost" || hostname === "::1" || hostname === "[::1]") {
      return "local-dev";
    }
  } catch {
    // 忽略无效 URL 解析
  }
  return "unknown";
}

export async function checkRateLimit(
  db: D1Database,
  bucketKey: string,
  limit: number,
  windowMs: number,
  now = Date.now(),
): Promise<RateLimitResult> {
  const nextReset = now + windowMs;
  const row = await db
    .prepare(
      `INSERT INTO rateLimits (bucketKey, count, resetAt)
       VALUES (?1, 1, ?2)
       ON CONFLICT(bucketKey) DO UPDATE SET
         count = CASE WHEN rateLimits.resetAt <= ?3 THEN 1 ELSE rateLimits.count + 1 END,
         resetAt = CASE WHEN rateLimits.resetAt <= ?3 THEN ?2 ELSE rateLimits.resetAt END
       RETURNING count, resetAt`,
    )
    .bind(bucketKey, nextReset, now)
    .first<{ count: number; resetAt: number }>();

  const count = row?.count ?? 1;
  const resetAt = row?.resetAt ?? nextReset;
  return {
    allowed: count <= limit,
    count,
    resetAt,
  };
}
