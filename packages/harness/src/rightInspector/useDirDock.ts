import { computed, onBeforeUnmount, ref, watch, type Ref } from "vue";
import { clamp } from "../format";

const widthStorageKey = "coda.harness.inspectorDirWidth";
const collapsedStorageKey = "coda.harness.inspectorDirCollapsed";

export const defaultDirDockWidth = 236;
export const minDirDockWidth = 180;
export const maxDirDockWidth = 460;
const minCodePaneWidth = 280;

function loadSavedWidth(): number {
  if (typeof localStorage === "undefined") return defaultDirDockWidth;
  try {
    const raw = localStorage.getItem(widthStorageKey);
    const num = raw ? Number(raw) : NaN;
    return Number.isFinite(num) ? clamp(Math.round(num), minDirDockWidth, maxDirDockWidth) : defaultDirDockWidth;
  } catch {
    return defaultDirDockWidth;
  }
}

function saveWidth(width: number) {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(widthStorageKey, String(Math.round(width)));
  } catch { /* 忽略存储异常 */ }
}

function loadSavedCollapsed(): boolean {
  if (typeof localStorage === "undefined") return false;
  try {
    return localStorage.getItem(collapsedStorageKey) === "1";
  } catch {
    return false;
  }
}

function saveCollapsed(collapsed: boolean) {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(collapsedStorageKey, collapsed ? "1" : "0");
  } catch { /* 忽略存储异常 */ }
}

// 右栏「文件」与「变更」宽屏右侧目录共用持久化的宽度与折叠状态，切换页签时保持一致手感。
const sharedDirWidth = ref(loadSavedWidth());
const sharedDirCollapsed = ref(loadSavedCollapsed());

type ActiveResize = {
  pointerId: number;
  target: HTMLElement;
  dockEl: HTMLElement | null;
  startX: number;
  startWidth: number;
  maxWidth: number;
  currentWidth: number;
};

