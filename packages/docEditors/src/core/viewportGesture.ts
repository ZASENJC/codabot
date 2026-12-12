/**
 * 统一 Pointer Events 文档视口手势与虚拟页窗口控制器（`docs/codaDocsCoreDesign.md` §7.3）。
 *
 * - 拖动平移与惯性减速（`requestAnimationFrame`）；
 * - 触控板捏合（`ctrlKey + wheel`）与 `Ctrl/Cmd + 滚轮` 围绕指针焦点缩放，
 *   缩放过程即时更新 CSS transform 跟手，停稳后经 `onZoomSettle` 通知取清晰 Tile；
 * - 保留双指触控捏合分支（v1 不做移动端专门调校）；
 * - 双击在「适配页宽」与 100% 之间切换；
 * - 虚拟页窗口（可视页 + 上下各 1 页预取）及滚出视口的 `AbortController` 立即取消管理。
 */

export const zoomDiscreteSteps = [
  0.25, 0.33, 0.5, 0.67, 0.75, 1, 1.25, 1.5, 2, 2.5, 3, 4,
] as const;

export const minViewportZoom = 0.25;
export const maxViewportZoom = 4.0;

export interface ViewportTransform {
  zoom: number;
  offsetX: number;
  offsetY: number;
}

export interface ViewportGestureOptions {
  initialZoom?: number;
  fitWidthZoom?: () => number;
  onChange(transform: ViewportTransform): void;
  onZoomSettle?(quantizedZoom: number): void;
  settleDelayMs?: number;
}

export interface ViewportGestureController {
  readonly state: Readonly<ViewportTransform>;
  setZoom(nextZoom: number, focalClientX?: number, focalClientY?: number): void;
  zoomIn(): void;
  zoomOut(): void;
  toggleFitWidth(): void;
  reset(): void;
  attach(element: HTMLElement): () => void;
  dispose(): void;
}

/** 把连续缩放比例量化到离散分档，避免 Tile 缓存击穿。 */
export function quantizeZoom(zoom: number): number {
  const clamped = Math.min(maxViewportZoom, Math.max(minViewportZoom, zoom));
  let best: number = zoomDiscreteSteps[0];
  let bestDiff = Math.abs(clamped - best);
  for (const step of zoomDiscreteSteps) {
    const diff = Math.abs(clamped - step);
    if (diff < bestDiff) {
      best = step;
      bestDiff = diff;
    }
  }
  return best;
}

/** 计算当前可视页及上下各 1 页预取范围（页码从 1 开始）。 */
export function computeVisiblePageWindow(
  pageHeights: readonly number[],
  scrollTop: number,
  viewportHeight: number,
  pageGap = 16,
): { firstPage: number; lastPage: number; prefetchFirst: number; prefetchLast: number } {
  if (pageHeights.length === 0) {
    return { firstPage: 0, lastPage: 0, prefetchFirst: 0, prefetchLast: 0 };
  }
  const viewTop = Math.max(0, scrollTop);
  const viewBottom = viewTop + Math.max(1, viewportHeight);
  let cursor = 0;
  let first = -1;
  let last = -1;
  for (let i = 0; i < pageHeights.length; i += 1) {
    const h = pageHeights[i] ?? 0;
    const top = cursor;
    const bottom = cursor + h;
    if (bottom >= viewTop && top <= viewBottom) {
      if (first === -1) first = i + 1;
      last = i + 1;
    }
    cursor = bottom + pageGap;
  }
  if (first === -1) {
    first = 1;
    last = 1;
  }
  return {
    firstPage: first,
    lastPage: last,
    prefetchFirst: Math.max(1, first - 1),
    prefetchLast: Math.min(pageHeights.length, last + 1),
  };
}

/** 管理按页索引的在途 Tile 请求：滚出预取窗口的页面立即 `abort()`。 */
export class PageRequestCanceller {
  private readonly controllers = new Map<number, AbortController>();

  signalForPage(page: number): AbortSignal {
    let ctrl = this.controllers.get(page);
    if (!ctrl || ctrl.signal.aborted) {
      ctrl = new AbortController();
      this.controllers.set(page, ctrl);
    }
    return ctrl.signal;
  }

