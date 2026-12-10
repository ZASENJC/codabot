// Coda Harness 内置内核（codacli）的实时输出速度（TPS）采样与格式化工具：
// 流式思考与正文按增量滑窗平滑估算，工具执行间隙保留本轮最近速度，无流式分片时由回合结束的 stats 增量兜底。

interface TokenSample {
  at: number;
  tokens: number;
}

export interface LiveTpsOptions {
  windowMs?: number;
  minSpanMs?: number;
  burstGapMs?: number;
  emitIntervalMs?: number;
  onChange?: (tps: number | null) => void;
}

export interface LiveTpsMeter {
  pushText: (delta: string, now?: number) => void;
  pause: (captureStepDuration?: boolean, now?: number) => void;
  noteStepStart: (now?: number) => void;
  noteNextStepStart: (now?: number) => void;
  recordStepFallback: (tokens: number, now?: number) => void;
  reset: () => void;
  current: () => number | null;
}

const defaultWindowMs = 3000;
const defaultMinSpanMs = 350;
const defaultBurstGapMs = 2500;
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

/** 格式化实时生成速度，与用量弹层（contextUsage.vue）保持 `tok/s` 单位与精度一致。 */
export function formatTps(tps: number | null | undefined): string {
  if (typeof tps !== "number" || !Number.isFinite(tps) || tps <= 0) return "";
  if (tps >= 1000) return `${Math.round(tps)} tok/s`;
  return `${tps.toFixed(1)} tok/s`;
}

export function createLiveTpsMeter(options: LiveTpsOptions = {}): LiveTpsMeter {
  const windowMs = options.windowMs ?? defaultWindowMs;
  const minSpanMs = options.minSpanMs ?? defaultMinSpanMs;
  const burstGapMs = options.burstGapMs ?? defaultBurstGapMs;
  const emitIntervalMs = options.emitIntervalMs ?? defaultEmitIntervalMs;

  let samples: TokenSample[] = [];
  let smoothed: number | null = null;
  let published: number | null = null;
  let lastEmitAt = 0;
  let stepStartedAt = 0;
  let deferredStepStartedAt = 0;
  let pendingStepDurationMs: number | null = null;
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

  function pushText(delta: string, now = performance.now()) {
    const tokens = estimateTokens(delta);
    if (tokens <= 0) return;
    if (deferredStepStartedAt) {
      stepStartedAt = deferredStepStartedAt;
      deferredStepStartedAt = 0;
      pendingStepDurationMs = null;
      stepStreamed = false;
    } else if (!stepStartedAt) {
      stepStartedAt = now;
    }
    const last = samples.at(-1);
    if (!last || now - last.at > burstGapMs) {
      // 新输出突发以首片到达时刻作左边界锚点（不计入首片未知前序耗时），避免瞬时除数过小产生尖峰。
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

  function pause(captureStepDuration = false, now = performance.now()) {
    if (captureStepDuration && !stepStreamed && stepStartedAt && pendingStepDurationMs === null) {
      pendingStepDurationMs = now - stepStartedAt;
    }
    if (smoothed !== null && smoothed !== published) {
      emit(smoothed, now, true);
    }
    samples = [];
  }

  function noteStepStart(now = performance.now()) {
    stepStartedAt = now;
    deferredStepStartedAt = 0;
    pendingStepDurationMs = null;
    stepStreamed = false;
  }

  function noteNextStepStart(now = performance.now()) {
    deferredStepStartedAt = now;
  }

  function recordStepFallback(tokens: number, now = performance.now()) {
    const elapsedMs = pendingStepDurationMs ?? (stepStartedAt ? now - stepStartedAt : 0);
    if (!stepStreamed && tokens >= 4 && elapsedMs >= 150 && elapsedMs <= 300_000) {
      applyRate((tokens * 1000) / elapsedMs, now, true);
    }
    stepStartedAt = deferredStepStartedAt || now;
    deferredStepStartedAt = 0;
    pendingStepDurationMs = null;
    stepStreamed = false;
  }

  function reset() {
    samples = [];
    smoothed = null;
    stepStartedAt = 0;
    deferredStepStartedAt = 0;
    pendingStepDurationMs = null;
    stepStreamed = false;
    emit(null, 0, true);
  }

  return {
    pushText,
    pause,
    noteStepStart,
    noteNextStepStart,
    recordStepFallback,
    reset,
    current: () => published,
  };
}
