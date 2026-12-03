import { isMacWindow } from "@/lib/platform";
import { reducedMotion } from "@/lib/reducedMotion";

// 时长、曲线与层级读取全局 token（规范 §8、§9），不在 JS 里硬编码。
const token = (name: string, fallback = "") => {
  if (typeof document === "undefined") return fallback;
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim() || fallback;
};

function durationToken(name: string, fallbackMs: number) {
  const raw = token(name);
  if (!raw) return fallbackMs;
  if (raw.endsWith("ms")) {
    const parsed = Number.parseFloat(raw);
    return Number.isFinite(parsed) ? parsed : fallbackMs;
  }
  if (raw.endsWith("s")) {
    const parsed = Number.parseFloat(raw);
    return Number.isFinite(parsed) ? parsed * 1000 : fallbackMs;
  }
  const parsed = Number.parseFloat(raw);
  return Number.isFinite(parsed) ? parsed : fallbackMs;
}

const wipingClass = "modeWiping";
const harnessWipingClass = "modeWipingOut";

// 切换动画的起点：触发按钮中心；
// launch 表示应用首次冷启动直接落入 Coda，改用快速马赛克模糊渐清晰揭幕、不做中心圆形裁剪；undefined 撤销未用上的起点。
type Origin = { x: number; y: number } | "launch";
let pendingOrigin: Origin | undefined;
export function setModeOrigin(origin: Origin | Element | undefined) {
  if (origin instanceof Element) {
    const rect = origin.getBoundingClientRect();
    pendingOrigin = rect.width > 0 || rect.height > 0
      ? { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 }
      : undefined;
  } else pendingOrigin = origin;
}
function takeOrigin() {
  const origin = pendingOrigin ?? { x: window.innerWidth / 2, y: window.innerHeight / 2 };
  pendingOrigin = undefined;
  return origin;
}

// 桌面端冷启动进入 Coda 时，等待异步 botMode 首次挂载完成再回报页面就绪，避免原生启动字标淡出后露出空白底再弹入内容。
let resolveInitialBot: (() => void) | undefined;
const initialBotReady = new Promise<void>(resolve => { resolveInitialBot = resolve; });
export function markInitialBotReady() {
  resolveInitialBot?.();
  resolveInitialBot = undefined;
}
export function waitInitialBotReady(timeoutMs = 2000) {
  if (!resolveInitialBot) return Promise.resolve();
  return new Promise<void>(resolve => {
    const timer = setTimeout(resolve, timeoutMs);
    void initialBotReady.then(() => {
      clearTimeout(timer);
      resolve();
    });
  });
}

// 冷启动快速马赛克模糊渐清晰揭幕：低分辨率 pixelated 像素砖全窗均匀分步细化（48 → 4px）配合 GPU backdrop-filter 焦距拉清（26px → 0），
// 无任何中心扩张或径向偏置、不改主窗口位置，减弱动效时直接跳过，减弱透明度时省略 backdrop-filter。
const mosaicSteps = [48, 32, 20, 12, 7, 4];
const mosaicHoldFraction = 0.14;
const mosaicSafetyTimeoutMs = 2500;
let cancelActiveMosaic: (() => void) | undefined;

