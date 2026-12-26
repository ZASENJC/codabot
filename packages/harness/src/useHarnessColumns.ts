import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { clamp } from "./format";
import { useHost } from "./host";

// 三栏布局状态（左栏无底色透明，中栏与右栏共用一张底板，右栏自带圆角分割底板）
const columnWidthStorageKey = "coda.harness.columnWidths";
const swapStorageKey = "coda.harness.swapCenterRight";
const defaultLeftWidth = 248;
const minLeftWidth = 200;
const maxLeftWidth = 400;
const defaultRightWidth = 440;
const minInspectorWidth = 320;
const maxRightWidth = 780;
const minChatWidth = 360;
const columnGapWidth = 12;
const workspaceOuterX = 24;
// 可用宽度不超过此值时左右栏收为抽屉，只留中栏。
const narrowLayoutWidth = 1100;

type ResizeSide = "left" | "right";
type ActiveResizeState = {
  side: ResizeSide;
  pointerId: number;
  target: HTMLElement;
  dockEl: HTMLElement | null;
  styleProp: "width" | "flexBasis";
  startX: number;
  startWidth: number;
  minWidth: number;
  maxWidth: number;
  currentWidth: number;
};

function loadSavedSwap(): boolean {
  if (typeof localStorage === "undefined") return false;
  try {
    return localStorage.getItem(swapStorageKey) === "1";
  } catch {
    return false;
  }
}

function saveSwap(swapped: boolean) {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(swapStorageKey, swapped ? "1" : "0");
  } catch { /* 忽略存储异常 */ }
}

function loadSavedColumnWidths() {
  const fallback = { left: defaultLeftWidth, right: defaultRightWidth };
  if (typeof localStorage === "undefined") return fallback;
  try {
    const raw = localStorage.getItem(columnWidthStorageKey);
    if (!raw) return fallback;
    const parsed = JSON.parse(raw) as { left?: unknown; right?: unknown } | null;
    const left = typeof parsed?.left === "number" && Number.isFinite(parsed.left)
      ? clamp(Math.round(parsed.left), minLeftWidth, maxLeftWidth)
      : defaultLeftWidth;
    const right = typeof parsed?.right === "number" && Number.isFinite(parsed.right)
      ? clamp(Math.round(parsed.right), minInspectorWidth, maxRightWidth)
      : defaultRightWidth;
    return { left, right };
  } catch {
    return fallback;
  }
}

function saveColumnWidths(left: number, right: number) {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(columnWidthStorageKey, JSON.stringify({ left: Math.round(left), right: Math.round(right) }));
  } catch { /* 忽略存储异常 */ }
}

