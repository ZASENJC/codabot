<template>
  <div
    ref="workspaceRef"
    class="scienceWorkspace"
    :class="{
      narrow: effectiveNarrow,
      standalone: Boolean(host.isStandaloneApp),
      swapped: centerRightSwapped,
      isResizing: resizingSide !== null,
    }"
    :aria-busy="loadingTree && !tree">
    <!-- 桌面停靠左栏 / 窄屏抽屉 -->
    <template v-if="!effectiveNarrow">
      <div v-show="!leftCollapsed" ref="leftDockRef" class="leftDockWrap" :style="{ width: `${effectiveColumnWidths.left}px` }">
        <leftRailPanel
          :directory="directory"
          :tree="tree"
          :loading="loadingTree"
          :pinnedRefs="pinnedRefs"
          :activeKind="activeTreeKind"
          :activeId="activeTreeId"
          @exitWorkspace="emit('exitWorkspace')"
          @collapse="leftCollapsed = true"
          @refresh="loadTree"
          @togglePin="togglePin"
          @clearPinned="clearPinned"
          @selectPaper="onSelectPaper"
          @selectMarkdown="onSelectMarkdown"
          @selectFigure="onSelectFigure"
          @openOcrWorkflow="onOpenOcrWorkflow" />
      </div>
      <div
        v-show="!leftCollapsed"
        class="columnResizer left"
        :class="{ active: resizingSide === 'left' }"
        role="separator"
        aria-orientation="vertical"
        aria-label="调整左侧文献栏宽度（双击恢复默认）"
        :aria-valuemin="minLeftWidth"
        :aria-valuemax="maxLeftWidth"
        :aria-valuenow="effectiveColumnWidths.left"
        tabindex="0"
        title="拖拽调整左栏宽度，双击恢复默认"
        @pointerdown="onResizerPointerDown('left', $event)"
        @pointermove="onResizerPointerMove"
        @pointerup="finishResize"
        @pointercancel="finishResize"
        @lostpointercapture="finishResize()"
        @dblclick="resetColumnWidth('left')"
        @keydown="onResizerKeydown('left', $event)" />
    </template>
    <div
      v-else-if="leftDrawerOpen"
      class="drawerBackdrop left"
      role="presentation"
      @click.self="leftDrawerOpen = false">
      <div class="drawerSheet left" role="dialog" aria-label="文献与知识脉络抽屉">
        <leftRailPanel
          :directory="directory"
          :tree="tree"
          :loading="loadingTree"
          :pinnedRefs="pinnedRefs"
          :activeKind="activeTreeKind"
          :activeId="activeTreeId"
          @exitWorkspace="emit('exitWorkspace')"
          @collapse="leftDrawerOpen = false"
          @refresh="loadTree"
          @togglePin="togglePin"
          @clearPinned="clearPinned"
          @selectPaper="onSelectPaper"
          @selectMarkdown="onSelectMarkdown"
          @selectFigure="onSelectFigure"
          @openOcrWorkflow="onOpenOcrWorkflow" />
      </div>
    </div>

    <!-- 中栏：强对话与异构多模型圆桌（可与右侧功能区互换位置） -->
    <main
      ref="centerDockRef"
      class="centerDockWrap"
      :class="{ dockedRight: !effectiveNarrow && centerRightSwapped && !rightCollapsed }"
      :style="centerDockStyle">
      <div v-if="treeError" class="treeErrorBanner" role="alert">
        <icon-alert-circle :size="15" aria-hidden="true" />
        <span class="errText">{{ treeError }}</span>
        <actionButton variant="secondary" size="compact" compactTouch @click="loadTree">重试加载</actionButton>
      </div>

      <centerStagePanel
        ref="centerStageRef"
        :directory="directory"
        :pinnedRefs="pinnedRefs"
        :leftCollapsed="effectiveLeftCollapsed && !(centerRightSwapped && !effectiveNarrow && !rightCollapsed)"
        :rightCollapsed="effectiveRightCollapsed"
        :swapped="centerRightSwapped && !effectiveNarrow"
        @expandLeft="expandLeft"
        @expandRight="expandRight"
        @treeRefresh="loadTree"
        @cardSaved="onCardSaved" />
    </main>

    <!-- 桌面停靠右栏 / 窄屏抽屉（桌面下可与中间对话互换位置） -->
    <template v-if="!effectiveNarrow">
      <div
        v-show="!rightCollapsed"
        class="columnResizer right"
        :class="{ active: resizingSide === 'right' }"
        role="separator"
        aria-orientation="vertical"
        :aria-label="centerRightSwapped ? '调整右侧对话栏宽度（双击恢复默认）' : '调整右侧检视栏宽度（双击恢复默认）'"
        :aria-valuemin="minRightSlotWidth"
        :aria-valuemax="maxRightWidth"
        :aria-valuenow="effectiveColumnWidths.right"
        tabindex="0"
        :title="centerRightSwapped ? '拖拽调整右侧对话栏宽度，双击恢复默认' : '拖拽调整右栏宽度，双击恢复默认'"
        @pointerdown="onResizerPointerDown('right', $event)"
        @pointermove="onResizerPointerMove"
        @pointerup="finishResize"
        @pointercancel="finishResize"
        @lostpointercapture="finishResize()"
        @dblclick="resetColumnWidth('right')"
        @keydown="onResizerKeydown('right', $event)" />
      <div v-show="!rightCollapsed" ref="rightDockRef" class="rightDockWrap" :style="rightDockStyle">
        <rightInspectorPanel
          ref="rightInspectorRef"
          v-model:activeTab="inspectorTab"
          :directory="directory"
          :tree="tree"
          :selectedPaperSlug="selectedPaperSlug"
          :selectedMarkdown="selectedMarkdown"
          :selectedFigureId="selectedFigureId"
          :pinnedRefs="pinnedRefs"
          :canSwap="!effectiveNarrow"
          :swapped="centerRightSwapped"
          :showExpandLeft="centerRightSwapped && leftCollapsed"
          @collapse="rightCollapsed = true"
          @toggleSwap="toggleCenterRightSwap"
          @expandLeft="expandLeft"
          @togglePin="togglePin"
          @openPaper="onSelectPaper"
          @openOcrFromPaper="onOpenOcrFromPaper"
          @openOcrFromMarkdown="onOpenOcrFromMarkdown"
          @treeRefresh="loadTree" />
      </div>
    </template>
    <div
      v-else-if="rightDrawerOpen"
      class="drawerBackdrop right"
      role="presentation"
      @click.self="rightDrawerOpen = false">
      <div class="drawerSheet right" role="dialog" aria-label="上下文检视与图表留痕抽屉">
        <rightInspectorPanel
          ref="rightInspectorRef"
          v-model:activeTab="inspectorTab"
          :directory="directory"
          :tree="tree"
          :selectedPaperSlug="selectedPaperSlug"
          :selectedMarkdown="selectedMarkdown"
          :selectedFigureId="selectedFigureId"
          :pinnedRefs="pinnedRefs"
          @collapse="rightDrawerOpen = false"
          @togglePin="togglePin"
          @openPaper="onSelectPaper"
          @openOcrFromPaper="onOpenOcrFromPaper"
          @openOcrFromMarkdown="onOpenOcrFromMarkdown"
          @treeRefresh="loadTree" />
      </div>
    </div>

    <selectionQuoteMenu :root="workspaceRef" @action="onQuoteAction" />
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { IconAlertCircle } from "@tabler/icons-vue";
import {
  isAbortError,
  scienceApi,
  scienceErrorMessage,
  type PinnedReference,
  type ScienceMarkdownItem,
  type ScienceProjectSummary,
  type ScienceWorkspaceTree,
} from "../api";
import { useScienceHost } from "../host";
import type { ScienceQuote, ScienceQuoteAction } from "../quote";
import centerStagePanel from "./centerStage/centerStagePanel.vue";
import leftRailPanel from "./leftRail/leftRailPanel.vue";
import rightInspectorPanel, { type InspectorTab } from "./rightInspector/rightInspectorPanel.vue";
import selectionQuoteMenu from "./selectionQuoteMenu.vue";