function mountLaunchMosaic(waitForWindowReveal: boolean) {
  cancelActiveMosaic?.();
  if (typeof document === "undefined" || reducedMotion()) return;
  const durationMs = durationToken("--uiDurationSpringGentle", 460);
  if (durationMs <= 0) return;
  const root = document.body ?? document.documentElement;
  if (!root) return;

  const overlay = document.createElement("div");
  overlay.setAttribute("aria-hidden", "true");
  Object.assign(overlay.style, {
    position: "fixed",
    inset: "0",
    zIndex: token("--uiZTransitionMask", "3000"),
    pointerEvents: "none",
    overflow: "hidden",
  });

  const canvas = document.createElement("canvas");
  Object.assign(canvas.style, {
    display: "block",
    width: "100%",
    height: "100%",
    imageRendering: "pixelated",
  });
  overlay.append(canvas);
  root.append(overlay);

  const ctx = canvas.getContext("2d");
  const reducedTransparency = window.matchMedia("(prefers-reduced-transparency: reduce)").matches;
  let imageData: ImageData | undefined;
  let lastCols = 0;
  let lastRows = 0;
  let rafId = 0;
  let safetyTimer: ReturnType<typeof setTimeout> | undefined;
  let started = false;
  let cleaned = false;

  const drawFrame = (progress: number) => {
    const clamped = Math.min(1, Math.max(0, progress));
    // 前 14%（约 65ms）承接主窗淡入保持粗马赛克初帧，随后 395ms 快速细化拉清。
    const activeProgress = clamped <= mosaicHoldFraction ? 0 : (clamped - mosaicHoldFraction) / (1 - mosaicHoldFraction);
    const eased = 1 - Math.pow(1 - activeProgress, 1.85);

    if (!reducedTransparency) {
      const blurPx = (26 * Math.pow(1 - activeProgress, 1.55)).toFixed(2);
      const sat = (100 + 20 * (1 - activeProgress)).toFixed(0);
      const filter = clamped >= 1 ? "none" : `blur(${blurPx}px) saturate(${sat}%)`;
      overlay.style.setProperty("-webkit-backdrop-filter", filter);
      overlay.style.backdropFilter = filter;
    }

    if (!ctx) return;
    const stepIndex = Math.min(mosaicSteps.length - 1, Math.floor(eased * mosaicSteps.length));
    const cell = mosaicSteps[stepIndex]!;
    const cols = Math.max(1, Math.ceil(window.innerWidth / cell));
    const rows = Math.max(1, Math.ceil(window.innerHeight / cell));
    if (cols !== lastCols || rows !== lastRows || !imageData) {
      canvas.width = cols;
      canvas.height = rows;
      imageData = ctx.createImageData(cols, rows);
      lastCols = cols;
      lastRows = rows;
    }
    const data = imageData.data;
    const dark = document.documentElement.classList.contains("dark");
    const baseAlpha = reducedTransparency ? 0.84 : 0.42;
    const globalFade = 1 - eased * 0.4;
    let offset = 0;
    for (let y = 0; y < rows; y++) {
      for (let x = 0; x < cols; x++) {
        const hash = ((Math.imul(x + 17, 374761393) ^ Math.imul(y + 31, 668265263) ^ Math.imul(stepIndex + 1, 1442695041)) >>> 0) / 4294967295;
        const checker = ((x + y) & 1) === 0 ? 1 : -1;
        const threshold = hash * 0.42;
        const local = Math.max(0, 1 - Math.max(0, eased - threshold) / (1 - threshold));
        const alpha = Math.round(255 * baseAlpha * local * globalFade);
        if (dark) {
          const tone = Math.min(255, Math.max(0, Math.round(20 + hash * 34 + checker * 6)));
          data[offset] = tone;
          data[offset + 1] = tone;
          data[offset + 2] = Math.min(255, tone + 4);
        } else {
          const tone = Math.min(255, Math.max(0, Math.round(226 + hash * 24 + checker * 5)));
          data[offset] = tone;
          data[offset + 1] = Math.min(255, tone + 1);
          data[offset + 2] = Math.min(255, tone + 3);
        }
        data[offset + 3] = alpha;
        offset += 4;
      }
    }
    ctx.putImageData(imageData, 0, 0);
  };

  const cleanup = () => {
    if (cleaned) return;
    cleaned = true;
    if (rafId) cancelAnimationFrame(rafId);
    if (safetyTimer !== undefined) {
      clearTimeout(safetyTimer);
      safetyTimer = undefined;
    }
    window.removeEventListener("coda:window-reveal", startPlayback);
    canvas.width = 0;
    canvas.height = 0;
    imageData = undefined;
    overlay.remove();
    if (cancelActiveMosaic === cleanup) cancelActiveMosaic = undefined;
  };

  const renderSafe = (progress: number) => {
    try {
      drawFrame(progress);
      return true;
    } catch {
      cleanup();
      return false;
    }
  };

  const startPlayback = () => {
    if (started || cleaned) return;
    started = true;
    if (safetyTimer !== undefined) {
      clearTimeout(safetyTimer);
      safetyTimer = undefined;
    }
    window.removeEventListener("coda:window-reveal", startPlayback);
    // 頁面隱藏或被遮擋時 rAF 會被暫停，以完成看門狗確保遮罩必定收尾移除。
    safetyTimer = setTimeout(cleanup, durationMs + 300);
    const startAt = performance.now();
    const tick = (now: number) => {
      if (cleaned) return;
      const progress = (now - startAt) / durationMs;
      if (progress >= 1) {
        cleanup();
        return;
      }
      if (!renderSafe(progress)) return;
      rafId = requestAnimationFrame(tick);
    };
    if (!renderSafe(0)) return;
    rafId = requestAnimationFrame(tick);
  };

  cancelActiveMosaic = cleanup;
  if (waitForWindowReveal) {
    if (!renderSafe(0)) return;
    window.addEventListener("coda:window-reveal", startPlayback, { once: true });
    safetyTimer = setTimeout(startPlayback, mosaicSafetyTimeoutMs);
  } else {
    startPlayback();
  }
}

