// 定价同步共享原语：统一管理写锁、目录刷新节奏、租约时长与后台失败观测。
// 供渠道目录（adminCatalogSync）、基础价格（adminPricingSync）、分组密钥（adminGroupKeys）三模块复用，不复制锁与常量。
// 死锁约束：所有写事务统一按 users -> sessions -> pricingSyncState -> channels -> channelCatalogs -> billingGroups -> modelPrices 顺序加锁。
import type { SsoDatabase } from "@/utils/sso/database";
import { formatSafeErrorSummary } from "@/lib/responseFormat";

export const adminWriteLockKey = "ssoAdmin:write";
// 每渠道固定目录每 30 分钟自动刷新一次；单次租约上限 60 秒。
export const catalogSyncIntervalMs = 30 * 60 * 1000;
export const syncLeaseMs = 60 * 1000;

export async function lockAdminWrite(tx: SsoDatabase["sql"]): Promise<void> {
  await tx`SELECT pg_advisory_xact_lock(hashtext(${adminWriteLockKey}))`;
}

// 后台同步失败仅记录本地安全摘要（不含密钥与上游响应原文），原异常继续由调用方决定中断或继续轮询。
export function logSyncFailure(scope: string, error: unknown): void {
  console.error(scope, formatSafeErrorSummary(error));
}
