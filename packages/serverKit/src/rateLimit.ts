
export type WindowCounter = ReturnType<typeof createWindowCounter>;

export type ConcurrencySlotRequest = {
  aborted?: boolean;
  destroyed?: boolean;
  complete?: boolean;
  socket?: { destroyed?: boolean } | null;
  once(event: "aborted", listener: () => void): unknown;
  off(event: "aborted", listener: () => void): unknown;
};

export type ConcurrencySlotResponse = {
  destroyed?: boolean;
  writableEnded?: boolean;
  closed?: boolean;
  once(event: "close" | "finish", listener: () => void): unknown;
  off(event: "close" | "finish", listener: () => void): unknown;
};

export type RequestConcurrencySlot = {
  readonly signal: AbortSignal;
  readonly ended: boolean;
  hold<T>(task: PromiseLike<T> | (() => PromiseLike<T>)): Promise<T>;
};

export function isRequestDisconnected(
  req: Pick<ConcurrencySlotRequest, "aborted" | "destroyed" | "complete" | "socket">,
  res: Pick<ConcurrencySlotResponse, "destroyed" | "writableEnded" | "closed">,
): boolean {
  // IncomingMessage 正常消费完成后也可能 destroyed，只有请求未完整接收时才据此判定断开。
  return Boolean(req.aborted || (req.destroyed && !req.complete) || req.socket?.destroyed || res.destroyed || res.closed || res.writableEnded);
}

const requestSlots = new WeakMap<object, RequestConcurrencySlot>();

// 把并发槽位绑定到请求生命周期：普通响应在 finish/close 后释放；客户端中途断开时，槽位保持到 hold 的后台处理
// （上游取消与结算）完成，避免断开即释放被用来突破并发上限。已断开的请求立即释放，鉴权阶段断开的槽位不会泄漏。
export function bindRequestConcurrencySlot(
  req: ConcurrencySlotRequest,
  res: ConcurrencySlotResponse,
  release: () => void,
): RequestConcurrencySlot {
  let active = 0;
  let ended = isRequestDisconnected(req, res);
  let finished = false;
  let released = false;
  const controller = new AbortController();

  const cleanup = () => {
    res.off("finish", onFinish);
    res.off("close", onClose);
    req.off("aborted", onAborted);
  };
  const releaseOnce = () => {
    if (released) return;
    released = true;
    cleanup();
    release();
  };
  const settleIfIdle = () => {
    if (ended && active === 0) releaseOnce();
  };
  const onFinish = () => {
    if (ended) return;
    finished = true;
    ended = true;
    settleIfIdle();
  };
  const onClose = () => {
    if (ended) return;
    ended = true;
    if (!finished) controller.abort(new Error("客户端已断开"));
    settleIfIdle();
  };
  const onAborted = () => {
    if (ended) return;
    ended = true;
    controller.abort(new Error("客户端已断开"));
    settleIfIdle();
  };

  res.once("finish", onFinish);
  res.once("close", onClose);
  req.once("aborted", onAborted);
  if (ended) {
    // 鉴权期间已经断开：close/aborted 不会再触发，必须在这里释放。
    controller.abort(new Error("客户端已断开"));
    releaseOnce();
  }

  const slot: RequestConcurrencySlot = {
    signal: controller.signal,
    get ended() { return ended; },
    hold<T>(task: PromiseLike<T> | (() => PromiseLike<T>)): Promise<T> {
      active += 1;
      let pending: Promise<T>;
      try {
        pending = Promise.resolve(typeof task === "function" ? task() : task);
      } catch (error) {
        pending = Promise.reject(error);
      }
      return pending.finally(() => {
        active -= 1;
        settleIfIdle();
      });
    },
  };
  requestSlots.set(res, slot);
  return slot;
}

// 处理器外层用它把整段异步处理（含上游取消与结算）纳入槽位生命周期；未绑定槽位时按原样执行。
export function holdConcurrencySlot<T>(
  res: object,
  task: PromiseLike<T> | (() => PromiseLike<T>),
): Promise<T> {
  const slot = requestSlots.get(res);
  if (slot) return slot.hold(task);
  return Promise.resolve().then(() => typeof task === "function" ? task() : task);
}

// 客户端断开时中止；处理器据此停止下行写入，仍须完成必要的上游读取与结算。
export function requestConcurrencySignal(res: object): AbortSignal | undefined {
  return requestSlots.get(res)?.signal;
}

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

// ACT: 进程内并发槽位，按键计数进行中的请求；多实例部署时改为共享计数（如 Redis INCR + 过期兜底）。
export function createConcurrencyLimiter({ retryAfterSeconds = 2 }: { retryAfterSeconds?: number } = {}) {
  const inFlight = new Map<string, number>();

  // 占用一个槽位并返回幂等的释放函数；已满时抛出 429。
  function acquire(key: string, max: number): () => void {
    const current = inFlight.get(key) ?? 0;
    if (current >= max) {
      throw Object.assign(new Error("同时进行的请求过多，请稍后再试"), { status: 429, code: "too_many_concurrent_requests", retryAfterSeconds });
    }
    inFlight.set(key, current + 1);
    let released = false;
    return () => {
      if (released) return;
      released = true;
      const left = (inFlight.get(key) ?? 1) - 1;
      if (left > 0) inFlight.set(key, left);
      else inFlight.delete(key);
    };
  }

  return { acquire, count: (key: string) => inFlight.get(key) ?? 0 };
}

function rateLimited(resetAt: number) {
  return Object.assign(new Error("请求过于频繁，请稍后再试"), {
    status: 429,
    code: "rate_limited",
    retryAfterSeconds: Math.max(1, Math.ceil((resetAt - Date.now()) / 1000)),
  });
}