export function armLaunchMosaic() {
  mountLaunchMosaic(true);
}

export function playLaunchMosaic() {
  mountLaunchMosaic(false);
}

export function cancelLaunchMosaic() {
  cancelActiveMosaic?.();
}

// 解析 CSS cubic-bezier(x1, y1, x2, y2)，在 rAF 驱动遮罩时保持与设计 token 一致的曲线，
// 同时用 radial-gradient mask-image 替代 clip-path: circle(...)，彻底避开 Chromium/Skia 圆形 clip-path 外接矩形漏出白底的渲染缺陷。
function parseCubicBezier(value: string, fallback: [number, number, number, number]): (t: number) => number {
  const match = value.match(/cubic-bezier\(\s*([^,]+),\s*([^,]+),\s*([^,]+),\s*([^)]+)\)/i);
  const nums = match ? match.slice(1).map(Number.parseFloat) : fallback;
  const [x1, y1, x2, y2] = nums.every(Number.isFinite) ? nums as [number, number, number, number] : fallback;
  const sampleX = (u: number) => ((1 - 3 * x2 + 3 * x1) * u + (3 * x2 - 6 * x1)) * u * u + 3 * x1 * u;
  const sampleY = (u: number) => ((1 - 3 * y2 + 3 * y1) * u + (3 * y2 - 6 * y1)) * u * u + 3 * y1 * u;
  const slopeX = (u: number) => (3 * (1 - 3 * x2 + 3 * x1) * u + 2 * (3 * x2 - 6 * x1)) * u + 3 * x1;
  return (t: number) => {
    if (t <= 0) return 0;
    if (t >= 1) return 1;
    let u = t;
    for (let i = 0; i < 6; i++) {
      const dx = sampleX(u) - t;
      const d = slopeX(u);
      if (Math.abs(dx) < 1e-5 || Math.abs(d) < 1e-6) break;
      u = Math.min(1, Math.max(0, u - dx / d));
    }
    if (Math.abs(sampleX(u) - t) > 1e-4) {
      let lo = 0;
      let hi = 1;
      u = t;
      for (let i = 0; i < 10; i++) {
        const x = sampleX(u);
        if (Math.abs(x - t) < 1e-5) break;
        if (x < t) lo = u;
        else hi = u;
        u = (lo + hi) * 0.5;
      }
    }
    return sampleY(u);
  };
}

function farthest(x: number, y: number) {
  return Math.hypot(Math.max(x, window.innerWidth - x), Math.max(y, window.innerHeight - y));
}

type ActiveWipe = {
  element: HTMLElement;
  harness?: HTMLElement;
  cancel: () => void;
};
let activeAnimation: ActiveWipe | undefined;
let lingeringHarness: HTMLElement | undefined;

function clearHarnessMask(harness?: HTMLElement) {
  if (!harness) return;
  harness.classList.remove(harnessWipingClass);
  harness.style.removeProperty("--modeWipeX");
  harness.style.removeProperty("--modeWipeY");
  harness.style.removeProperty("--modeWipeR");
}

function clearLingeringHarness() {
  const lingering = lingeringHarness;
  lingeringHarness = undefined;
  if (lingering) clearHarnessMask(lingering);
}

