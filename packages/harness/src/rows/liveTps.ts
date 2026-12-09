// Coda Harness 外部内核（本机 ACP、远程 Claude Code / Antigravity TUI）共用的实时输出速度（TPS）采样工具：
// - 本机 ACP：由 `acp.turn.text` / `acp.turn.thinking` 流式增量实时采样；
// - 远程 Claude Code：优先由转圈行 `↓ N tokens` 精确累计计数采样，正文流式阶段无缝衔接 `live.text` 增量；
// - 远程 Antigravity：由 `live.text` 实时采样，静默思考或工具步骤由增量会话记录（`term.transcript`）补齐；
// - 工具执行与等待授权间隙保留本轮最近速度，回合结束后随状态行清空收起。

interface TokenSample {
  at: number;
  tokens: number;
}

export interface LiveTpsOptions {
  windowMs?: number;
  minSpanMs?: number;
  burstGapMs?: number;
  exactWindowMs?: number;
  exactGapMs?: number;
  emitIntervalMs?: number;
  onChange?: (tps: number | null) => void;
}

export interface LiveTpsMeter {
  beginBurst: (now?: number) => void;
  pushText: (delta: string, now?: number) => void;
  pushExactTotal: (total: number, now?: number) => void;
  hasRecentExact: (now?: number) => boolean;
  pause: () => void;
  noteStepStart: (now?: number) => void;
  hasStepStart: () => boolean;
  recordStepFallback: (tokens: number, now?: number) => void;
  reset: () => void;
  current: () => number | null;
}

const defaultWindowMs = 3000;
const defaultMinSpanMs = 350;
const defaultBurstGapMs = 2500;
const defaultExactWindowMs = 6000;
const defaultExactGapMs = 10_000;
const defaultExactFreshMs = 2500;
const defaultEmitIntervalMs = 250;
const minValidTps = 0.1;
const maxValidTps = 5000;
const emaWeight = 0.45;

/** 轻量多语种字符→token 估算（ASCII/代码约 4 字/token，中日韩及全角约 1.4 字/token）。 */
export function estimateTokens(text: string): number {
  if (!text) return 0;
  let tokens = 0;
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    if (code <= 0x7f) {
      tokens += 0.25;
    } else if (
      (code >= 0x2e80 && code <= 0x9fff)
      || (code >= 0xac00 && code <= 0xd7af)
      || (code >= 0xf900 && code <= 0xfaff)
      || (code >= 0xff00 && code <= 0xffef)
    ) {
      tokens += 0.7;
    } else {
      tokens += 0.5;
    }
  }
  return tokens;
}

/** 估算工具入参等结构化对象的近似输出 token 数。 */
export function estimateJsonTokens(value: unknown): number {
  if (value === undefined || value === null) return 0;
  if (typeof value === "string") return estimateTokens(value);
  try {
    return estimateTokens(JSON.stringify(value));
  } catch {
    return 0;
  }
}

/** 格式化实时生成速度，统一显示 `tok/s`。 */
export function formatTps(tps: number | null | undefined): string {
  if (typeof tps !== "number" || !Number.isFinite(tps) || tps <= 0) return "";
  if (tps >= 1000) return `${Math.round(tps)} tok/s`;
  return `${tps.toFixed(1)} tok/s`;
}

/** 从远程 CLI 转圈行详情解析实时输出 token 累计值（如 `2s · ↓ 118 tokens`、`17s · ↓ 1.8k tokens`）。 */
export function parseSpinnerOutputTokens(detail: string | undefined): number | null {
  if (!detail) return null;
  const match = /↓\s*([0-9][0-9,]*(?:\.[0-9]+)?)\s*([kKmM])?(?:\s*tokens?)?\b/.exec(detail);
  if (!match) return null;
  const raw = Number(match[1]!.replace(/,/g, ""));
  if (!Number.isFinite(raw) || raw < 0) return null;
  const unit = match[2]?.toLowerCase();
  const scale = unit === "m" ? 1_000_000 : unit === "k" ? 1_000 : 1;
  return raw * scale;
}

/**
 * 对比连续两帧 `live.text`，提取新增长出的末尾文本片段。
 * 返回 `null` 表示切换为全新文本块（调用方应重设突发锚点而非把整段算作瞬时增量）。
 */
export function diffLiveText(previous: string, next: string): string | null {
  if (!previous || !next) return null;
  if (next === previous) return "";
  if (next.startsWith(previous)) return next.slice(previous.length);

  // 超长回复（>16 KiB）由后端以 `…` 截断头部滚动：用上一帧尾部锚点在当前帧定位新增部分。
  if (previous.startsWith("…") && next.startsWith("…")) {
    const probeLen = Math.min(64, Math.max(16, Math.floor((previous.length - 1) / 2)));
    const needle = previous.slice(-probeLen);
    const idx = next.lastIndexOf(needle);
    if (idx >= 0) return next.slice(idx + needle.length);
  }

  // 终端折行合并时末尾可能微调空白/换行：按前缀重合比例判断是否仍属同一输出块。
  const limit = Math.min(previous.length, next.length);
  let common = 0;
  while (common < limit && previous.charCodeAt(common) === next.charCodeAt(common)) {
    common += 1;
  }
  const threshold = Math.min(previous.length, 32) * 0.6;
  if (common >= threshold) {
    return next.length > previous.length ? next.slice(previous.length) : "";
  }
  return null;
}