const host = useScienceHost();
const {
  confirmDialog,
  narrowScreen,
  components: { actionButton },
} = host;

const props = defineProps<{
  directory: string;
  initialProject?: ScienceProjectSummary | null;
}>();

const emit = defineEmits<{ exitWorkspace: [] }>();

const tree = ref<ScienceWorkspaceTree | null>(null);
const loadingTree = ref(false);
const treeError = ref("");
const pinnedRefs = ref<PinnedReference[]>([]);

const leftCollapsed = ref(false);
const rightCollapsed = ref(false);
const leftDrawerOpen = ref(false);
const rightDrawerOpen = ref(false);
const mediaNarrow = ref(false);

const columnWidthStorageKey = "coda.science.columnWidths";
const swapStorageKey = "coda.science.swapCenterRight";
const defaultLeftWidth = 248;
const minLeftWidth = 200;
const maxLeftWidth = 420;
const defaultRightWidth = 440;
const minInspectorWidth = 320;
const maxRightWidth = 760;
const minChatWidth = 360;
const columnGapWidth = 12;
const workspaceOuterX = 24;

type ResizeSide = "left" | "right";
type FrozenFrame = { el: HTMLIFrameElement; prevWidth: string; prevHeight: string };
type ActiveResizeState = {
  side: ResizeSide;
  pointerId: number;
  target: HTMLElement;
  dockEl: HTMLElement | null;
  startX: number;
  startWidth: number;
  minWidth: number;
  maxWidth: number;
  currentWidth: number;
  frozenFrames: FrozenFrame[];
};
const workspaceRef = ref<HTMLElement>();
const leftDockRef = ref<HTMLElement>();
const centerDockRef = ref<HTMLElement>();
const rightDockRef = ref<HTMLElement>();
const containerWidth = ref(0);
const resizingSide = ref<ResizeSide | null>(null);