function clearElementClip(element: Element) {
  if (element instanceof HTMLElement) {
    element.style.removeProperty("-webkit-mask-image");
    element.style.removeProperty("mask-image");
    element.style.removeProperty("clip-path");
  }
}

function applyCircleMask(element: HTMLElement, x: number, y: number, radius: number) {
  const r = Math.max(0, radius);
  const gradient = r <= 0.5
    ? "radial-gradient(circle at 0 0, transparent 0, transparent 100%)"
    : `radial-gradient(circle at ${x.toFixed(2)}px ${y.toFixed(2)}px, #000 ${(r - 0.5).toFixed(2)}px, transparent ${(r + 0.5).toFixed(2)}px)`;
  element.style.setProperty("-webkit-mask-image", gradient);
  element.style.maskImage = gradient;
}

function prepareHarnessMask(
  botElement: Element,
  origin: { x: number; y: number },
  initialRadius: number,
) {
  if (!document.documentElement.classList.contains("macGlass")) return undefined;
  const harness = botElement.parentElement?.querySelector<HTMLElement>(":scope > .harnessLayer:not(.background)") ?? undefined;
  if (!harness) return undefined;
  clearLingeringHarness();
  harness.classList.add(harnessWipingClass);
  const harnessRect = harness.getBoundingClientRect();
  harness.style.setProperty("--modeWipeX", `${(origin.x - harnessRect.left).toFixed(2)}px`);
  harness.style.setProperty("--modeWipeY", `${(origin.y - harnessRect.top).toFixed(2)}px`);
  harness.style.setProperty("--modeWipeR", `${initialRadius.toFixed(2)}px`);
  return harness;
}

function startCircleWipe(
  element: HTMLElement,
  origin: { x: number; y: number },
  fromRadius: number,
  toRadius: number,
  duration: number,
  ease: (t: number) => number,
  harness: HTMLElement | undefined,
  onComplete: () => void,
  onCancel: () => void,
): ActiveWipe {
  let rafId = 0;
  let settled = false;
  let safetyTimer: ReturnType<typeof setTimeout> | undefined;
  const rect = element.getBoundingClientRect();
  const localX = origin.x - rect.left;
  const localY = origin.y - rect.top;

  const applyRadius = (radius: number) => {
    applyCircleMask(element, localX, localY, radius);
    harness?.style.setProperty("--modeWipeR", `${radius.toFixed(2)}px`);
  };

  const stopTimers = () => {
    if (rafId) {
      cancelAnimationFrame(rafId);
      rafId = 0;
    }
    if (safetyTimer !== undefined) {
      clearTimeout(safetyTimer);
      safetyTimer = undefined;
    }
  };

  const finish = () => {
    if (settled) return;
    settled = true;
    stopTimers();
    applyRadius(toRadius);
    onComplete();
  };

  const cancel = () => {
    if (settled) return;
    settled = true;
    stopTimers();
    onCancel();
  };

  const startAt = performance.now();
  applyRadius(fromRadius);
  safetyTimer = setTimeout(finish, duration + 180);

  const tick = (now: number) => {
    if (settled) return;
    const progress = (now - startAt) / duration;
    if (progress >= 1) {
      finish();
      return;
    }
    const eased = ease(Math.max(0, progress));
    applyRadius(fromRadius + (toRadius - fromRadius) * eased);
    rafId = requestAnimationFrame(tick);
  };
  rafId = requestAnimationFrame(tick);

  return { element, harness, cancel };
}

export function cancelModeWipe() {
  clearLingeringHarness();
  const running = activeAnimation;
  activeAnimation = undefined;
  if (!running) return;
  running.cancel();
  clearElementClip(running.element);
  running.element.classList.remove(wipingClass);
  clearHarnessMask(running.harness);
}

export function finishModeWipe(element?: Element) {
  if (!activeAnimation) {
    if (element instanceof HTMLElement) {
      clearElementClip(element);
      element.classList.remove(wipingClass);
    }
    clearLingeringHarness();
  }
}