export function createLiveTpsMeter(options: LiveTpsOptions = {}): LiveTpsMeter {
  const windowMs = options.windowMs ?? defaultWindowMs;
  const minSpanMs = options.minSpanMs ?? defaultMinSpanMs;
  const burstGapMs = options.burstGapMs ?? defaultBurstGapMs;
  const exactWindowMs = options.exactWindowMs ?? defaultExactWindowMs;
  const exactGapMs = options.exactGapMs ?? defaultExactGapMs;
  const emitIntervalMs = options.emitIntervalMs ?? defaultEmitIntervalMs;

  let samples: TokenSample[] = [];
  let exactPrev: number | null = null;
  let exactPaused = false;
  let exactSamples: TokenSample[] = [];
  let lastExactIncreaseAt = 0;
  let smoothed: number | null = null;
  let published: number | null = null;
  let lastEmitAt = 0;
  let stepStartedAt = 0;
  let stepStreamed = false;

  function emit(next: number | null, now: number, force = false) {
    if (next === null) {
      if (published !== null) {
        published = null;
        lastEmitAt = 0;
        options.onChange?.(null);
      }
      return;
    }
    if (!force && published !== null && now - lastEmitAt < emitIntervalMs) return;
    published = next;
    lastEmitAt = now;
    options.onChange?.(next);
  }

  function applyRate(rawTps: number, now: number, force = false) {
    if (!Number.isFinite(rawTps) || rawTps < minValidTps || rawTps > maxValidTps) return;
    smoothed = smoothed === null ? rawTps : smoothed * (1 - emaWeight) + rawTps * emaWeight;
    emit(smoothed, now, force);
  }

  function beginBurst(now = performance.now()) {
    if (!stepStartedAt) stepStartedAt = now;
    samples = [{ at: now, tokens: 0 }];
  }

  function pushText(delta: string, now = performance.now()) {
    const tokens = estimateTokens(delta);
    if (tokens <= 0) return;
    if (!stepStartedAt) stepStartedAt = now;
    const last = samples.at(-1);
    if (!last || now - last.at > burstGapMs) {
      samples = [{ at: now, tokens: 0 }];
      return;
    }
    samples.push({ at: now, tokens });
    while (samples.length > 2 && now - samples[1]!.at > windowMs) {
      samples.shift();
    }
    const spanMs = now - samples[0]!.at;
    if (spanMs < minSpanMs) return;
    let total = 0;
    for (let i = 1; i < samples.length; i += 1) total += samples[i]!.tokens;
    if (total <= 0) return;
    stepStreamed = true;
    applyRate((total * 1000) / spanMs, now);
  }

  function pushExactTotal(total: number, now = performance.now()) {
    if (!Number.isFinite(total) || total < 0) return;
    if (!stepStartedAt) stepStartedAt = now;
    if (exactPrev === null || total < exactPrev) {
      exactPrev = total;
      exactPaused = false;
      exactSamples = [{ at: now, tokens: 0 }];
      return;
    }
    if (total === exactPrev) return;
    const delta = total - exactPrev;
    exactPrev = total;
    const last = exactSamples.at(-1);
    if (exactPaused || !last || now - last.at > exactGapMs) {
      // 工具执行暂停或长时间静默后的首次跳变重设基线，避免把工具耗时算入生成时间。
      exactPaused = false;
      exactSamples = [{ at: now, tokens: 0 }];
      lastExactIncreaseAt = now;
      return;
    }
    exactSamples.push({ at: now, tokens: delta });
    lastExactIncreaseAt = now;
    while (exactSamples.length > 2 && now - exactSamples[1]!.at > exactWindowMs) {
      exactSamples.shift();
    }
    const spanMs = now - exactSamples[0]!.at;
    if (spanMs < minSpanMs) return;
    let sum = 0;
    for (let i = 1; i < exactSamples.length; i += 1) sum += exactSamples[i]!.tokens;
    if (sum <= 0) return;
    samples = [];
    stepStreamed = true;
    applyRate((sum * 1000) / spanMs, now);
  }

  function hasRecentExact(now = performance.now()): boolean {
    return lastExactIncreaseAt > 0 && now - lastExactIncreaseAt <= defaultExactFreshMs;
  }

  function pause() {
    if (smoothed !== null && smoothed !== published) {
      emit(smoothed, performance.now(), true);
    }
    samples = [];
    exactPaused = true;
  }

  function noteStepStart(now = performance.now()) {
    stepStartedAt = now;
    stepStreamed = false;
  }

  function recordStepFallback(tokens: number, now = performance.now()) {
    if (stepStreamed || tokens < 4 || !stepStartedAt) return;
    const elapsedMs = now - stepStartedAt;
    if (elapsedMs < 150 || elapsedMs > 300_000) return;
    applyRate((tokens * 1000) / elapsedMs, now, true);
  }

  function reset() {
    samples = [];
    exactPrev = null;
    exactPaused = false;
    exactSamples = [];
    lastExactIncreaseAt = 0;
    smoothed = null;
    stepStartedAt = 0;
    stepStreamed = false;
    emit(null, 0, true);
  }

  return {
    beginBurst,
    pushText,
    pushExactTotal,
    hasRecentExact,
    pause,
    noteStepStart,
    hasStepStart: () => stepStartedAt > 0,
    recordStepFallback,
    reset,
    current: () => published,
  };
}
