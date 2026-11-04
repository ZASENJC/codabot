
export type WindowCounter = ReturnType<typeof createWindowCounter>;

// ACT: 进程内固定窗口计数；满额时先清理过期窗口，再淘汰最早写入且未达阈值的键，已达阈值的键在窗口内不会被挤出；全部达到阈值时新键按受限处理。多实例部署时改为共享限流。
export function createWindowCounter({ windowMs, maxEntries }: { windowMs: number; maxEntries: number }) {
  // limit 为调用方最近一次传入的阈值；从未传过阈值的键视为未达阈值。
  const entries = new Map<string, { count: number; resetAt: number; limit: number }>();
  // 未达阈值、满额时可淘汰的键，保持写入顺序。
  const evictable = new Set<string>();

  function drop(key: string) {
    entries.delete(key);
    evictable.delete(key);
  }

  function track(key: string, entry: { count: number; limit: number }) {
    if (entry.count < entry.limit) evictable.add(key);
    else evictable.delete(key);
  }

  function live(key: string, now: number) {
    const entry = entries.get(key);
    if (entry && entry.resetAt <= now) {
      drop(key);
      return undefined;
    }
    return entry;
  }

  // 同一计数器所有条目窗口相同且按创建顺序插入，resetAt 单调递增，遇到首个未过期条目即可停止。
  function sweep(now = Date.now()) {
    for (const [key, entry] of entries) {
      if (entry.resetAt > now) break;
      drop(key);
    }
  }

  // 表满且没有可淘汰的键：新键无法计数，count、add、hit、assertBelow 一律按受限处理。
  function saturated(now: number): boolean {
    if (entries.size < maxEntries) return false;
    sweep(now);
    return entries.size >= maxEntries && evictable.size === 0;
  }

  // 为新键腾出位置；没有可淘汰的键时返回 false。
  function reserve(now: number): boolean {
    if (saturated(now)) return false;
    const victim = entries.size >= maxEntries ? evictable.values().next().value : undefined;
    if (victim !== undefined) drop(victim);
    return true;
  }

  function count(key: string): number {
    const now = Date.now();
    return live(key, now)?.count ?? (saturated(now) ? Number.MAX_SAFE_INTEGER : 0);
  }

  function add(key: string, max?: number): { count: number; resetAt: number } {
    const now = Date.now();
    let entry = live(key, now);
    if (!entry) {
      if (!reserve(now)) return { count: Number.MAX_SAFE_INTEGER, resetAt: now + windowMs };
      entry = { count: 0, resetAt: now + windowMs, limit: Number.POSITIVE_INFINITY };
      entries.set(key, entry);
    }
    if (max !== undefined) entry.limit = max;
    entry.count += 1;
    track(key, entry);
    return entry;
  }

  function hit(key: string, max: number) {
    const entry = add(key, max);
    if (entry.count > max) throw rateLimited(entry.resetAt);
  }

  function assertBelow(key: string, max: number) {
    const now = Date.now();
    const entry = live(key, now);
    if (entry) {
      entry.limit = max;
      track(key, entry);
      if (entry.count >= max) throw rateLimited(entry.resetAt);
      return;
    }
    if (saturated(now)) throw rateLimited(now + windowMs);
  }

  function retryAfter(key: string): number {
    const now = Date.now();
    const entry = live(key, now);
    if (!entry) return Math.max(1, Math.ceil(windowMs / 1000));
    return Math.max(1, Math.ceil((entry.resetAt - now) / 1000));
  }

  function remove(key: string) {
    drop(key);
  }

  const timer = setInterval(() => sweep(), Math.min(windowMs, 60_000));
  timer.unref();

  return { count, add, hit, assertBelow, retryAfter, remove, close: () => clearInterval(timer) };
}

function rateLimited(resetAt: number) {
  return Object.assign(new Error("请求过于频繁，请稍后再试"), {
    status: 429,
    code: "rate_limited",
    retryAfterSeconds: Math.max(1, Math.ceil((resetAt - Date.now()) / 1000)),
  });
}