// 头像、卡牌等带 data-rise 的元素依次从下方浮起（位移走 --uiSpringGentle，透明度走 --uiEaseOutExpo）。
export function riseIn(root: Element, delay = 0) {
  if (reducedMotion()) return;
  const duration = durationToken("--uiDurationSpringGentle", 460);
  if (duration <= 0) return;
  const opacityDuration = Math.max(1, durationToken("--uiDurationSlow", 280));
  const outExpo = token("--uiEaseOutExpo", "cubic-bezier(0.16, 1, 0.3, 1)");
  const springEasing = token("--uiSpringGentle", outExpo);
  root.querySelectorAll<HTMLElement>("[data-rise]").forEach((node, index) => {
    const staggerDelay = delay + Math.min(index, 10) * 36;
    node.animate(
      [{ transform: "translateY(28px) scale(0.92)" }, { transform: "none" }],
      { duration, delay: staggerDelay, easing: springEasing, fill: "backwards" },
    );
    node.animate(
      [{ opacity: 0 }, { opacity: 1 }],
      { duration: opacityDuration, delay: staggerDelay, easing: outExpo, fill: "backwards" },
    );
  });
}

// 切入 bot 层：从触发点圆形揭开，再让头像与卡牌依次浮起；首次冷启动（launch）改由快速马赛克模糊渐清晰揭幕。
export function revealBotLayer(element: Element, done: () => void) {
  const origin = takeOrigin();
  cancelModeWipe();
  element.getAnimations().forEach(animation => animation.cancel());
  clearElementClip(element);
  element.classList.remove(wipingClass);
  if (!(element instanceof HTMLElement) || reducedMotion()) return done();
  if (origin === "launch") {
    // macOS 桌面端由 coda:window-reveal 觸發全窗馬賽克揭幕，不在此重播；其他端直接播放。
    if (!isMacWindow) playLaunchMosaic();
    return done();
  }
  const duration = durationToken("--uiDurationSpringGentle", 460);
  if (duration <= 0) return done();
  riseIn(element, durationToken("--uiDurationBase", 200));
  element.classList.add(wipingClass);
  const maxRadius = farthest(origin.x, origin.y);
  const ease = parseCubicBezier(token("--uiEaseOutExpo", "cubic-bezier(0.16, 1, 0.3, 1)"), [0.16, 1, 0.3, 1]);
  const harness = prepareHarnessMask(element, origin, 0);
  let current: ActiveWipe | undefined;
  current = startCircleWipe(
    element,
    origin,
    0,
    maxRadius,
    duration,
    ease,
    harness,
    () => {
      if (activeAnimation === current) activeAnimation = undefined;
      if (harness) lingeringHarness = harness;
      done();
    },
    () => {
      if (activeAnimation === current) activeAnimation = undefined;
      clearElementClip(element);
      element.classList.remove(wipingClass);
      clearHarnessMask(harness);
      done();
    },
  );
  activeAnimation = current;
}

// 离开 bot 层：收拢回触发点，露出下层的 harness。
export function concealBotLayer(element: Element, done: () => void) {
  const origin = takeOrigin();
  cancelModeWipe();
  element.getAnimations().forEach(animation => animation.cancel());
  clearElementClip(element);
  element.classList.remove(wipingClass);
  const duration = durationToken("--uiDurationSpringSnappy", 320);
  if (!(element instanceof HTMLElement) || reducedMotion() || origin === "launch" || duration <= 0) return done();
  element.classList.add(wipingClass);
  const maxRadius = farthest(origin.x, origin.y);
  const ease = parseCubicBezier(token("--uiEaseExit", "cubic-bezier(0.3, 0, 1, 1)"), [0.3, 0, 1, 1]);
  const harness = prepareHarnessMask(element, origin, maxRadius);
  let current: ActiveWipe | undefined;
  current = startCircleWipe(
    element,
    origin,
    maxRadius,
    0,
    duration,
    ease,
    harness,
    () => {
      if (activeAnimation === current) activeAnimation = undefined;
      done();
      clearElementClip(element);
      element.classList.remove(wipingClass);
      clearHarnessMask(harness);
    },
    () => {
      if (activeAnimation === current) activeAnimation = undefined;
      clearElementClip(element);
      element.classList.remove(wipingClass);
      clearHarnessMask(harness);
      done();
    },
  );
  activeAnimation = current;
}