export function useDirDock(options: {
  containerRef: Ref<HTMLElement | undefined>;
  dockRef: Ref<HTMLElement | undefined>;
  resizerWidth?: number;
}) {
  const resizerWidth = options.resizerWidth ?? 10;
  const maxRelevantContainerWidth = minCodePaneWidth + maxDirDockWidth + resizerWidth;
  const containerWidth = ref(0);
  const isResizing = ref(false);
  let observer: ResizeObserver | undefined;
  let activeResize: ActiveResize | null = null;
  let rafId: number | null = null;

  function clampObservedContainerWidth(width: number): number {
    const rounded = Math.round(width);
    return rounded > 0 ? Math.min(maxRelevantContainerWidth, rounded) : 0;
  }

  function maxAllowedWidth(): number {
    const total = containerWidth.value || options.containerRef.value?.clientWidth || 0;
    if (total <= 0) return maxDirDockWidth;
    return Math.max(minDirDockWidth, Math.min(maxDirDockWidth, Math.floor(total - minCodePaneWidth - resizerWidth)));
  }

  const effectiveWidth = computed(() => clamp(Math.round(sharedDirWidth.value), minDirDockWidth, maxAllowedWidth()));
  const dockStyle = computed<Record<string, string>>(() => ({
    "--dirDockWidth": `${effectiveWidth.value}px`,
  }));

  function setCollapsed(next: boolean) {
    if (activeResize) finishResize();
    sharedDirCollapsed.value = next;
    saveCollapsed(next);
  }

  function toggleCollapsed() {
    setCollapsed(!sharedDirCollapsed.value);
  }

  function flushFrame() {
    rafId = null;
    if (!activeResize) return;
    const width = activeResize.currentWidth;
    if (activeResize.dockEl) {
      activeResize.dockEl.style.setProperty("--dirDockWidth", `${width}px`);
    }
    activeResize.target.setAttribute("aria-valuenow", String(width));
  }

  function onResizerPointerDown(event: PointerEvent) {
    if (activeResize || sharedDirCollapsed.value) return;
    if (event.pointerType === "mouse" && event.button !== 0) return;
    event.preventDefault();
    const target = event.currentTarget as HTMLElement;
    try { target.setPointerCapture(event.pointerId); } catch { /* 忽略模拟事件 */ }
    const startWidth = effectiveWidth.value;
    activeResize = {
      pointerId: event.pointerId,
      target,
      dockEl: options.dockRef.value ?? null,
      startX: event.clientX,
      startWidth,
      maxWidth: maxAllowedWidth(),
      currentWidth: startWidth,
    };
    isResizing.value = true;
  }

  function onResizerPointerMove(event: PointerEvent) {
    if (!activeResize || event.pointerId !== activeResize.pointerId) return;
    // 目录位于右侧：向左拖拽加宽，向右拖拽收窄。
    const delta = event.clientX - activeResize.startX;
    const next = clamp(Math.round(activeResize.startWidth - delta), minDirDockWidth, activeResize.maxWidth);
    if (next === activeResize.currentWidth) return;
    activeResize.currentWidth = next;
    if (rafId === null) {
      rafId = requestAnimationFrame(flushFrame);
    }
  }

  function finishResize(event?: PointerEvent) {
    if (!activeResize) return;
    if (event && event.pointerId !== activeResize.pointerId) return;
    if (rafId !== null) {
      cancelAnimationFrame(rafId);
      rafId = null;
    }
    const finished = activeResize;
    activeResize = null;
    try {
      if (finished.target.hasPointerCapture(finished.pointerId)) {
        finished.target.releasePointerCapture(finished.pointerId);
      }
    } catch { /* 忽略已释放指针 */ }
    if (finished.dockEl) {
      finished.dockEl.style.setProperty("--dirDockWidth", `${finished.currentWidth}px`);
    }
    sharedDirWidth.value = finished.currentWidth;
    isResizing.value = false;
    saveWidth(finished.currentWidth);
  }

  function resetWidth() {
    const next = clamp(defaultDirDockWidth, minDirDockWidth, maxAllowedWidth());
    sharedDirWidth.value = next;
    saveWidth(next);
  }

  function onResizerKeydown(event: KeyboardEvent) {
    if (sharedDirCollapsed.value) return;
    const step = event.shiftKey ? 48 : 16;
    if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
      event.preventDefault();
      const delta = event.key === "ArrowLeft" ? step : -step;
      const next = clamp(effectiveWidth.value + delta, minDirDockWidth, maxAllowedWidth());
      sharedDirWidth.value = next;
      saveWidth(next);
      return;
    }
    if (event.key === "Home" || event.key === "0") {
      event.preventDefault();
      resetWidth();
    }
  }

  watch(
    options.containerRef,
    el => {
      observer?.disconnect();
      observer = undefined;
      if (!el) return;
      containerWidth.value = clampObservedContainerWidth(el.clientWidth);
      if (typeof ResizeObserver !== "undefined") {
        observer = new ResizeObserver(([entry]) => {
          if (!entry) return;
          const next = clampObservedContainerWidth(entry.contentRect.width);
          if (containerWidth.value !== next) containerWidth.value = next;
        });
        observer.observe(el);
      }
    },
    { immediate: true },
  );

  onBeforeUnmount(() => {
    if (rafId !== null) {
      cancelAnimationFrame(rafId);
      rafId = null;
    }
    activeResize = null;
    isResizing.value = false;
    observer?.disconnect();
  });

  return {
    dirCollapsed: sharedDirCollapsed,
    dirWidth: effectiveWidth,
    maxDirWidth: computed(maxAllowedWidth),
    minDirWidth: minDirDockWidth,
    dockStyle,
    isResizing,
    setCollapsed,
    toggleCollapsed,
    onResizerPointerDown,
    onResizerPointerMove,
    finishResize,
    resetWidth,
    onResizerKeydown,
  };
}
