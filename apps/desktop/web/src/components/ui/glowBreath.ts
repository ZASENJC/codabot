// 设计规范 §9.4（D59、D66）：光云与思考光点共用的呼吸节律。
// 一次呼吸约 5s：呼气 44% → 停顿 14% → 吸气 36% → 屏息 6%；吸气时以底边为原点鼓起。
// 每次时长在 4.6–5.4s、谷值在 0.56–0.64 之间随机抖动，免得像节拍器。
// 离屏、后台标签页与 macOS 实时缩放窗口期间暂停；减弱动效时不呼吸，停在满值。

export type GlowBreathShape = "layer" | "orb";

const shapes: Record<GlowBreathShape, { full: string; out: string }> = {
  layer: { full: "scale(1.015, 1.1)", out: "scale(1, 0.95)" },
  orb: { full: "scale(1.06)", out: "scale(0.92)" },
};

export function prefersReducedMotion() {
  return typeof window !== "undefined" && Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
}

function liveResizing() {
  if (typeof document === "undefined") return false;
  const cls = document.documentElement.classList;
  return cls.contains("macLiveResizing") || cls.contains("panelResizing");
}

// 返回停止函数。onPause 在暂停状态变化时回调，供调用方同步暂停 CSS 漂移动画。
export function startGlowBreath(element: HTMLElement, shape: GlowBreathShape, onPause?: (paused: boolean) => void) {
  if (prefersReducedMotion() || typeof element.animate !== "function") return () => {};
  const { full, out } = shapes[shape];
  let animation: Animation | undefined;
  let startTimer: ReturnType<typeof setTimeout> | undefined;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let intersecting = true;
  let paused = false;
  let stopped = false;

  const blocked = () => !intersecting || document.hidden || liveResizing();

  const sync = () => {
    const next = blocked();
    if (next === paused) return;
    paused = next;
    if (paused) animation?.pause();
    else animation?.play();
    onPause?.(paused);
  };

  const cycle = () => {
    if (stopped || !element.isConnected) return;
    if (blocked()) {
      sync();
      retryTimer = setTimeout(cycle, 900);
      return;
    }
    const low = 0.56 + Math.random() * 0.08;
    const easing = "ease-in-out";
    animation = element.animate(
      [
        { opacity: 1, transform: full, easing },
        { opacity: low + 0.02, transform: out, offset: 0.44, easing },
        { opacity: low, transform: out, offset: 0.58, easing },
        { opacity: 1, transform: full, offset: 0.94 },
        { opacity: 1, transform: full },
      ],
      { duration: 4600 + Math.random() * 800 },
    );
    animation.onfinish = cycle;
  };

  const observer = typeof IntersectionObserver === "function"
    ? new IntersectionObserver(entries => {
      intersecting = entries.some(entry => entry.isIntersecting);
      sync();
    })
    : undefined;
  observer?.observe(element);
  document.addEventListener("visibilitychange", sync);
  // macLiveResizing 只是 <html> 上的一个类，用 MutationObserver 跟随，避免每帧轮询。
  const resizeWatcher = typeof MutationObserver === "function" ? new MutationObserver(sync) : undefined;
  resizeWatcher?.observe(document.documentElement, { attributes: true, attributeFilter: ["class"] });

  startTimer = setTimeout(cycle, Math.random() * 2400);

  return () => {
    stopped = true;
    clearTimeout(startTimer);
    clearTimeout(retryTimer);
    observer?.disconnect();
    resizeWatcher?.disconnect();
    document.removeEventListener("visibilitychange", sync);
    if (animation) {
      animation.onfinish = null;
      animation.cancel();
    }
    if (paused) onPause?.(false);
  };
}

// 从 CSS 自定义属性读出毫秒数（token 写成 900ms 或 0.9s）；减弱动效下 token 为 0。
export function readDurationToken(element: Element, name: string, fallback: number) {
  const raw = getComputedStyle(element).getPropertyValue(name).trim();
  if (!raw) return fallback;
  const value = parseFloat(raw);
  if (!Number.isFinite(value)) return fallback;
  return raw.endsWith("ms") ? value : value * 1000;
}