  retainRange(prefetchFirst: number, prefetchLast: number): void {
    for (const [page, ctrl] of this.controllers) {
      if (page < prefetchFirst || page > prefetchLast) {
        ctrl.abort();
        this.controllers.delete(page);
      }
    }
  }

  abortPage(page: number): void {
    const ctrl = this.controllers.get(page);
    if (ctrl) {
      ctrl.abort();
      this.controllers.delete(page);
    }
  }

  abortAll(): void {
    for (const ctrl of this.controllers.values()) {
      ctrl.abort();
    }
    this.controllers.clear();
  }
}

export function createViewportGestureController(
  options: ViewportGestureOptions,
): ViewportGestureController {
  const settleDelayMs = options.settleDelayMs ?? 140;
  const state: ViewportTransform = {
    zoom: Math.min(maxViewportZoom, Math.max(minViewportZoom, options.initialZoom ?? 1)),
    offsetX: 0,
    offsetY: 0,
  };

  let targetEl: HTMLElement | null = null;
  const activePointers = new Map<number, { x: number; y: number }>();
  let draggingPointerId: number | null = null;
  let lastClientX = 0;
  let lastClientY = 0;
  let velocityX = 0;
  let velocityY = 0;
  let lastMoveTime = 0;
  let pinchStartDist = 0;
  let pinchStartZoom = 1;
  let inertiaFrame = 0;
  let settleTimer: ReturnType<typeof setTimeout> | undefined;

  const emitChange = () => {
    options.onChange({ ...state });
  };

  const scheduleSettle = () => {
    if (!options.onZoomSettle) return;
    if (settleTimer) clearTimeout(settleTimer);
    settleTimer = setTimeout(() => {
      settleTimer = undefined;
      options.onZoomSettle?.(quantizeZoom(state.zoom));
    }, settleDelayMs);
  };

  const stopInertia = () => {
    if (inertiaFrame) {
      cancelAnimationFrame(inertiaFrame);
      inertiaFrame = 0;
    }
  };

  const startInertia = () => {
    stopInertia();
    const step = () => {
      velocityX *= 0.9;
      velocityY *= 0.9;
      if (Math.hypot(velocityX, velocityY) < 0.35) {
        inertiaFrame = 0;
        return;
      }
      state.offsetX += velocityX;
      state.offsetY += velocityY;
      emitChange();
      inertiaFrame = requestAnimationFrame(step);
    };
    inertiaFrame = requestAnimationFrame(step);
  };

  const setZoom = (nextZoom: number, focalClientX?: number, focalClientY?: number) => {
    const clamped = Math.min(maxViewportZoom, Math.max(minViewportZoom, nextZoom));
    const prevZoom = state.zoom;
    if (Math.abs(clamped - prevZoom) < 0.0005) return;

    if (targetEl && focalClientX !== undefined && focalClientY !== undefined) {
      const rect = targetEl.getBoundingClientRect();
      const localX = focalClientX - rect.left;
      const localY = focalClientY - rect.top;
      const ratio = clamped / prevZoom;
      state.offsetX = localX - (localX - state.offsetX) * ratio;
      state.offsetY = localY - (localY - state.offsetY) * ratio;
    }
    state.zoom = clamped;
    emitChange();
    scheduleSettle();
  };

  const zoomIn = () => {
    const next = zoomDiscreteSteps.find(step => step > state.zoom + 0.01) ?? maxViewportZoom;
    setZoom(next);
  };

  const zoomOut = () => {
    const reversed = [...zoomDiscreteSteps].reverse();
    const prev = reversed.find(step => step < state.zoom - 0.01) ?? minViewportZoom;
    setZoom(prev);
  };

  const toggleFitWidth = () => {
    const fit = options.fitWidthZoom?.() ?? 1;
    const isNearOne = Math.abs(state.zoom - 1) < 0.04;
    const next = isNearOne ? fit : 1;
    const prevOffsetX = state.offsetX;
    const prevZoom = state.zoom;
    state.offsetX = 0;
    setZoom(next);
    if (Math.abs(state.zoom - prevZoom) < 0.0005 && prevOffsetX !== 0) {
      emitChange();
    }
  };

  const reset = () => {
    stopInertia();
    state.zoom = 1;
    state.offsetX = 0;
    state.offsetY = 0;
    emitChange();
    scheduleSettle();
  };

  const onPointerDown = (event: PointerEvent) => {
    if (event.button !== 0 && event.pointerType === "mouse") return;
    stopInertia();
    activePointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
    try {
      targetEl?.setPointerCapture?.(event.pointerId);
    } catch {
      // 非活跃或已分离指针捕获失败时忽略
    }

    if (activePointers.size === 1) {
      draggingPointerId = event.pointerId;
      lastClientX = event.clientX;
      lastClientY = event.clientY;
      velocityX = 0;
      velocityY = 0;
      lastMoveTime = performance.now();
    } else if (activePointers.size === 2) {
      // 触控双指捏合分支
      draggingPointerId = null;
      const pts = [...activePointers.values()];
      pinchStartDist = Math.hypot(pts[1]!.x - pts[0]!.x, pts[1]!.y - pts[0]!.y) || 1;
      pinchStartZoom = state.zoom;
    }
  };

  const onPointerMove = (event: PointerEvent) => {
    if (!activePointers.has(event.pointerId)) return;
    activePointers.set(event.pointerId, { x: event.clientX, y: event.clientY });

    if (activePointers.size === 2) {
      const pts = [...activePointers.values()];
      const dist = Math.hypot(pts[1]!.x - pts[0]!.x, pts[1]!.y - pts[0]!.y);
      const midX = (pts[0]!.x + pts[1]!.x) / 2;
      const midY = (pts[0]!.y + pts[1]!.y) / 2;
      setZoom(pinchStartZoom * (dist / pinchStartDist), midX, midY);
      return;
    }

    if (draggingPointerId !== event.pointerId) return;
    const now = performance.now();
    const dx = event.clientX - lastClientX;
    const dy = event.clientY - lastClientY;
    lastClientX = event.clientX;
    lastClientY = event.clientY;
    const dt = Math.max(1, now - lastMoveTime);
    lastMoveTime = now;
    velocityX = (dx / dt) * 16;
    velocityY = (dy / dt) * 16;
    state.offsetX += dx;
    state.offsetY += dy;
    emitChange();
  };

  const onPointerUp = (event: PointerEvent) => {
    activePointers.delete(event.pointerId);
    if (draggingPointerId === event.pointerId) {
      draggingPointerId = null;
      if (Math.hypot(velocityX, velocityY) > 1.2) {
        startInertia();
      }
    }
  };

  const onPointerAbort = (event: PointerEvent) => {
    activePointers.delete(event.pointerId);
    if (draggingPointerId === event.pointerId) {
      draggingPointerId = null;
    }
  };

  const onWheel = (event: WheelEvent) => {
    if (event.ctrlKey || event.metaKey) {
      event.preventDefault();
      stopInertia();
      const factor = Math.exp(-event.deltaY * 0.0025);
      setZoom(state.zoom * factor, event.clientX, event.clientY);
    }
  };

  const onDblClick = () => {
    toggleFitWidth();
  };

  const attach = (element: HTMLElement): (() => void) => {
    targetEl = element;
    element.addEventListener("pointerdown", onPointerDown);
    element.addEventListener("pointermove", onPointerMove);
    element.addEventListener("pointerup", onPointerUp);
    element.addEventListener("pointercancel", onPointerAbort);
    element.addEventListener("lostpointercapture", onPointerAbort);
    element.addEventListener("wheel", onWheel, { passive: false });
    element.addEventListener("dblclick", onDblClick);
    return () => {
      stopInertia();
      if (settleTimer) {
        clearTimeout(settleTimer);
        settleTimer = undefined;
      }
      activePointers.clear();
      draggingPointerId = null;
      element.removeEventListener("pointerdown", onPointerDown);
      element.removeEventListener("pointermove", onPointerMove);
      element.removeEventListener("pointerup", onPointerUp);
      element.removeEventListener("pointercancel", onPointerAbort);
      element.removeEventListener("lostpointercapture", onPointerAbort);
      element.removeEventListener("wheel", onWheel);
      element.removeEventListener("dblclick", onDblClick);
      if (targetEl === element) targetEl = null;
    };
  };

  const dispose = () => {
    stopInertia();
    if (settleTimer) clearTimeout(settleTimer);
    activePointers.clear();
  };

  return {
    get state() {
      return state;
    },
    setZoom,
    zoomIn,
    zoomOut,
    toggleFitWidth,
    reset,
    attach,
    dispose,
  };
}