export function useHarnessColumns(isInspectorDirty: () => boolean) {
  const { narrowScreen, pane, confirmDialog } = useHost();
  const workspaceRef = ref<HTMLElement>();
  const leftDockRef = ref<HTMLElement>();
  const centerDockRef = ref<HTMLElement>();
  const rightDockRef = ref<HTMLElement>();
  const containerWidth = ref(0);
  const resizingSide = ref<ResizeSide | null>(null);
  const mediaNarrow = ref(false);

  // 默认三栏全开。
  const leftCollapsed = ref(false);
  const rightCollapsed = ref(false);
  const leftDrawerOpen = ref(false);
  const rightDrawerOpen = ref(false);
  const inspectorMaximized = ref(false);
  // 窄屏右侧抽屉铺满工作区；与桌面放大态分开记，抽屉收起再打开时保持上次的大小。
  const rightDrawerMaximized = ref(false);
  const maximizedChatOpen = ref(false);
  const centerRightSwapped = ref(loadSavedSwap());
  const initialColumnWidths = loadSavedColumnWidths();
  const leftWidth = ref(initialColumnWidths.left);
  const rightWidth = ref(initialColumnWidths.right);

  // 三栏收起为抽屉的断点按分区宽度判断（分屏时视口媒体查询看的是整个窗口）；宿主不提供分区上下文时沿用视口媒体查询。
  const effectiveNarrow = computed(() => Boolean(narrowScreen?.value) || (pane ? pane.size().width <= narrowLayoutWidth : mediaNarrow.value));
  const leftDockHidden = computed(() => leftCollapsed.value || inspectorMaximized.value);
  const rightResizerHidden = computed(() => rightCollapsed.value || inspectorMaximized.value);
  const rightDockHidden = computed(() => rightCollapsed.value && !inspectorMaximized.value);
  const centerDockHidden = computed(() => !effectiveNarrow.value && inspectorMaximized.value && !maximizedChatOpen.value);
  const leftSidebarOpen = computed(() => (effectiveNarrow.value ? leftDrawerOpen.value : !leftDockHidden.value));
  const rightSidebarOpen = computed(() => (effectiveNarrow.value ? rightDrawerOpen.value : !rightDockHidden.value));
  const stageReserveLeft = computed(() =>
    effectiveNarrow.value || (leftDockHidden.value && !inspectorMaximized.value && !(centerRightSwapped.value && !rightCollapsed.value)),
  );
  const stageReserveRight = computed(() =>
    effectiveNarrow.value || rightCollapsed.value || centerRightSwapped.value || inspectorMaximized.value,
  );
  const inspectorReserveLeft = computed(() =>
    !effectiveNarrow.value && (inspectorMaximized.value || (centerRightSwapped.value && leftCollapsed.value)),
  );
  const inspectorReserveRight = computed(() =>
    !effectiveNarrow.value && (inspectorMaximized.value ? !maximizedChatOpen.value : !centerRightSwapped.value),
  );

  const minMiddleWidth = computed(() => (centerRightSwapped.value ? minInspectorWidth : minChatWidth));
  const minRightSlotWidth = computed(() => (centerRightSwapped.value ? minChatWidth : minInspectorWidth));

  const effectiveColumnWidths = computed(() => {
    const minMiddle = minMiddleWidth.value;
    const minRight = minRightSlotWidth.value;
    let left = clamp(leftWidth.value, minLeftWidth, maxLeftWidth);
    let right = clamp(rightWidth.value, minRight, maxRightWidth);
    if (effectiveNarrow.value || containerWidth.value <= 0) {
      return { left, right };
    }
    const leftOpen = !leftCollapsed.value;
    const rightOpen = !rightCollapsed.value;
    const resizerTotal = (leftOpen ? columnGapWidth : 0) + (rightOpen ? columnGapWidth : 0);
    const available = Math.max(0, containerWidth.value - workspaceOuterX - minMiddle - resizerTotal);
    if (leftOpen && !rightOpen) {
      left = Math.max(minLeftWidth, Math.min(left, available));
    } else if (!leftOpen && rightOpen) {
      right = Math.max(minRight, Math.min(right, available));
    } else if (leftOpen && rightOpen && left + right > available) {
      const excess = left + right - available;
      const leftSlack = Math.max(0, left - minLeftWidth);
      const rightSlack = Math.max(0, right - minRight);
      const totalSlack = leftSlack + rightSlack;
      if (totalSlack > 0) {
        const takeLeft = Math.min(leftSlack, Math.round(excess * (leftSlack / totalSlack)));
        const takeRight = Math.min(rightSlack, excess - takeLeft);
        left -= takeLeft;
        right -= takeRight;
        const remainder = left + right - available;
        if (remainder > 0) {
          const extraRight = Math.min(Math.max(0, right - minRight), remainder);
          right -= extraRight;
          const extraLeft = Math.min(Math.max(0, left - minLeftWidth), remainder - extraRight);
          left -= extraLeft;
        }
      }
    }
    return { left: Math.round(left), right: Math.round(right) };
  });

  // 直接写入非继承属性 width / flexBasis（不用继承的自定义属性），避免拖拽每帧触发整棵子树的样式失效。
  const leftDockStyle = computed<Record<string, string>>(() => ({
    width: leftDockHidden.value ? "0px" : `${effectiveColumnWidths.value.left}px`,
  }));

  const leftDockInnerStyle = computed<Record<string, string>>(() => ({
    width: `${effectiveColumnWidths.value.left}px`,
  }));

  const centerDockStyle = computed<Record<string, string> | undefined>(() =>
    !effectiveNarrow.value && centerRightSwapped.value && !inspectorMaximized.value
      ? { flexBasis: `${effectiveColumnWidths.value.right}px` }
      : undefined,
  );

  const rightDockStyle = computed<Record<string, string> | undefined>(() =>
    !effectiveNarrow.value && !centerRightSwapped.value && !inspectorMaximized.value
      ? { width: rightDockHidden.value ? "0px" : `${effectiveColumnWidths.value.right}px` }
      : undefined,
  );

  const rightDockInnerStyle = computed<Record<string, string> | undefined>(() =>
    !effectiveNarrow.value && !centerRightSwapped.value && !inspectorMaximized.value
      ? { width: `calc(${effectiveColumnWidths.value.right}px - var(--harnessRightPlateInset))` }
      : undefined,
  );

  function setPanelResizingClass(active: boolean) {
    if (typeof document !== "undefined") {
      document.documentElement.classList.toggle("panelResizing", active);
    }
  }

  let narrowQuery: MediaQueryList | undefined;
  let workspaceObserver: ResizeObserver | undefined;
  let activeResize: ActiveResizeState | null = null;
  let resizeRafId: number | null = null;

  function maxAllowedWidth(side: ResizeSide): number {
    const total = containerWidth.value || workspaceRef.value?.clientWidth || pane?.size().width || (typeof window !== "undefined" ? window.innerWidth : 1280);
    const minMiddle = minMiddleWidth.value;
    if (side === "left") {
      const other = !rightCollapsed.value ? effectiveColumnWidths.value.right : 0;
      const resizers = columnGapWidth * (1 + (!rightCollapsed.value ? 1 : 0));
      return Math.max(minLeftWidth, Math.min(maxLeftWidth, Math.floor(total - workspaceOuterX - minMiddle - other - resizers)));
    }
    const minRight = minRightSlotWidth.value;
    const other = !leftCollapsed.value ? effectiveColumnWidths.value.left : 0;
    const resizers = columnGapWidth * (1 + (!leftCollapsed.value ? 1 : 0));
    return Math.max(minRight, Math.min(maxRightWidth, Math.floor(total - workspaceOuterX - minMiddle - other - resizers)));
  }

  function syncCompressedWidths() {
    const effective = effectiveColumnWidths.value;
    if (!leftCollapsed.value && leftWidth.value !== effective.left) leftWidth.value = effective.left;
    if (!rightCollapsed.value && rightWidth.value !== effective.right) rightWidth.value = effective.right;
  }

  function flushResizeFrame() {
    resizeRafId = null;
    if (!activeResize) return;
    const width = activeResize.currentWidth;
    if (activeResize.dockEl) {
      activeResize.dockEl.style[activeResize.styleProp] = `${width}px`;
    }
  }

  function onResizerPointerDown(side: ResizeSide, event: PointerEvent) {
    if (activeResize) return;
    if (event.pointerType === "mouse" && event.button !== 0) return;
    event.preventDefault();
    syncCompressedWidths();
    const target = event.currentTarget as HTMLElement;
    try { target.setPointerCapture(event.pointerId); } catch { /* 忽略模拟事件 */ }
    const startWidth = side === "left" ? effectiveColumnWidths.value.left : effectiveColumnWidths.value.right;
    const minWidth = side === "left" ? minLeftWidth : minRightSlotWidth.value;
    const maxWidth = maxAllowedWidth(side);
    const useFlexBasis = side === "right" && centerRightSwapped.value;
    const dockEl = side === "left"
      ? (leftDockRef.value ?? null)
      : (useFlexBasis ? (centerDockRef.value ?? null) : (rightDockRef.value ?? null));
    activeResize = {
      side,
      pointerId: event.pointerId,
      target,
      dockEl,
      styleProp: useFlexBasis ? "flexBasis" : "width",
      startX: event.clientX,
      startWidth,
      minWidth,
      maxWidth,
      currentWidth: startWidth,
    };
    setPanelResizingClass(true);
    resizingSide.value = side;
  }

  function onResizerPointerMove(event: PointerEvent) {
    if (!activeResize || event.pointerId !== activeResize.pointerId) return;
    const delta = event.clientX - activeResize.startX;
    const raw = activeResize.side === "left" ? activeResize.startWidth + delta : activeResize.startWidth - delta;
    const next = clamp(Math.round(raw), activeResize.minWidth, activeResize.maxWidth);
    if (next === activeResize.currentWidth) return;
    activeResize.currentWidth = next;
    if (resizeRafId === null) {
      resizeRafId = requestAnimationFrame(flushResizeFrame);
    }
  }

  function finishResize(event?: PointerEvent, layoutChanged = false) {
    if (!activeResize) return;
    if (event && event.pointerId !== activeResize.pointerId) return;
    if (resizeRafId !== null) {
      cancelAnimationFrame(resizeRafId);
      resizeRafId = null;
    }
    const finished = activeResize;
    activeResize = null;
    try {
      if (finished.target.hasPointerCapture(finished.pointerId)) {
        finished.target.releasePointerCapture(finished.pointerId);
      }
    } catch { /* 忽略已释放指针 */ }
    if (finished.dockEl && !layoutChanged) {
      finished.dockEl.style[finished.styleProp] = `${finished.currentWidth}px`;
    }
    if (finished.side === "left") {
      leftWidth.value = finished.currentWidth;
    } else {
      rightWidth.value = finished.currentWidth;
    }
    setPanelResizingClass(false);
    resizingSide.value = null;
    saveColumnWidths(leftWidth.value, rightWidth.value);
  }

  function resetColumnWidth(side: ResizeSide) {
    if (side === "left") {
      leftWidth.value = clamp(defaultLeftWidth, minLeftWidth, maxAllowedWidth("left"));
    } else {
      rightWidth.value = clamp(defaultRightWidth, minRightSlotWidth.value, maxAllowedWidth("right"));
    }
    saveColumnWidths(leftWidth.value, rightWidth.value);
  }

  function onResizerKeydown(side: ResizeSide, event: KeyboardEvent) {
    const step = event.shiftKey ? 48 : 16;
    if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
      event.preventDefault();
      syncCompressedWidths();
      const delta = event.key === "ArrowRight" ? step : -step;
      if (side === "left") {
        leftWidth.value = clamp(effectiveColumnWidths.value.left + delta, minLeftWidth, maxAllowedWidth("left"));
      } else {
        rightWidth.value = clamp(effectiveColumnWidths.value.right - delta, minRightSlotWidth.value, maxAllowedWidth("right"));
      }
      saveColumnWidths(leftWidth.value, rightWidth.value);
      return;
    }
    if (event.key === "Home" || event.key === "0") {
      event.preventDefault();
      resetColumnWidth(side);
    }
  }

  function toggleCenterRightSwap() {
    centerRightSwapped.value = !centerRightSwapped.value;
    saveSwap(centerRightSwapped.value);
  }

  function toggleInspectorMaximize() {
    if (effectiveNarrow.value) {
      // 抽屉没开时直接以放大态打开。
      rightDrawerMaximized.value = !rightDrawerOpen.value || !rightDrawerMaximized.value;
      expandRight();
      return;
    }
    inspectorMaximized.value = !inspectorMaximized.value;
    if (inspectorMaximized.value) {
      rightCollapsed.value = false;
    } else {
      maximizedChatOpen.value = false;
    }
  }

  let pendingRightDrawerConfirm: Promise<boolean> | null = null;
  async function closeRightDrawer(): Promise<boolean> {
    if (!rightDrawerOpen.value) return true;
    if (!isInspectorDirty()) {
      rightDrawerOpen.value = false;
      return true;
    }
    if (!pendingRightDrawerConfirm) {
      pendingRightDrawerConfirm = confirmDialog
        .confirm("右侧文件编辑器存在未保存修改，收起抽屉前建议先保存，是否继续收起？", "收起检视抽屉", {
          type: "warning",
          confirmButtonText: "继续收起",
          cancelButtonText: "取消",
        })
        .then(() => true, () => false)
        .finally(() => {
          pendingRightDrawerConfirm = null;
        });
    }
    const confirmed = await pendingRightDrawerConfirm;
    if (!confirmed) return false;
    rightDrawerOpen.value = false;
    return true;
  }

  function toggleLeftSidebar() {
    if (effectiveNarrow.value) {
      if (leftDrawerOpen.value) {
        leftDrawerOpen.value = false;
      } else if (rightDrawerOpen.value) {
        void closeRightDrawer().then(ok => {
          if (ok && effectiveNarrow.value) leftDrawerOpen.value = true;
        });
      } else {
        leftDrawerOpen.value = true;
      }
      return;
    }
    if (!leftDockHidden.value) {
      leftCollapsed.value = true;
      return;
    }
    inspectorMaximized.value = false;
    maximizedChatOpen.value = false;
    leftCollapsed.value = false;
  }

  function expandRight() {
    if (effectiveNarrow.value) {
      rightDrawerOpen.value = true;
      leftDrawerOpen.value = false;
    } else {
      rightCollapsed.value = false;
    }
  }

  function toggleRightSidebar() {
    if (rightSidebarOpen.value) {
      collapseRight();
    } else {
      expandRight();
    }
  }

  function collapseRight() {
    if (effectiveNarrow.value) {
      void closeRightDrawer();
      return;
    }
    inspectorMaximized.value = false;
    maximizedChatOpen.value = false;
    rightCollapsed.value = true;
  }

  function syncNarrowMedia() {
    if (narrowQuery) mediaNarrow.value = narrowQuery.matches;
  }

  watch(effectiveNarrow, narrow => {
    if (narrow) {
      rightDrawerMaximized.value = inspectorMaximized.value;
    } else {
      if (rightDrawerOpen.value) {
        rightCollapsed.value = false;
        inspectorMaximized.value = rightDrawerMaximized.value;
        if (!inspectorMaximized.value) maximizedChatOpen.value = false;
      }
      rightDrawerOpen.value = false;
      leftDrawerOpen.value = false;
    }
  });

  watch([effectiveNarrow, leftCollapsed, rightCollapsed, centerRightSwapped, inspectorMaximized], () => {
    if (activeResize) finishResize(undefined, true);
  });

  watch(workspaceRef, el => {
    workspaceObserver?.disconnect();
    workspaceObserver = undefined;
    if (!el) return;
    containerWidth.value = el.clientWidth;
    if (typeof ResizeObserver !== "undefined") {
      workspaceObserver = new ResizeObserver(([entry]) => {
        if (entry) containerWidth.value = Math.round(entry.contentRect.width);
      });
      workspaceObserver.observe(el);
    }
  });

  onMounted(() => {
    if (!pane && typeof window !== "undefined" && typeof window.matchMedia === "function") {
      narrowQuery = window.matchMedia(`(max-width: ${narrowLayoutWidth}px)`);
      syncNarrowMedia();
      narrowQuery.addEventListener("change", syncNarrowMedia);
    }
  });

  onBeforeUnmount(() => {
    if (activeResize) finishResize(undefined, true);
    narrowQuery?.removeEventListener("change", syncNarrowMedia);
    workspaceObserver?.disconnect();
  });

  return {
    workspaceRef, leftDockRef, centerDockRef, rightDockRef, resizingSide, effectiveNarrow,
    leftDrawerOpen, rightDrawerOpen, rightDrawerMaximized, inspectorMaximized, maximizedChatOpen, centerRightSwapped,
    leftDockHidden, rightResizerHidden, rightDockHidden, centerDockHidden, rightCollapsed,
    leftSidebarOpen, rightSidebarOpen, stageReserveLeft, stageReserveRight, inspectorReserveLeft, inspectorReserveRight,
    minLeftWidth, maxLeftWidth, minRightSlotWidth, maxRightWidth, effectiveColumnWidths,
    leftDockStyle, leftDockInnerStyle, centerDockStyle, rightDockStyle, rightDockInnerStyle,
    onResizerPointerDown, onResizerPointerMove, finishResize, resetColumnWidth, onResizerKeydown,
    toggleCenterRightSwap, toggleInspectorMaximize, closeRightDrawer, toggleLeftSidebar, expandRight, collapseRight, toggleRightSidebar,
  };
}
