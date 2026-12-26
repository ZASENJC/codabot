import { computed, onBeforeUnmount, onMounted, shallowRef, watch } from "vue";
import { isLinux } from "@/lib/platform";

// 高亮真实界面里的元素：仅在页面可见且存在目标选择器时按需追踪位置（步骤切换、揭开动画、缩放或布局变动时唤醒，定位稳定后停止 rAF，避免空转）。
// 左侧目标（如左侧垂直居中 modeSwitch）在右侧宽度充足时优先将引导窗放在右侧并垂直居中，避免遮挡；否则放在上方或下方空间更大的一侧，放不下时铺满窗口。
export type GuideSpot = { left: number; top: number; width: number; height: number; radius: string };
export type GuideRegionSide = "full" | "above" | "below" | "right";
export type GuideRegion = { left: number; top: number; width: number; height: number; side: GuideRegionSide };

const spotPadding = 8;
const edge = 24;
const gap = 20;
const minRegion = 360;
const minRightWidth = 380;
const compactBelow = 640;
const stableDurationMs = 300;
const maxWakeGuardMs = 500;

function isVisibleRect(rect: DOMRect | undefined): rect is DOMRect {
  return Boolean(rect && rect.width > 0 && rect.height > 0 && rect.bottom > 0 && rect.top < innerHeight);
}

function hasVisibleTarget(target: HTMLElement | null): boolean {
  return Boolean(target && isVisibleRect(target.getBoundingClientRect()));
}

function sameSpot(left: GuideSpot | undefined, right: GuideSpot | undefined) {
  return left?.left === right?.left && left?.top === right?.top && left?.width === right?.width
    && left?.height === right?.height && left?.radius === right?.radius;
}