function clamp(value: number, min: number, max: number) {
  return Math.min(max, Math.max(min, value));
}

function loadSavedSwap() {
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
  } catch { /* 忽略本地存储配额异常 */ }
}

const centerRightSwapped = ref(loadSavedSwap());

function toggleCenterRightSwap() {
  centerRightSwapped.value = !centerRightSwapped.value;
  saveSwap(centerRightSwapped.value);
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
  } catch { /* 忽略本地存储配额异常 */ }
}

const initialColumnWidths = loadSavedColumnWidths();
const leftWidth = ref(initialColumnWidths.left);
const rightWidth = ref(initialColumnWidths.right);

const inspectorTab = ref<InspectorTab>("paper");
const selectedPaperSlug = ref<string | null>(null);
const selectedMarkdown = ref<ScienceMarkdownItem | null>(null);
const selectedFigureId = ref<string | null>(null);

const centerStageRef = ref<InstanceType<typeof centerStagePanel>>();
const rightInspectorRef = ref<InstanceType<typeof rightInspectorPanel>>();

let treeController: AbortController | undefined;
let narrowQuery: MediaQueryList | undefined;
let workspaceObserver: ResizeObserver | undefined;
let activeResize: ActiveResizeState | null = null;
let resizeRafId: number | null = null;
let initialSelectionDone = false;

const effectiveNarrow = computed(() => Boolean(narrowScreen?.value) || mediaNarrow.value);
const effectiveLeftCollapsed = computed(() => (effectiveNarrow.value ? !leftDrawerOpen.value : leftCollapsed.value));
const effectiveRightCollapsed = computed(() => (effectiveNarrow.value ? !rightDrawerOpen.value : rightCollapsed.value));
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

const centerDockStyle = computed(() =>
  !effectiveNarrow.value && centerRightSwapped.value && !rightCollapsed.value
    ? { width: `${effectiveColumnWidths.value.right}px` }
    : undefined,
);

const rightDockStyle = computed(() =>
  !effectiveNarrow.value && !centerRightSwapped.value
    ? { width: `${effectiveColumnWidths.value.right}px` }
    : undefined,
);

