import { upstreamUnavailable } from "./helpers";

// ACT: 进程内上游熔断，只用于 coda 租户，按计费分组 + 渠道计数（上游 5xx 会让预扣停在 unknown 等待人工处置，熔断限制故障期间锁住的预扣笔数）；多实例部署时改为共享状态。站点租户由站点自身调度与重试，不经熔断。
// 上游 429 按 Retry-After（最长 60 秒）冷却；连续 3 次 5xx 或连接失败后冷却 5 秒，之后每次失败翻倍，最长 60 秒；任一成功即清零。
const failureThreshold = 3;
const baseCooldownMs = 5_000;
const maxCooldownMs = 60_000;
const maxEntries = 10_000;

export function createUpstreamBreaker() {
  const states = new Map<string, { failures: number; openUntil: number; rateLimited: boolean }>();

  // 冷却期内直接拒绝，不发送请求；抛出的错误带 upstreamNotAccepted，调用方按未派发释放预扣。
  function assertClosed(key: string) {
    const state = states.get(key);
    if (!state || state.openUntil <= Date.now()) return;
    const retryAfter = String(Math.max(1, Math.ceil((state.openUntil - Date.now()) / 1000)));
    throw upstreamUnavailable(state.rateLimited ? 429 : 503, retryAfter);
  }

  function open(key: string, failures: number, cooldownMs: number, rateLimited: boolean) {
    if (!states.has(key) && states.size >= maxEntries) {
      const oldest = states.keys().next().value;
      if (oldest !== undefined) states.delete(oldest);
    }
    states.set(key, { failures, openUntil: Date.now() + Math.min(cooldownMs, maxCooldownMs), rateLimited });
  }

  function recordFailure(key: string) {
    const failures = (states.get(key)?.failures ?? 0) + 1;
    const cooldownMs = failures >= failureThreshold ? baseCooldownMs * 2 ** (failures - failureThreshold) : 0;
    open(key, failures, cooldownMs, false);
  }

  // 按上游 HTTP 状态更新：429 立即冷却，5xx 计入连续失败，其他状态视为上游正常。
  function recordResponse(key: string, status: number, retryAfterHeader: string | null) {
    if (status === 429) {
      const seconds = Number(retryAfterHeader?.trim());
      const cooldownMs = Number.isFinite(seconds) && seconds > 0 ? seconds * 1000 : baseCooldownMs;
      open(key, states.get(key)?.failures ?? 0, cooldownMs, true);
    } else if (status >= 500) {
      recordFailure(key);
    } else {
      states.delete(key);
    }
  }

  return { assertClosed, recordFailure, recordResponse };
}
