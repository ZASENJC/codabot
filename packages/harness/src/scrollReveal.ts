// Harness 三栏滚动条按需显示：平时保持隐藏（不固定占视觉），仅在用户滚动或拖动滑块期间显示，停止后自动淡隐。
// 同时写入内联 CSS 变量与 data 属性，并在隐藏时触发轻重绘，规避 Safari / WKWebView 动态切换 ::-webkit-scrollbar-thumb 不及时刷新的问题。

const hideDelayMs = 850;
const intentWindowMs = 1500;
const edgeHitPx = 16;
const scrollKeys = new Set([
  "ArrowUp",
  "ArrowDown",
  "ArrowLeft",
  "ArrowRight",
  "PageUp",
  "PageDown",
  "Home",
  "End",
  " ",
  "Enter",
]);

function isScrollable(el: HTMLElement): boolean {
  return el.scrollHeight > el.clientHeight + 1 || el.scrollWidth > el.clientWidth + 1;
}

function isOnScrollbarEdge(el: HTMLElement, event: PointerEvent): boolean {
  const rect = el.getBoundingClientRect();
  const vertical = el.scrollHeight > el.clientHeight + 1 && event.clientX >= rect.right - edgeHitPx && event.clientX <= rect.right;
  const horizontal = el.scrollWidth > el.clientWidth + 1 && event.clientY >= rect.bottom - edgeHitPx && event.clientY <= rect.bottom;
  return vertical || horizontal;
}

export function installScrollReveal(root: HTMLElement): () => void {
  const timers = new Map<HTMLElement, ReturnType<typeof setTimeout>>();
  let lastIntent: { at: number; target: EventTarget | null } = { at: 0, target: null };
  let draggingEl: HTMLElement | null = null;

  function applyVisible(el: HTMLElement) {
    if (el.dataset.harnessScrolling === "1") return;
    el.dataset.harnessScrolling = "1";
    el.style.setProperty("--harnessScrollbarThumb", "var(--uiBorderDefault)");
    el.style.setProperty("--harnessScrollbarThumbHover", "var(--uiBorderControl)");
  }

  function applyHidden(el: HTMLElement) {
    delete el.dataset.harnessScrolling;
    el.style.removeProperty("--harnessScrollbarThumb");
    el.style.removeProperty("--harnessScrollbarThumbHover");
    // WKWebView 移除滚动条伪元素颜色后可能沿用缓存层，读一次几何属性促使立即重绘。
    if (el.isConnected) void el.offsetHeight;
  }

  function scheduleHide(el: HTMLElement) {
    const prev = timers.get(el);
    if (prev !== undefined) clearTimeout(prev);
    timers.set(
      el,
      setTimeout(() => {
        if (draggingEl === el) {
          scheduleHide(el);
          return;
        }
        timers.delete(el);
        applyHidden(el);
      }, hideDelayMs),
    );
  }

  function reveal(el: HTMLElement) {
    applyVisible(el);
    scheduleHide(el);
  }

  function noteIntent(event: Event) {
    lastIntent = { at: performance.now(), target: event.target };
  }

  function onKeydown(event: KeyboardEvent) {
    if (scrollKeys.has(event.key)) noteIntent(event);
  }

  function onPointerDown(event: PointerEvent) {
    const target = event.target;
    if (!(target instanceof HTMLElement) || !isScrollable(target)) return;
    const onEdge = isOnScrollbarEdge(target, event);
    if (!onEdge && target.dataset.harnessScrolling !== "1") return;
    draggingEl = target;
    noteIntent(event);
    if (target.dataset.harnessScrolling === "1") scheduleHide(target);
  }

  function onPointerEnd() {
    if (!draggingEl) return;
    const current = draggingEl;
    draggingEl = null;
    if (current.dataset.harnessScrolling === "1") scheduleHide(current);
  }

  function onScroll(event: Event) {
    const target = event.target;
    if (!(target instanceof HTMLElement) || !isScrollable(target)) return;
    const now = performance.now();
    const userInitiated =
      draggingEl === target
      || (now - lastIntent.at <= intentWindowMs && lastIntent.target instanceof Node && target.contains(lastIntent.target));
    if (!userInitiated) return;
    reveal(target);
  }

  const capturePassive: AddEventListenerOptions = { capture: true, passive: true };
  root.addEventListener("wheel", noteIntent, capturePassive);
  root.addEventListener("touchstart", noteIntent, capturePassive);
  root.addEventListener("touchmove", noteIntent, capturePassive);
  root.addEventListener("keydown", onKeydown, capturePassive);
  root.addEventListener("pointerdown", onPointerDown, capturePassive);
  root.addEventListener("scroll", onScroll, capturePassive);
  window.addEventListener("pointerup", onPointerEnd, { passive: true });
  window.addEventListener("pointercancel", onPointerEnd, { passive: true });

  return () => {
    root.removeEventListener("wheel", noteIntent, true);
    root.removeEventListener("touchstart", noteIntent, true);
    root.removeEventListener("touchmove", noteIntent, true);
    root.removeEventListener("keydown", onKeydown, true);
    root.removeEventListener("pointerdown", onPointerDown, true);
    root.removeEventListener("scroll", onScroll, true);
    window.removeEventListener("pointerup", onPointerEnd);
    window.removeEventListener("pointercancel", onPointerEnd);
    for (const [el, timer] of timers) {
      clearTimeout(timer);
      applyHidden(el);
    }
    timers.clear();
    draggingEl = null;
  };
}