export function useGuideSpotlight(selector: () => string | undefined, insetTop: () => number) {
  const spot = shallowRef<GuideSpot>();
  const viewport = shallowRef({ width: innerWidth, height: innerHeight });
  let frame = 0;
  let element: HTMLElement | null = null;
  let radius = "0px";

  const region = computed<GuideRegion>(() => {
    const vw = viewport.value.width;
    const vh = viewport.value.height;
    const top = insetTop() + edge;
    const fullHeight = Math.max(vh - edge - top, 0);
    const full: GuideRegion = { left: 0, top, width: vw, height: fullHeight, side: "full" };
    const rect = spot.value;
    if (!rect) return full;

    const spotRight = rect.left + rect.width;
    const rightLeft = Math.round(spotRight + gap);
    const rightAvailable = vw - rightLeft - edge;
    const isLeftAnchored = spotRight <= vw * 0.35;
    const blocksVerticalCenter = rect.top < vh * 0.65 && rect.top + rect.height > vh * 0.35;
    const right: GuideRegion = { left: rightLeft, top, width: Math.max(vw - rightLeft, 0), height: fullHeight, side: "right" };
    if (isLeftAnchored && rightAvailable >= minRightWidth && blocksVerticalCenter) {
      return right;
    }

    const above: GuideRegion = { left: 0, top, width: vw, height: rect.top - gap - top, side: "above" };
    const belowTop = rect.top + rect.height + gap;
    const below: GuideRegion = { left: 0, top: belowTop, width: vw, height: vh - edge - belowTop, side: "below" };
    const best = above.height >= below.height ? above : below;
    if (best.height >= minRegion) return best;
    if (isLeftAnchored && rightAvailable >= minRightWidth) return right;
    return full;
  });
  // 空间不够时收起顶部场景，正文在引导窗里滚动。
  const compact = computed(() => region.value.height < compactBelow);

  if (!isLinux) {
    function read() {
      frame = requestAnimationFrame(read);
      if (viewport.value.width !== innerWidth || viewport.value.height !== innerHeight) viewport.value = { width: innerWidth, height: innerHeight };
      const target = selector();
      const found = target ? document.querySelector<HTMLElement>(target) : null;
      if (found !== element) {
        element = found;
        radius = found ? getComputedStyle(found).borderTopLeftRadius : "0px";
      }
      const rect = element?.getBoundingClientRect();
      let next: GuideSpot | undefined;
      if (rect && rect.width > 0 && rect.height > 0 && rect.bottom > 0 && rect.top < innerHeight) {
        const rawLeft = rect.left - spotPadding;
        const rawTop = rect.top - spotPadding;
        const clampedLeft = Math.max(6, rawLeft);
        const clampedTop = Math.max(6, rawTop);
        const maxWidth = Math.max(0, innerWidth - 6 - clampedLeft);
        const maxHeight = Math.max(0, innerHeight - 6 - clampedTop);
        next = {
          left: clampedLeft,
          top: clampedTop,
          width: Math.min(rect.width + spotPadding * 2 - (clampedLeft - rawLeft), maxWidth),
          height: Math.min(rect.height + spotPadding * 2 - (clampedTop - rawTop), maxHeight),
          radius,
        };
      }
      if (!sameSpot(next, spot.value)) spot.value = next;
    }

    onMounted(read);
    onBeforeUnmount(() => cancelAnimationFrame(frame));
    return { spot, region, compact, spotPadding };
  }

  let trackUntil = 0;
  let wakeUntil = 0;
  let stableSince: number | undefined;
  let resizeObserver: ResizeObserver | undefined;
  let mutationObserver: MutationObserver | undefined;
  let mounted = false;

  function stopFrame() {
    if (!frame) return;
    cancelAnimationFrame(frame);
    frame = 0;
  }

  function stopWaitingTarget() {
    if (!mutationObserver) return;
    mutationObserver.disconnect();
    mutationObserver = undefined;
  }

  function setObservedElement(found: HTMLElement | null) {
    if (found === element) return;
    if (element) resizeObserver?.unobserve(element);
    element = found;
    radius = found ? getComputedStyle(found).borderTopLeftRadius : "0px";
    if (element) resizeObserver?.observe(element);
  }

  function syncViewport() {
    if (viewport.value.width !== innerWidth || viewport.value.height !== innerHeight) {
      viewport.value = { width: innerWidth, height: innerHeight };
    }
  }

  function waitForTarget(targetSelector: string) {
    if (mutationObserver || typeof MutationObserver === "undefined" || !document.body) return;
    mutationObserver = new MutationObserver(() => {
      if (document.visibilityState !== "visible") return;
      if (selector() !== targetSelector) {
        stopWaitingTarget();
        return;
      }
      if (hasVisibleTarget(document.querySelector<HTMLElement>(targetSelector))) {
        stopWaitingTarget();
        wake(900);
      }
    });
    mutationObserver.observe(document.body, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["class", "style", "hidden", "aria-hidden"],
    });
  }

  function measure(): "idle" | "moved" | "stable" | "missing" {
    syncViewport();
    const target = selector();
    if (!target) {
      stopWaitingTarget();
      setObservedElement(null);
      if (spot.value !== undefined) spot.value = undefined;
      return "idle";
    }
    const found = document.querySelector<HTMLElement>(target);
    setObservedElement(found);
    const rect = element?.getBoundingClientRect();
    let next: GuideSpot | undefined;
    if (isVisibleRect(rect)) {
      const rawLeft = rect.left - spotPadding;
      const rawTop = rect.top - spotPadding;
      const clampedLeft = Math.max(6, rawLeft);
      const clampedTop = Math.max(6, rawTop);
      const maxWidth = Math.max(0, innerWidth - 6 - clampedLeft);
      const maxHeight = Math.max(0, innerHeight - 6 - clampedTop);
      next = {
        left: clampedLeft,
        top: clampedTop,
        width: Math.min(rect.width + spotPadding * 2 - (clampedLeft - rawLeft), maxWidth),
        height: Math.min(rect.height + spotPadding * 2 - (clampedTop - rawTop), maxHeight),
        radius,
      };
    }
    const changed = !sameSpot(next, spot.value);
    if (changed) spot.value = next;
    if (!next) return "missing";
    return changed ? "moved" : "stable";
  }

  function tick(now: number) {
    frame = 0;
    if (!mounted || document.visibilityState !== "visible") return;
    const status = measure();
    if (status === "idle") return;
    if (status === "moved") {
      stopWaitingTarget();
      stableSince = undefined;
      trackUntil = Math.max(trackUntil, now + 450);
      frame = requestAnimationFrame(tick);
      return;
    }
    if (status === "stable") {
      stopWaitingTarget();
      stableSince ??= now;
      if (now < wakeUntil || now - stableSince < stableDurationMs) {
        frame = requestAnimationFrame(tick);
      }
      return;
    }
    stableSince = undefined;
    if (now < trackUntil) {
      frame = requestAnimationFrame(tick);
    } else {
      const target = selector();
      if (target) waitForTarget(target);
    }
  }

  function wake(durationMs = 1200) {
    syncViewport();
    if (!mounted) return;
    const target = selector();
    if (!target) {
      stopFrame();
      stopWaitingTarget();
      setObservedElement(null);
      if (spot.value !== undefined) spot.value = undefined;
      return;
    }
    if (document.visibilityState !== "visible") {
      stopFrame();
      return;
    }
    const now = performance.now();
    stableSince = undefined;
    trackUntil = Math.max(trackUntil, now + durationMs);
    wakeUntil = Math.max(wakeUntil, now + Math.min(durationMs, maxWakeGuardMs));
    if (!frame) frame = requestAnimationFrame(tick);
  }

  function onLayoutChange() {
    syncViewport();
    if (selector()) wake(450);
  }

  function onScroll() {
    if (selector()) wake(350);
  }

  function onVisibilityChange() {
    if (document.visibilityState !== "visible") {
      stopFrame();
      stopWaitingTarget();
      return;
    }
    syncViewport();
    if (selector()) wake(600);
  }

  watch(selector, () => {
    stopWaitingTarget();
    wake(1800);
  });

  watch(insetTop, () => {
    wake(400);
  });

  onMounted(() => {
    mounted = true;
    syncViewport();
    window.addEventListener("resize", onLayoutChange, { passive: true });
    window.addEventListener("scroll", onScroll, { capture: true, passive: true });
    document.addEventListener("visibilitychange", onVisibilityChange);
    if (typeof ResizeObserver !== "undefined") {
      resizeObserver = new ResizeObserver(onLayoutChange);
      resizeObserver.observe(document.documentElement);
    }
    if (selector()) wake(1800);
  });

  onBeforeUnmount(() => {
    mounted = false;
    stopFrame();
    stopWaitingTarget();
    resizeObserver?.disconnect();
    resizeObserver = undefined;
    element = null;
    window.removeEventListener("resize", onLayoutChange);
    window.removeEventListener("scroll", onScroll, true);
    document.removeEventListener("visibilitychange", onVisibilityChange);
  });

  return { spot, region, compact, spotPadding };
}