function maxAllowedWidth(side: ResizeSide) {
  const total = containerWidth.value || workspaceRef.value?.clientWidth || (typeof window !== "undefined" ? window.innerWidth : 1280);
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

function freezeEmbeddedFrames(): FrozenFrame[] {
  const frames: FrozenFrame[] = [];
  const root = workspaceRef.value;
  if (!root) return frames;
  for (const el of root.querySelectorAll<HTMLIFrameElement>("iframe")) {
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) continue;
    frames.push({ el, prevWidth: el.style.width, prevHeight: el.style.height });
    el.style.width = `${Math.round(rect.width)}px`;
    el.style.height = `${Math.round(rect.height)}px`;
  }
  return frames;
}

function restoreEmbeddedFrames(frames: FrozenFrame[]) {
  for (const item of frames) {
    item.el.style.width = item.prevWidth;
    item.el.style.height = item.prevHeight;
  }
}

function flushResizeFrame() {
  resizeRafId = null;
  if (!activeResize) return;
  const width = activeResize.currentWidth;
  if (activeResize.dockEl) {
    activeResize.dockEl.style.width = `${width}px`;
  }
  activeResize.target.setAttribute("aria-valuenow", String(width));
}

function onResizerPointerDown(side: ResizeSide, event: PointerEvent) {
  if (activeResize) return;
  if (event.pointerType === "mouse" && event.button !== 0) return;
  event.preventDefault();
  syncCompressedWidths();
  const target = event.currentTarget as HTMLElement;
  try { target.setPointerCapture(event.pointerId); } catch { /* 忽略模拟事件无捕获指针场景 */ }
  const startWidth = side === "left" ? effectiveColumnWidths.value.left : effectiveColumnWidths.value.right;
  const minWidth = side === "left" ? minLeftWidth : minRightSlotWidth.value;
  const maxWidth = maxAllowedWidth(side);
  const dockEl = side === "left"
    ? (leftDockRef.value ?? null)
    : (centerRightSwapped.value ? (centerDockRef.value ?? null) : (rightDockRef.value ?? null));
  const frozenFrames = freezeEmbeddedFrames();
  activeResize = {
    side,
    pointerId: event.pointerId,
    target,
    dockEl,
    startX: event.clientX,
    startWidth,
    minWidth,
    maxWidth,
    currentWidth: startWidth,
    frozenFrames,
  };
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

function finishResize(event?: PointerEvent) {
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
  if (finished.dockEl) {
    finished.dockEl.style.width = `${finished.currentWidth}px`;
  }
  if (finished.side === "left") {
    leftWidth.value = finished.currentWidth;
  } else {
    rightWidth.value = finished.currentWidth;
  }
  restoreEmbeddedFrames(finished.frozenFrames);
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

watch([effectiveNarrow, leftCollapsed, rightCollapsed, centerRightSwapped], () => {
  if (activeResize) finishResize();
});

const activeTreeKind = computed<"paper" | "markdown" | "figure" | null>(() => {
  if (inspectorTab.value === "paper" && selectedPaperSlug.value) return "paper";
  if (inspectorTab.value === "markdown" && selectedMarkdown.value) return "markdown";
  if (inspectorTab.value === "figure" && selectedFigureId.value) return "figure";
  return null;
});

const activeTreeId = computed<string | null>(() => {
  if (activeTreeKind.value === "paper") return selectedPaperSlug.value;
  if (activeTreeKind.value === "markdown") return selectedMarkdown.value?.path ?? null;
  if (activeTreeKind.value === "figure") return selectedFigureId.value;
  return null;
});

function syncNarrowMedia() {
  if (narrowQuery) mediaNarrow.value = narrowQuery.matches;
}

function onWindowKeydown(event: KeyboardEvent) {
  if (event.key !== "Escape") return;
  if (rightDrawerOpen.value) {
    rightDrawerOpen.value = false;
    return;
  }
  if (leftDrawerOpen.value) {
    leftDrawerOpen.value = false;
  }
}

onMounted(() => {
  if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
    narrowQuery = window.matchMedia("(max-width: 1100px)");
    syncNarrowMedia();
    narrowQuery.addEventListener("change", syncNarrowMedia);
  }
  if (workspaceRef.value) {
    containerWidth.value = workspaceRef.value.clientWidth;
    if (typeof ResizeObserver !== "undefined") {
      workspaceObserver = new ResizeObserver(([entry]) => {
        if (entry) containerWidth.value = Math.round(entry.contentRect.width);
      });
      workspaceObserver.observe(workspaceRef.value);
    }
  }
  window.addEventListener("keydown", onWindowKeydown);
});

onBeforeUnmount(() => {
  if (resizeRafId !== null) {
    cancelAnimationFrame(resizeRafId);
    resizeRafId = null;
  }
  if (activeResize) {
    restoreEmbeddedFrames(activeResize.frozenFrames);
    activeResize = null;
  }
  resizingSide.value = null;
  treeController?.abort();
  narrowQuery?.removeEventListener("change", syncNarrowMedia);
  workspaceObserver?.disconnect();
  window.removeEventListener("keydown", onWindowKeydown);
});

function pinnedStorageKey(dir: string) {
  return `coda.science.pinnedRefs:${dir}`;
}

function loadSavedPinnedRefs(dir: string): PinnedReference[] {
  if (!dir || typeof localStorage === "undefined") return [];
  try {
    const raw = localStorage.getItem(pinnedStorageKey(dir));
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(
      (item): item is PinnedReference =>
        Boolean(item && typeof item === "object" && typeof item.id === "string" && typeof item.title === "string"),
    );
  } catch {
    return [];
  }
}

function savePinnedRefs(dir: string, items: PinnedReference[]) {
  if (!dir || dir.startsWith("guidePreview://") || typeof localStorage === "undefined") return;
  try {
    if (items.length) localStorage.setItem(pinnedStorageKey(dir), JSON.stringify(items));
    else localStorage.removeItem(pinnedStorageKey(dir));
  } catch { /* 忽略本地存储配额异常 */ }
}

watch(
  () => props.directory,
  nextDir => {
    initialSelectionDone = false;
    tree.value = null;
    treeError.value = "";
    pinnedRefs.value = loadSavedPinnedRefs(nextDir);
    selectedPaperSlug.value = null;
    selectedMarkdown.value = null;
    selectedFigureId.value = null;
    leftDrawerOpen.value = false;
    rightDrawerOpen.value = false;
    if (nextDir) void loadTree();
  },
  { immediate: true },
);

async function loadTree() {
  if (!props.directory) return;
  if (props.directory.startsWith("guidePreview://")) {
    const previewTree: ScienceWorkspaceTree = {
      directory: props.directory,
      title: props.initialProject?.title || "Cross-Modal Evidence Alignment",
      literature: [
        {
          slug: "cross-modal-2025",
          title: "Cross-Modal Evidence Alignment in Long-Context Models",
          authors: ["L. Chen", "R. Patel", "S. Tan"],
          year: 2025,
          venue: "Nature Machine Intelligence",
          sourceType: "zotero",
          parseStatus: "ready",
          hasPdf: true,
          pageCount: 14,
        },
        {
          slug: "retrieval-cal-2024",
          title: "Long-Context Retrieval Calibration Under Sparse Citations",
          authors: ["A. Rossi", "M. Takahashi"],
          year: 2024,
          venue: "ACL",
          sourceType: "arxiv",
          parseStatus: "ready",
          hasPdf: true,
          pageCount: 11,
        },
        {
          slug: "chart-lineage-2025",
          title: "Reproducible Chart Lineage via Deterministic Hash Audits",
          authors: ["H. Müller", "J. Kim"],
          year: 2025,
          venue: "IEEE VIS",
          sourceType: "openalex",
          parseStatus: "ready",
          hasPdf: true,
          pageCount: 9,
        },
      ],
      knowledge: [
        {
          path: "knowledge/roundtable-consensus.md",
          slug: "roundtable-consensus",
          title: "表 2 消融实验三席位共识结论卡",
          kind: "knowledge",
          updatedAt: Date.now() - 20 * 60_000,
          voteSummary: "3/3 赞成",
        },
        {
          path: "knowledge/topicSeed.md",
          slug: "topicSeed",
          title: "研究课题与检索种子设定",
          kind: "knowledge",
          updatedAt: Date.now() - 3 * 3600_000,
        },
      ],
      figures: [
        {
          figId: "fig-convergence",
          title: "跨模态对齐收敛曲线对照",
          currentVersion: "v3",
          versionCount: 3,
          integrityStatus: "verified",
          updatedAt: "2026-12-03T18:40:00Z",
        },
      ],
      manuscripts: [
        {
          path: "manuscripts/section-4-ablation.md",
          slug: "section-4-ablation",
          title: "Section 4.2 · Ablation Study",
          kind: "manuscript",
          updatedAt: Date.now() - 55 * 60_000,
        },
      ],
    };
    tree.value = previewTree;
    pinnedRefs.value = [
      { kind: "paper", id: "cross-modal-2025", title: "Cross-Modal Evidence Alignment in Long-Context Models" },
      { kind: "knowledge", id: "knowledge/roundtable-consensus.md", title: "表 2 消融实验三席位共识结论卡" },
    ];
    selectedPaperSlug.value = "cross-modal-2025";
    selectedMarkdown.value = previewTree.knowledge[0] ?? null;
    selectedFigureId.value = "fig-convergence";
    inspectorTab.value = "markdown";
    initialSelectionDone = true;
    loadingTree.value = false;
    return;
  }
  treeController?.abort();
  treeController = new AbortController();
  loadingTree.value = true;
  treeError.value = "";
  try {
    const res = await scienceApi.getWorkspaceTree(props.directory, treeController.signal);
    if (!res.title && props.initialProject?.title) {
      res.title = props.initialProject.title;
    }
    tree.value = res;
    syncSelectionsAfterRefresh(res);
  } catch (error) {
    if (isAbortError(error)) return;
    treeError.value = scienceErrorMessage(error, "读取工作区目录失败");
  } finally {
    loadingTree.value = false;
  }
}

function syncSelectionsAfterRefresh(nextTree: ScienceWorkspaceTree) {
  if (pinnedRefs.value.length) {
    const validPaperIds = new Set(nextTree.literature.map(p => p.slug));
    const validMdIds = new Set([...nextTree.knowledge, ...nextTree.manuscripts].map(m => m.path));
    const filtered = pinnedRefs.value.filter(refItem =>
      refItem.kind === "paper" ? validPaperIds.has(refItem.id) : validMdIds.has(refItem.id),
    );
    if (filtered.length !== pinnedRefs.value.length) {
      pinnedRefs.value = filtered;
      savePinnedRefs(props.directory, filtered);
    }
  }
  if (selectedMarkdown.value) {
    const updatedMd = [...nextTree.knowledge, ...nextTree.manuscripts].find(
      item => item.path === selectedMarkdown.value?.path,
    );
    if (updatedMd) selectedMarkdown.value = updatedMd;
  }

  if (initialSelectionDone) return;
  initialSelectionDone = true;

  if (nextTree.literature.length) {
    selectedPaperSlug.value = nextTree.literature[0]!.slug;
    inspectorTab.value = "paper";
  } else if (nextTree.figures.length) {
    selectedFigureId.value = nextTree.figures[0]!.figId;
    inspectorTab.value = "figure";
  } else if (nextTree.knowledge.length) {
    const seed = nextTree.knowledge.find(item => item.path.endsWith("topicSeed.md")) ?? nextTree.knowledge[0]!;
    selectedMarkdown.value = seed;
    inspectorTab.value = "markdown";
  }
}

function togglePin(refItem: PinnedReference) {
  const index = pinnedRefs.value.findIndex(item => item.kind === refItem.kind && item.id === refItem.id);
  if (index >= 0) {
    pinnedRefs.value = pinnedRefs.value.filter((_, idx) => idx !== index);
  } else {
    pinnedRefs.value = [...pinnedRefs.value, refItem];
  }
  savePinnedRefs(props.directory, pinnedRefs.value);
}

function clearPinned() {
  pinnedRefs.value = [];
  savePinnedRefs(props.directory, []);
}

function expandLeft() {
  if (effectiveNarrow.value) {
    rightDrawerOpen.value = false;
    leftDrawerOpen.value = true;
  } else {
    leftCollapsed.value = false;
  }
}

function expandRight() {
  if (effectiveNarrow.value) {
    leftDrawerOpen.value = false;
    rightDrawerOpen.value = true;
  } else {
    rightCollapsed.value = false;
  }
}

async function ensureMarkdownFlushed(): Promise<boolean> {
  if (!rightInspectorRef.value?.isMarkdownDirty()) return true;
  await rightInspectorRef.value.flushMarkdownSave();
  if (!rightInspectorRef.value?.isMarkdownDirty()) return true;
  return confirmDialog
    .confirm("当前 Markdown 文档保存失败。继续操作将丢弃尚未保存的修改。", "文档尚未保存", {
      confirmButtonText: "丢弃修改并继续",
      cancelButtonText: "留在当前文档",
      type: "warning",
    })
    .then(() => true, () => false);
}

function onSelectPaper(slug: string) {
  selectedPaperSlug.value = slug;
  inspectorTab.value = "paper";
  if (effectiveNarrow.value) {
    leftDrawerOpen.value = false;
    rightDrawerOpen.value = true;
  } else {
    rightCollapsed.value = false;
  }
}

async function onSelectMarkdown(item: ScienceMarkdownItem) {
  if (selectedMarkdown.value && selectedMarkdown.value.path !== item.path) {
    const ok = await ensureMarkdownFlushed();
    if (!ok) return;
  }
  selectedMarkdown.value = item;
  inspectorTab.value = "markdown";
  if (effectiveNarrow.value) {
    leftDrawerOpen.value = false;
    rightDrawerOpen.value = true;
  } else {
    rightCollapsed.value = false;
  }
}

function onSelectFigure(figId: string) {
  selectedFigureId.value = figId;
  inspectorTab.value = "figure";
  if (effectiveNarrow.value) {
    leftDrawerOpen.value = false;
    rightDrawerOpen.value = true;
  } else {
    rightCollapsed.value = false;
  }
}

function onOpenOcrWorkflow() {
  inspectorTab.value = "ocrWorkflow";
  if (effectiveNarrow.value) {
    leftDrawerOpen.value = false;
    rightDrawerOpen.value = true;
  } else {
    rightCollapsed.value = false;
  }
}

function onOpenOcrFromPaper(slug: string) {
  selectedPaperSlug.value = slug;
  onOpenOcrWorkflow();
  rightInspectorRef.value?.openOcrFromPaper(slug);
}

function onOpenOcrFromMarkdown(path: string) {
  onOpenOcrWorkflow();
  rightInspectorRef.value?.openOcrFromMarkdown(path);
}

async function onCardSaved(item: ScienceMarkdownItem) {
  await loadTree();
  await onSelectMarkdown(item);
}

function onQuoteAction(action: ScienceQuoteAction, quote: ScienceQuote) {
  const stage = centerStageRef.value;
  if (!stage) return;
  if (action === "saveCard") {
    stage.saveQuoteAsCard(quote);
    return;
  }
  // 窄屏下抽屉盖住输入框，提问前先收起。
  if (effectiveNarrow.value) {
    leftDrawerOpen.value = false;
    rightDrawerOpen.value = false;
  }
  if (action === "ask") stage.quoteSelection(quote);
  else stage.quickAskQuote(quote, action);
}

defineExpose({
  isStreaming: () => centerStageRef.value?.isStreaming() ?? false,
  stopStream: () => centerStageRef.value?.stopStream(),
  isMarkdownDirty: () => rightInspectorRef.value?.isMarkdownDirty() ?? false,
  flushMarkdownSave: () => rightInspectorRef.value?.flushMarkdownSave() ?? Promise.resolve(),
});
</script>

<style scoped lang="scss">
.scienceWorkspace {
  display: flex;
  box-sizing: border-box;
  width: 100%;
  height: var(--appHeight);
  padding:
    max(var(--uiSpace12), var(--windowInsetTop, 0px))
    var(--uiSpace12)
    var(--uiSpace12)
    max(var(--uiSpace12), var(--modeSwitchRailOffset, 0px));
  color: var(--uiTextPrimary);
  overflow: hidden;

  &.standalone {
    padding-left: var(--uiSpace12);
  }

  &.narrow {
    padding-right: var(--uiSpace8);
    padding-bottom: var(--uiSpace8);
  }

  &.isResizing {
    cursor: col-resize;
    user-select: none;

    :deep(iframe),
    :deep(embed),
    :deep(object) {
      pointer-events: none;
    }

    // 拖拽列宽期间暂停高开销离屏模糊与滚动遮罩合成，保障 120Hz 跟手度（对齐 macLiveResizing 原则）。
    :deep(.inputShell) {
      -webkit-backdrop-filter: none;
      backdrop-filter: none;
      background: var(--uiBgElevated);
      transition: none;
    }

    :deep(.streamViewport) {
      -webkit-mask-image: none;
      mask-image: none;
    }

    :deep(.messageItem:not(:last-child)) {
      content-visibility: auto;
      contain-intrinsic-size: auto 240px;
    }
  }

  .leftDockWrap {
    order: 1;
  }

  .rightDockWrap {
    order: 5;
  }

  .leftDockWrap,
  .rightDockWrap {
    flex-shrink: 0;
    min-width: 0;
    height: 100%;
    min-height: 0;
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgSurface);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
    contain: layout style;
    overflow: hidden;
  }

  &.standalone :deep(.leftRail .railScroll) {
    padding-bottom: calc(var(--uiSpace64) + var(--uiSpace48));
  }

  .columnResizer {
    position: relative;
    z-index: 4;
    flex-shrink: 0;
    width: var(--uiSpace12);
    height: 100%;
    background: transparent;
    cursor: col-resize;
    touch-action: none;
    user-select: none;

    &.left { order: 2; }
    &.right { order: 4; }

    &::after {
      content: "";
      position: absolute;
      top: 50%;
      left: 50%;
      width: 3px;
      height: 36px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBorderControl);
      transform: translate(-50%, -50%) scaleY(0.75);
      opacity: 0;
      pointer-events: none;
      transition:
        opacity var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationFast) var(--uiEaseStandard),
        background-color var(--uiDurationFast) var(--uiEaseStandard);
    }

    &:hover::after {
      opacity: 0.72;
      transform: translate(-50%, -50%) scaleY(1);
    }

    &.active::after,
    &:focus-visible::after {
      opacity: 1;
      transform: translate(-50%, -50%) scaleY(1.15);
      background: var(--uiBrand);
    }

    &:focus-visible {
      outline: none;
    }

    @media (prefers-reduced-motion: reduce) {
      &::after {
        transition: none;
      }
    }
  }

  .centerDockWrap {
    order: 3;
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
    height: 100%;
    min-height: 0;
    contain: layout style;

    .treeErrorBanner {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      flex-shrink: 0;
      margin: 0 var(--uiSpace8) var(--uiSpace8);
      padding: var(--uiSpace6) var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
      font-size: var(--uiFontLabel);

      .errText { flex: 1; min-width: 0; }
    }
  }

  &.swapped:not(.narrow) {
    .rightDockWrap {
      order: 3;
      flex: 1;
    }

    .centerDockWrap {
      order: 5;

      &.dockedRight {
        flex: 0 0 auto;
      }
    }
  }

  .drawerBackdrop {
    position: fixed;
    inset: var(--windowInsetTop, 0px) 0 0;
    z-index: var(--uiZModeOverlay);
    display: flex;
    background: var(--uiScrim);

    &.right { justify-content: flex-end; }

    .drawerSheet {
      height: 100%;
      max-width: calc(100vw - var(--uiSpace32));
      background: var(--uiBgSurface);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowDialog);
      overflow: hidden;

      :deep(.leftRail) {
        width: min(280px, calc(100vw - var(--uiSpace32)));
        max-width: 100%;
      }

      :deep(.rightInspector) {
        width: min(480px, calc(100vw - var(--uiSpace32)));
        max-width: 100%;
      }
    }
  }
}
</style>
