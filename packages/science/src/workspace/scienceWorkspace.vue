<template>
  <div
    ref="workspaceRef"
    class="scienceWorkspace"
    :class="{
      narrow: effectiveNarrow,
      standalone: Boolean(host.isStandaloneApp),
      swapped: centerRightSwapped,
      maximized: !effectiveNarrow && inspectorMaximized,
      chatDrawerOpen: !effectiveNarrow && inspectorMaximized && maximizedChatOpen,
      isResizing: resizingSide !== null,
    }"
    :aria-busy="loadingTree && !tree">
    <!-- 左右侧边栏缩放展开按钮：始终固定在工作区最左侧 / 最右侧，不随侧栏收放或中右互换位移 -->
    <button
      type="button"
      class="workspaceSidebarToggle left electrobun-webkit-app-region-no-drag"
      :aria-expanded="leftSidebarOpen"
      :aria-label="leftSidebarOpen ? '收起左栏' : '展开左栏'"
      :title="leftToggleTitle"
      @click="toggleLeftSidebar">
      <icon-layout-sidebar :size="16" aria-hidden="true" />
    </button>
    <button
      type="button"
      class="workspaceSidebarToggle right electrobun-webkit-app-region-no-drag"
      :aria-expanded="rightSidebarOpen"
      :aria-label="rightSidebarOpen ? '收起右栏' : '展开右栏'"
      :title="rightSidebarOpen ? '收起右栏' : '展开右栏'"
      @click="toggleRightSidebar">
      <icon-layout-sidebar-right :size="16" aria-hidden="true" />
    </button>

    <!-- 桌面停靠左栏 / 窄屏抽屉 -->
    <template v-if="!effectiveNarrow">
      <div
        ref="leftDockRef"
        class="leftDockWrap"
        :class="{ isCollapsed: leftDockHidden }"
        :style="{ '--dockWidth': `${effectiveColumnWidths.left}px` }"
        :inert="leftDockHidden || undefined"
        :aria-hidden="leftDockHidden || undefined">
        <div class="dockInner">
          <leftRailPanel
            :directory="directory"
            :tree="tree"
            :loading="loadingTree"
            :pinnedRefs="pinnedRefs"
            :activeKind="activeTreeKind"
            :activeId="activeTreeId"
            reserveLeft
            @exitWorkspace="emit('exitWorkspace')"
            @refresh="loadTree"
            @togglePin="togglePin"
            @clearPinned="clearPinned"
            @selectPaper="onSelectPaper"
            @selectMarkdown="onSelectMarkdown"
            @selectFigure="onSelectFigure"
            @openOcrWorkflow="onOpenOcrWorkflow" />
        </div>
      </div>
      <div
        class="columnResizer left"
        :class="{ active: resizingSide === 'left', isCollapsed: leftDockHidden }"
        role="separator"
        aria-orientation="vertical"
        aria-label="调整左侧文献栏宽度（双击恢复默认）"
        :aria-valuemin="minLeftWidth"
        :aria-valuemax="maxLeftWidth"
        :aria-valuenow="effectiveColumnWidths.left"
        :aria-hidden="leftDockHidden || undefined"
        :tabindex="leftDockHidden ? -1 : 0"
        title="拖拽调整左栏宽度，双击恢复默认"
        @pointerdown="onResizerPointerDown('left', $event)"
        @pointermove="onResizerPointerMove"
        @pointerup="finishResize"
        @pointercancel="finishResize"
        @lostpointercapture="finishResize()"
        @dblclick="resetColumnWidth('left')"
        @keydown="onResizerKeydown('left', $event)" />
    </template>
    <template v-else>
      <transition name="sciDrawerLeft">
        <div
          v-if="leftDrawerOpen"
          class="drawerBackdrop left"
          role="presentation"
          @click.self="leftDrawerOpen = false">
          <div class="windowDragRegion electrobun-webkit-app-region-drag" aria-hidden="true" />
          <div class="drawerSheet left" role="dialog" aria-label="文献与知识脉络抽屉">
            <leftRailPanel
              :directory="directory"
              :tree="tree"
              :loading="loadingTree"
              :pinnedRefs="pinnedRefs"
              :activeKind="activeTreeKind"
              :activeId="activeTreeId"
              showCollapseButton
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
      </transition>
    </template>

    <!-- 中栏与右栏共用一个底板：中栏直接铺在共用底板上，右栏自带圆角分割底板并带轻微明度区隔 -->
    <div class="workspacePlate">
      <!-- 中栏：强对话与异构多模型圆桌（可与右侧功能区互换位置） -->
      <main
        ref="centerDockRef"
        class="centerDockWrap"
        :class="{ dockedRight: !effectiveNarrow && centerRightSwapped && !rightCollapsed && !inspectorMaximized }"
        :style="centerDockStyle"
        :inert="centerDockHidden || undefined"
        :aria-hidden="centerDockHidden || undefined">
        <div class="centerDockInner">
          <transition name="sciPanelDown">
            <div v-if="treeError" class="treeErrorBanner" role="alert">
              <icon-alert-circle :size="15" aria-hidden="true" />
              <span class="errText">{{ treeError }}</span>
              <actionButton variant="secondary" size="compact" compactTouch @click="loadTree">重试加载</actionButton>
            </div>
          </transition>

          <centerStagePanel
            ref="centerStageRef"
            :directory="directory"
            :pinnedRefs="pinnedRefs"
            :reserveLeft="stageReserveLeft"
            :reserveRight="stageReserveRight"
            @treeRefresh="loadTree"
            @cardSaved="onCardSaved"
            @openQuote="onOpenBoundQuote"
            @manuscriptSuggestionsUpdated="onManuscriptSuggestionsUpdated"
            @convertRoundtableToSuggestions="onConvertRoundtableToSuggestions" />
        </div>
      </main>

      <!-- 桌面停靠右栏（位于共用底板内，自带圆角分割底板；桌面下可与中间对话互换位置） -->
      <template v-if="!effectiveNarrow">
        <div
          class="columnResizer right"
          :class="{ active: resizingSide === 'right', isCollapsed: rightResizerHidden }"
          role="separator"
          aria-orientation="vertical"
          :aria-label="centerRightSwapped ? '调整右侧对话栏宽度（双击恢复默认）' : '调整右侧检视栏宽度（双击恢复默认）'"
          :aria-valuemin="minRightSlotWidth"
          :aria-valuemax="maxRightWidth"
          :aria-valuenow="effectiveColumnWidths.right"
          :aria-hidden="rightResizerHidden || undefined"
          :tabindex="rightResizerHidden ? -1 : 0"
          :title="centerRightSwapped ? '拖拽调整右侧对话栏宽度，双击恢复默认' : '拖拽调整右栏宽度，双击恢复默认'"
          @pointerdown="onResizerPointerDown('right', $event)"
          @pointermove="onResizerPointerMove"
          @pointerup="finishResize"
          @pointercancel="finishResize"
          @lostpointercapture="finishResize()"
          @dblclick="resetColumnWidth('right')"
          @keydown="onResizerKeydown('right', $event)" />
        <div
          ref="rightDockRef"
          class="rightDockWrap"
          :class="{ isCollapsed: rightDockHidden }"
          :style="rightDockStyle"
          :inert="rightDockHidden || undefined"
          :aria-hidden="rightDockHidden || undefined">
          <div class="dockInner rightSplitPlate">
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
              :canMaximize="!effectiveNarrow"
              :maximized="!effectiveNarrow && inspectorMaximized"
              :chatDrawerOpen="maximizedChatOpen"
              :streaming="centerStageRef?.isStreaming() ?? false"
              :reserveLeft="inspectorReserveLeft"
              :reserveRight="inspectorReserveRight"
              @toggleSwap="toggleCenterRightSwap"
              @toggleMaximize="toggleInspectorMaximize"
              @toggleChatDrawer="maximizedChatOpen = !maximizedChatOpen"
              @togglePin="togglePin"
              @openPaper="onSelectPaper"
              @openOcrFromPaper="onOpenOcrFromPaper"
              @openOcrFromMarkdown="onOpenOcrFromMarkdown"
              @switchMarkdown="onSelectMarkdown"
              @requestRewrite="onRequestRewrite"
              @requestRoundtableCritique="onRequestRoundtableCritique"
              @quoteSelection="onEditorQuoteSelection"
              @treeRefresh="loadTree" />
          </div>
        </div>
      </template>
    </div>

    <!-- 窄屏右侧抽屉 -->
    <template v-if="effectiveNarrow">
      <transition name="sciDrawerRight">
        <div
          v-if="rightDrawerOpen"
          class="drawerBackdrop right"
          role="presentation"
          @click.self="rightDrawerOpen = false">
          <div class="windowDragRegion electrobun-webkit-app-region-drag" aria-hidden="true" />
          <div class="drawerSheet right" :class="{ maximized: rightDrawerMaximized }" role="dialog" aria-label="上下文检视与图表留痕抽屉">
            <rightInspectorPanel
              ref="rightInspectorRef"
              v-model:activeTab="inspectorTab"
              :directory="directory"
              :tree="tree"
              :selectedPaperSlug="selectedPaperSlug"
              :selectedMarkdown="selectedMarkdown"
              :selectedFigureId="selectedFigureId"
              :pinnedRefs="pinnedRefs"
              closable
              canMaximize
              :drawerMaximized="rightDrawerMaximized"
              @toggleMaximize="toggleInspectorMaximize"
              @collapse="rightDrawerOpen = false"
              @togglePin="togglePin"
              @openPaper="onSelectPaper"
              @openOcrFromPaper="onOpenOcrFromPaper"
              @openOcrFromMarkdown="onOpenOcrFromMarkdown"
              @switchMarkdown="onSelectMarkdown"
              @requestRewrite="onRequestRewrite"
              @requestRoundtableCritique="onRequestRoundtableCritique"
              @quoteSelection="onEditorQuoteSelection"
              @treeRefresh="loadTree" />
          </div>
        </div>
      </transition>
    </template>

    <selectionQuoteMenu
      :root="workspaceRef"
      :active="quoteMenuActive"
      :contextKey="quoteContextKey"
      @action="onQuoteAction" />

    <!-- 选择或新建目标文稿弹窗（用于划词插入文稿 / 圆桌转修改建议） -->
    <modalDialog v-model="manuscriptPicker.open" width="440px" alignCenter>
      <template #header="{ titleId, titleClass }">
        <span :id="titleId" :class="titleClass">
          {{ manuscriptPicker.mode === "insertQuote" ? "选择要插入的论文文稿" : "选择要生成修改建议的文稿" }}
        </span>
      </template>

      <div class="pickerModalBody">
        <div v-if="tree?.manuscripts.length" class="pickerGroup">
          <p class="pickerLabel">已有文稿</p>
          <ul class="pickerDocList">
            <li v-for="doc in tree.manuscripts" :key="doc.path">
              <button type="button" class="pickerDocBtn" @click="confirmPickManuscript(doc)">
                <span class="docName">{{ doc.title || doc.slug }}</span>
                <span class="docRelPath">{{ doc.path }}</span>
              </button>
            </li>
          </ul>
        </div>

        <div class="pickerCreateBox">
          <p class="pickerLabel">或新建文稿</p>
          <div class="createRow">
            <textInput
              v-model="manuscriptPicker.newTitle"
              maxlength="100"
              placeholder="输入新文稿名称（如 introduction）"
              @keydown.enter.prevent="createAndPickManuscript" />
            <actionButton
              variant="ink"
              size="compact"
              :loading="manuscriptPicker.creating"
              :disabled="!manuscriptPicker.newTitle.trim() || manuscriptPicker.creating"
              @click="createAndPickManuscript">
              新建并继续
            </actionButton>
          </div>
        </div>
      </div>

      <template #footer>
        <actionButton variant="secondary" size="small" @click="manuscriptPicker.open = false">取消</actionButton>
      </template>
    </modalDialog>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { IconAlertCircle, IconLayoutSidebar, IconLayoutSidebarRight } from "@tabler/icons-vue";
import {
  isAbortError,
  scienceApi,
  scienceErrorMessage,
  type PinnedReference,
  type ScienceMarkdownItem,
  type ScienceProjectSummary,
  type ScienceWorkspaceTree,
} from "../api";
import { sanitizeFolderSlug } from "../format";
import { useScienceHost } from "../host";
import {
  buildManuscriptRewritePrompt,
  buildManuscriptRoundtablePrompt,
  buildRoundtableToSuggestionPrompt,
  formatManuscriptQuoteBlock,
  type ScienceQuote,
  type ScienceQuoteAction,
} from "../quote";
import centerStagePanel from "./centerStage/centerStagePanel.vue";
import leftRailPanel from "./leftRail/leftRailPanel.vue";
import rightInspectorPanel, { type InspectorTab } from "./rightInspector/rightInspectorPanel.vue";
import selectionQuoteMenu from "./selectionQuoteMenu.vue";

const host = useScienceHost();
const {
  confirmDialog,
  narrowScreen,
  pane,
  toast,
  components: { actionButton, modalDialog, textInput },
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
const inspectorMaximized = ref(false);
// 窄屏右侧抽屉铺满工作区；与桌面放大态分开记，抽屉收起再打开时保持上次的大小。
const rightDrawerMaximized = ref(false);
const maximizedChatOpen = ref(false);
const mediaNarrow = ref(false);

const manuscriptPicker = reactive<{
  open: boolean;
  mode: "insertQuote" | "convertRoundtable";
  pendingBlock: string;
  pendingSynthesis: string;
  newTitle: string;
  creating: boolean;
}>({
  open: false,
  mode: "insertQuote",
  pendingBlock: "",
  pendingSynthesis: "",
  newTitle: "",
  creating: false,
});

function toggleInspectorMaximize() {
  if (effectiveNarrow.value) {
    // 抽屉没开时直接以放大态打开。
    rightDrawerMaximized.value = !rightDrawerOpen.value || !rightDrawerMaximized.value;
    leftDrawerOpen.value = false;
    rightDrawerOpen.value = true;
    return;
  }
  inspectorMaximized.value = !inspectorMaximized.value;
  if (inspectorMaximized.value) {
    rightCollapsed.value = false;
  } else {
    maximizedChatOpen.value = false;
  }
}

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

// 分屏时按所在分区宽度判断（视口媒体查询只反映整个窗口）；单屏时分区就是视口，与媒体查询一致。
const effectiveNarrow = computed(() => Boolean(narrowScreen?.value) || (pane ? pane.size().width <= 1100 : mediaNarrow.value));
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
const leftToggleTitle = computed(() => {
  const label = leftSidebarOpen.value ? "收起左栏" : "展开左栏";
  const hint = host.appShortcutHint?.("toggleSidebar");
  return hint ? `${label} (${hint})` : label;
});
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

const centerDockStyle = computed<Record<string, string> | undefined>(() =>
  !effectiveNarrow.value && centerRightSwapped.value && !inspectorMaximized.value
    ? { "--dockWidth": `${effectiveColumnWidths.value.right}px` }
    : undefined,
);

const rightDockStyle = computed<Record<string, string> | undefined>(() =>
  !effectiveNarrow.value
    ? { "--dockWidth": `${effectiveColumnWidths.value.right}px` }
    : undefined,
);

function maxAllowedWidth(side: ResizeSide) {
  const total = containerWidth.value || workspaceRef.value?.clientWidth || (pane?.size().width ?? (typeof window !== "undefined" ? window.innerWidth : 1280));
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
    activeResize.dockEl.style.setProperty("--dockWidth", `${width}px`);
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
    finished.dockEl.style.setProperty("--dockWidth", `${finished.currentWidth}px`);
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

// 跨断点时带上放大状态。
watch(effectiveNarrow, narrow => {
  if (narrow) {
    rightDrawerMaximized.value = inspectorMaximized.value;
  } else if (rightDrawerOpen.value) {
    rightCollapsed.value = false;
    inspectorMaximized.value = rightDrawerMaximized.value;
    if (!inspectorMaximized.value) maximizedChatOpen.value = false;
  }
});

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
  if (workspaceRef.value?.closest("[inert]")) return;
  // 分屏时只有活动分区响应 Esc，另一个分区里的 Esc 不收起这里的对话与抽屉。
  if (pane && !pane.isActive()) return;
  if (event.key !== "Escape") return;
  if (!effectiveNarrow.value && inspectorMaximized.value && maximizedChatOpen.value) {
    maximizedChatOpen.value = false;
    return;
  }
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
  if (selectedMarkdown.value && !selectedMarkdown.value.workspaceFile) {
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

function toggleLeftSidebar() {
  if (effectiveNarrow.value) {
    if (leftDrawerOpen.value) {
      leftDrawerOpen.value = false;
    } else {
      rightDrawerOpen.value = false;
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

function toggleRightSidebar() {
  if (effectiveNarrow.value) {
    if (rightDrawerOpen.value) {
      rightDrawerOpen.value = false;
    } else {
      leftDrawerOpen.value = false;
      rightDrawerOpen.value = true;
    }
    return;
  }
  if (!rightDockHidden.value) {
    inspectorMaximized.value = false;
    maximizedChatOpen.value = false;
    rightCollapsed.value = true;
    return;
  }
  rightCollapsed.value = false;
}

// 页面留在后台或被遮挡时不响应宿主转来的快捷键。
function isFrontmost() {
  const el = workspaceRef.value;
  return Boolean(el && !el.closest("[inert]") && el.getClientRects().length && (!host.appMode || host.appMode.value === "science"));
}

// Ctrl/⌘+B：收放左栏（窄屏为左侧抽屉）。
host.useMenuCommand?.("toggleSidebar", () => {
  if (!isFrontmost()) return;
  toggleLeftSidebar();
});

// 默认 ⇧⌘M：放大右栏 / 还原三栏（键位可在「设置 → 通用 → 快捷键」改）；窄屏放大 / 还原右侧抽屉。
host.useMenuCommand?.("science.toggleMaximize", () => {
  if (isFrontmost()) toggleInspectorMaximize();
});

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

function onSelectPaper(slug: string, page?: number) {
  selectedPaperSlug.value = slug;
  inspectorTab.value = "paper";
  if (effectiveNarrow.value) {
    leftDrawerOpen.value = false;
    rightDrawerOpen.value = true;
  } else {
    rightCollapsed.value = false;
  }
  if (page && page > 0) {
    void nextTick(() => rightInspectorRef.value?.openPaperPage(page));
  }
}

async function onSelectMarkdown(item: ScienceMarkdownItem): Promise<boolean> {
  // 同一文件可从文稿组（可编辑）与「其他文件」（只读）两处打开，换入口也要先保存。
  if (selectedMarkdown.value && (selectedMarkdown.value.path !== item.path || Boolean(selectedMarkdown.value.workspaceFile) !== Boolean(item.workspaceFile))) {
    const ok = await ensureMarkdownFlushed();
    if (!ok) return false;
  }
  selectedMarkdown.value = item;
  inspectorTab.value = "markdown";
  if (effectiveNarrow.value) {
    leftDrawerOpen.value = false;
    rightDrawerOpen.value = true;
  } else {
    rightCollapsed.value = false;
  }
  return true;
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

function resolveCiteKeyForQuote(quote: ScienceQuote): string | undefined {
  if (quote.kind !== "paper" || !quote.paperSlug) return undefined;
  const matched = tree.value?.literature.find(item => item.slug === quote.paperSlug);
  return matched?.citeKey || quote.paperSlug;
}

async function applyInsertToManuscript(doc: ScienceMarkdownItem, block: string) {
  const switched = await onSelectMarkdown(doc);
  if (!switched || selectedMarkdown.value?.path !== doc.path) return;
  await nextTick();
  rightInspectorRef.value?.insertIntoManuscript(block);
  toast.success(`已插入到「${doc.title || doc.slug}」`);
}

function dispatchRoundtableToSuggestions(docPath: string, synthesisContent: string) {
  const stage = centerStageRef.value;
  if (!stage) return;
  if (!effectiveNarrow.value && inspectorMaximized.value) {
    maximizedChatOpen.value = true;
  }
  const prompt = buildRoundtableToSuggestionPrompt({ path: docPath, synthesisContent });
  stage.sendQuickSinglePrompt(prompt);
}

async function confirmPickManuscript(doc: ScienceMarkdownItem) {
  manuscriptPicker.open = false;
  if (manuscriptPicker.mode === "insertQuote") {
    await applyInsertToManuscript(doc, manuscriptPicker.pendingBlock);
    manuscriptPicker.pendingBlock = "";
  } else {
    dispatchRoundtableToSuggestions(doc.path, manuscriptPicker.pendingSynthesis);
    manuscriptPicker.pendingSynthesis = "";
  }
}

async function createAndPickManuscript() {
  const title = manuscriptPicker.newTitle.trim();
  if (!title || manuscriptPicker.creating) return;
  manuscriptPicker.creating = true;
  const slug = sanitizeFolderSlug(title);
  const path = `manuscript/${slug}.md`;
  try {
    await scienceApi.saveKnowledge({
      directory: props.directory,
      path,
      content: `# ${title}\n\n`,
      createOnly: true,
    });
    await loadTree();
    const created: ScienceMarkdownItem = tree.value?.manuscripts.find(m => m.path === path) ?? {
      path,
      slug,
      title,
      kind: "manuscript",
    };
    manuscriptPicker.newTitle = "";
    await confirmPickManuscript(created);
  } catch (error) {
    toast.error(scienceErrorMessage(error, "新建文稿失败"));
  } finally {
    manuscriptPicker.creating = false;
  }
}

function onOpenBoundQuote(quote: ScienceQuote) {
  if (quote.kind === "paper" && quote.paperSlug) {
    onSelectPaper(quote.paperSlug, quote.page);
    return;
  }
  if ((quote.kind === "manuscript" || quote.kind === "knowledge") && quote.path) {
    const allDocs = [...(tree.value?.manuscripts ?? []), ...(tree.value?.knowledge ?? [])];
    const found = allDocs.find(item => item.path === quote.path);
    if (found) {
      void onSelectMarkdown(found);
      return;
    }
    toast.info(`未在当前工作区找到「${quote.path}」`);
  }
}

// 引用气泡是显示类状态：分屏时 Science 在屏上就保留（不论是否活动分区）。
const quoteMenuActive = computed(() =>
  (pane?.isVisible() ?? (!host.appMode || host.appMode.value === "science"))
  && !manuscriptPicker.open,
);
const quoteContextKey = computed(() =>
  `${props.directory}\0${centerStageRef.value?.activeSessionId ?? ""}\0${inspectorTab.value}\0${selectedPaperSlug.value ?? ""}\0${selectedMarkdown.value?.path ?? ""}`,
);

function onQuoteAction(action: ScienceQuoteAction, quote: ScienceQuote, done?: (accepted: boolean) => void) {
  const stage = centerStageRef.value;
  if (!stage) {
    done?.(false);
    return;
  }
  if (action === "saveCard") {
    stage.saveQuoteAsCard(quote);
    done?.(true);
    return;
  }
  if (action === "insertManuscript") {
    const block = formatManuscriptQuoteBlock(quote, resolveCiteKeyForQuote(quote));
    if (inspectorTab.value === "markdown" && selectedMarkdown.value?.kind === "manuscript" && !selectedMarkdown.value.workspaceFile) {
      rightInspectorRef.value?.insertIntoManuscript(block);
      toast.success(`已插入到「${selectedMarkdown.value.title || selectedMarkdown.value.slug}」`);
      done?.(true);
      return;
    }
    manuscriptPicker.mode = "insertQuote";
    manuscriptPicker.pendingBlock = block;
    manuscriptPicker.pendingSynthesis = "";
    manuscriptPicker.newTitle = "";
    manuscriptPicker.open = true;
    done?.(true);
    return;
  }
  // 窄屏下「解释 / 翻译」立即发送并收起抽屉查看回复；「引用回复」保留当前阅读抽屉便于继续多选引用。
  if (action === "ask") {
    if (!effectiveNarrow.value && inspectorMaximized.value) {
      maximizedChatOpen.value = true;
    }
    const result = stage.quoteSelection(quote, { focus: false });
    const accepted = result === "added" || result === "updated" || result === "duplicate";
    if (result === "added" && effectiveNarrow.value && (leftDrawerOpen.value || rightDrawerOpen.value)) {
      toast.info("已添加到引用列表");
    }
    done?.(accepted);
    return;
  }
  if (effectiveNarrow.value) {
    leftDrawerOpen.value = false;
    rightDrawerOpen.value = false;
  } else if (inspectorMaximized.value) {
    maximizedChatOpen.value = true;
  }
  stage.quickAskQuote(quote, action);
  done?.(true);
}

function onRequestRewrite(payload: {
  path: string;
  selectedText: string;
  instruction: string;
  contextBefore?: string;
  contextAfter?: string;
}) {
  const stage = centerStageRef.value;
  if (!stage) return;
  if (effectiveNarrow.value) rightDrawerOpen.value = false;
  else if (inspectorMaximized.value) maximizedChatOpen.value = true;
  const prompt = buildManuscriptRewritePrompt(payload);
  stage.sendQuickSinglePrompt(prompt);
}

function onRequestRoundtableCritique(payload: { path: string; selectedText: string }) {
  const stage = centerStageRef.value;
  if (!stage) return;
  if (effectiveNarrow.value) rightDrawerOpen.value = false;
  else if (inspectorMaximized.value) maximizedChatOpen.value = true;
  const prompt = buildManuscriptRoundtablePrompt(payload);
  stage.sendQuickRoundtablePrompt(prompt);
}

function onEditorQuoteSelection(payload: {
  path: string;
  kind: "knowledge" | "manuscript";
  title: string;
  text: string;
  comment?: string;
}) {
  const stage = centerStageRef.value;
  if (!stage) return;
  if (!effectiveNarrow.value && inspectorMaximized.value) maximizedChatOpen.value = true;
  const result = stage.quoteSelection(
    {
      text: payload.text,
      comment: payload.comment,
      kind: payload.kind,
      title: payload.title,
      path: payload.path,
    },
    { focus: false },
  );
  if (result === "added" && effectiveNarrow.value && rightDrawerOpen.value) {
    toast.info("已添加到引用列表");
  }
}

function onConvertRoundtableToSuggestions(payload: { synthesisContent: string; entryId?: string }) {
  if (selectedMarkdown.value && !selectedMarkdown.value.workspaceFile) {
    dispatchRoundtableToSuggestions(selectedMarkdown.value.path, payload.synthesisContent);
    return;
  }
  const manuscripts = tree.value?.manuscripts ?? [];
  if (manuscripts.length === 1) {
    dispatchRoundtableToSuggestions(manuscripts[0]!.path, payload.synthesisContent);
    return;
  }
  manuscriptPicker.mode = "convertRoundtable";
  manuscriptPicker.pendingSynthesis = payload.synthesisContent;
  manuscriptPicker.pendingBlock = "";
  manuscriptPicker.newTitle = "";
  manuscriptPicker.open = true;
}

async function onManuscriptSuggestionsUpdated(updatedPath: string) {
  await loadTree();
  if (selectedMarkdown.value?.path === updatedPath && inspectorTab.value === "markdown") {
    await rightInspectorRef.value?.reloadManuscriptSuggestions();
    toast.success("已生成文稿修改建议，可在正文内联逐条审阅");
    return;
  }
  const found = [...(tree.value?.manuscripts ?? []), ...(tree.value?.knowledge ?? [])].find(
    item => item.path === updatedPath,
  );
  if (found) {
    toast.info({
      message: `「${found.title || found.slug}」收到新的修改建议，点击前往审阅`,
      onClick: () => {
        void onSelectMarkdown(found);
      },
    });
  }
}

defineExpose({
  isStreaming: () => centerStageRef.value?.isStreaming() ?? false,
  stopStream: () => centerStageRef.value?.stopStream(),
  createNewSession: () => centerStageRef.value?.createNewSession(),
  isMarkdownDirty: () => rightInspectorRef.value?.isMarkdownDirty() ?? false,
  flushMarkdownSave: () => rightInspectorRef.value?.flushMarkdownSave() ?? Promise.resolve(),
});
</script>

<style scoped lang="scss">
.scienceWorkspace {
  // 对齐 Harness 三栏底板重排（D71）：左栏无底色透明，中栏与右栏共用一张 16px bgSurface 圆角底板，
  // 右栏内嵌 6px 边距的 12px 圆角分割底板并以轻微明度区分（--uiBgSplitPlate，含 10-bit / macGlass 适配）。
  --scienceRightPlateBg: var(--uiBgSplitPlate);
  --scienceRightPlateInset: var(--uiSpace6);
  --workspacePadTop: max(var(--uiSpace12), var(--windowInsetTop, 0px), var(--windowControlsTop, 0px));
  --workspacePadRight: var(--uiSpace12);
  --workspacePadBottom: var(--uiSpace12);
  --workspacePadLeft: max(var(--uiSpace12), var(--modeSwitchRailOffset, 0px));
  --workspaceToggleInset: var(--uiSpace10);

  position: relative;
  display: flex;
  box-sizing: border-box;
  width: 100%;
  height: var(--appHeight);
  padding:
    var(--workspacePadTop)
    var(--workspacePadRight)
    var(--workspacePadBottom)
    var(--workspacePadLeft);
  color: var(--uiTextPrimary);
  overflow: hidden;

  &.standalone {
    --workspacePadLeft: var(--uiSpace12);
  }

  &.narrow {
    --workspacePadRight: var(--uiSpace8);
    --workspacePadBottom: var(--uiSpace8);
  }

  .workspaceSidebarToggle {
    position: absolute;
    top: calc(var(--workspacePadTop) + var(--workspaceToggleInset));
    z-index: 6;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;
    -webkit-app-region: no-drag;
    app-region: no-drag;
    -webkit-user-select: none;
    user-select: none;
    transition:
      background-color var(--uiDurationFast) var(--uiEaseStandard),
      color var(--uiDurationFast) var(--uiEaseStandard),
      transform var(--uiDurationInstant) var(--uiEaseStandard);

    &.left {
      left: calc(var(--workspacePadLeft) + var(--workspaceToggleInset));
    }

    &.right {
      right: calc(var(--workspacePadRight) + var(--workspaceToggleInset));
    }

    &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
    &:active:not(:disabled) { transform: scale(0.94); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }
  }

  &.isResizing {
    cursor: col-resize;
    user-select: none;

    .workspacePlate,
    .leftDockWrap,
    .rightDockWrap,
    .centerDockWrap,
    .columnResizer,
    .dockInner,
    .centerDockInner,
    :deep(.stageTopBar),
    :deep(.inspectorTabs) {
      transition: none !important;
    }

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

  // 左侧文献与知识脉络栏：取消底色卡片，直接承接页面基底（浅/深画布或 macGlass 原生玻璃）。
  .leftDockWrap {
    order: 1;
    display: flex;
    flex: 0 0 auto;
    justify-content: flex-end;
    width: var(--dockWidth);
    min-width: 0;
    height: 100%;
    min-height: 0;
    opacity: 1;
    border-radius: 0;
    background: transparent;
    box-shadow: none;
    contain: layout style;
    overflow: hidden;
    --railPadX: var(--uiSpace4);
    transition:
      width var(--uiDurationFold) var(--uiEaseOutExpo),
      opacity var(--uiDurationBase) var(--uiEaseOutExpo);

    > .dockInner {
      flex: 0 0 auto;
      width: var(--dockWidth);
      height: 100%;
      min-height: 0;
      transform: translateX(0);
      transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle);
    }

    &.isCollapsed {
      width: 0;
      opacity: 0;
      pointer-events: none;
      transition:
        width var(--uiDurationSlow) var(--uiEaseOutExpo),
        opacity var(--uiDurationFast) var(--uiEaseExit);

      > .dockInner {
        transform: translateX(-16px);
        transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);
      }
    }
  }

  // 中栏与右栏共用一张 16px 圆角底板；中栏直接铺于底板上，右栏在底板内自成圆角分割底板。
  .workspacePlate {
    order: 3;
    display: flex;
    flex: 1 1 0%;
    min-width: 0;
    height: 100%;
    min-height: 0;
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgSurface);
    box-shadow: none;
    contain: layout style;
    overflow: hidden;
  }

  .rightDockWrap {
    order: 3;
    display: flex;
    flex: 0 0 auto;
    justify-content: flex-start;
    box-sizing: border-box;
    width: var(--dockWidth);
    min-width: 0;
    height: 100%;
    min-height: 0;
    padding: var(--scienceRightPlateInset) var(--scienceRightPlateInset) var(--scienceRightPlateInset) 0;
    opacity: 1;
    contain: layout style;
    overflow: hidden;
    --sciencePanelHeaderHeight: var(--uiControlMd);
    transition:
      width var(--uiDurationFold) var(--uiEaseOutExpo),
      padding var(--uiDurationFold) var(--uiEaseOutExpo),
      opacity var(--uiDurationBase) var(--uiEaseOutExpo);

    > .dockInner {
      flex: 0 0 auto;
      width: calc(var(--dockWidth) - var(--scienceRightPlateInset));
      height: 100%;
      min-height: 0;
      border-radius: var(--uiRadiusControl);
      background: var(--scienceRightPlateBg);
      box-shadow: none;
      overflow: hidden;
      transform: translateX(0);
      transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle);
    }

    &.isCollapsed {
      width: 0;
      padding-right: 0;
      opacity: 0;
      pointer-events: none;
      transition:
        width var(--uiDurationSlow) var(--uiEaseOutExpo),
        padding var(--uiDurationSlow) var(--uiEaseOutExpo),
        opacity var(--uiDurationFast) var(--uiEaseExit);

      > .dockInner {
        transform: translateX(16px);
        transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);
      }
    }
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
    opacity: 1;
    overflow: hidden;
    background: transparent;
    cursor: col-resize;
    touch-action: none;
    user-select: none;
    transition:
      width var(--uiDurationFold) var(--uiEaseOutExpo),
      opacity var(--uiDurationBase) var(--uiEaseOutExpo);

    &.left { order: 2; }
    &.right { order: 2; }

    &.isCollapsed {
      width: 0;
      opacity: 0;
      pointer-events: none;
      transition:
        width var(--uiDurationSlow) var(--uiEaseOutExpo),
        opacity var(--uiDurationFast) var(--uiEaseExit);
    }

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
      background: var(--uiAccent);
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
    order: 1;
    display: flex;
    flex-direction: column;
    flex: 1 1 0%;
    min-width: 0;
    height: 100%;
    min-height: 0;
    background: transparent;
    contain: layout style;

    > .centerDockInner {
      display: flex;
      flex-direction: column;
      flex: 1 1 auto;
      width: 100%;
      min-width: 0;
      height: 100%;
      min-height: 0;
    }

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
    .workspacePlate {
      .rightDockWrap {
        order: 1;
        flex: 1 1 0%;
        justify-content: flex-end;
        width: auto;
        padding: var(--scienceRightPlateInset) 0 var(--scienceRightPlateInset) var(--scienceRightPlateInset);
        transition:
          flex-grow var(--uiDurationFold) var(--uiEaseOutExpo),
          padding var(--uiDurationFold) var(--uiEaseOutExpo),
          opacity var(--uiDurationBase) var(--uiEaseOutExpo);

        > .dockInner {
          flex: 1 1 auto;
          width: 100%;
          min-width: 320px;
        }

        &.isCollapsed {
          flex: 0 0 0%;
          width: 0;
          padding-left: 0;
          opacity: 0;
          pointer-events: none;
          transition:
            flex-grow var(--uiDurationSlow) var(--uiEaseOutExpo),
            padding var(--uiDurationSlow) var(--uiEaseOutExpo),
            opacity var(--uiDurationFast) var(--uiEaseExit);

          > .dockInner {
            transform: translateX(-16px);
          }
        }
      }

      .centerDockWrap {
        order: 3;
        flex: 1 1 var(--dockWidth);
        transition: flex-grow var(--uiDurationSlow) var(--uiEaseOutExpo);

        &.dockedRight {
          flex: 0 0 var(--dockWidth);
          transition: flex-grow var(--uiDurationFold) var(--uiEaseOutExpo);
        }
      }
    }
  }

  &.maximized:not(.narrow) {
    .workspacePlate {
      .rightDockWrap {
        order: 1;
        flex: 1 1 0%;
        width: auto;
        padding: var(--scienceRightPlateInset);
        opacity: 1;

        > .dockInner {
          flex: 1 1 auto;
          width: 100%;
          min-width: 0;
          transform: none;
        }
      }

      .centerDockWrap {
        display: flex;
        flex-direction: row;
        justify-content: flex-start;
        order: 3;
        flex: 0 0 0px;
        width: 0;
        opacity: 0;
        pointer-events: none;
        overflow: hidden;
        border-radius: 0;
        background: transparent;
        box-shadow: none;
        transition:
          width var(--uiDurationSlow) var(--uiEaseOutExpo),
          flex-basis var(--uiDurationSlow) var(--uiEaseOutExpo),
          opacity var(--uiDurationFast) var(--uiEaseExit);

        > .centerDockInner {
          flex: 0 0 auto;
          width: min(420px, 44cqw);
          transform: translateX(16px);
          transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);
        }
      }
    }

    &.chatDrawerOpen .workspacePlate .centerDockWrap {
      flex: 0 0 min(420px, 44cqw);
      width: min(420px, 44cqw);
      opacity: 1;
      pointer-events: auto;
      transition:
        width var(--uiDurationFold) var(--uiEaseOutExpo),
        flex-basis var(--uiDurationFold) var(--uiEaseOutExpo),
        opacity var(--uiDurationBase) var(--uiEaseOutExpo);

      > .centerDockInner {
        transform: translateX(0);
        transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle);
      }
    }
  }

  .pickerModalBody {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);

    .pickerLabel {
      margin: 0 0 var(--uiSpace6);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      font-weight: 600;
    }

    .pickerDocList {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);
      max-height: 200px;
      margin: 0;
      padding: 0;
      list-style: none;
      overflow-y: auto;

      .pickerDocBtn {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace8);
        width: 100%;
        padding: var(--uiSpace8) var(--uiSpace10);
        border: 1px solid var(--uiBorderSubtle);
        border-radius: var(--uiRadiusSm);
        background: var(--uiBgSurface);
        color: var(--uiTextPrimary);
        text-align: left;
        cursor: pointer;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          border-color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationInstant) var(--uiEaseStandard);

        &:hover {
          border-color: var(--uiBrand);
          background: var(--uiBrandTint);
        }

        &:active {
          transform: scale(0.985);
        }

        .docName {
          font-size: var(--uiFontBodySm);
          font-weight: 500;
        }

        .docRelPath {
          color: var(--uiTextTertiary);
          font-family: var(--uiFontMono);
          font-size: var(--uiFontCaption);
        }
      }
    }

    .createRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
    }
  }

  // 遮罩铺满整页（分屏时铺满所在分区）；抽屉与工作区同一套外边距起排，避开窗口按钮与一级入口导航轨。
  // 遮罩盖住了全局拖动带，里面另放一条，顶边仍可拖动窗口。
  .drawerBackdrop {
    position: absolute;
    inset: 0;
    z-index: var(--uiZModeOverlay);
    display: flex;
    box-sizing: border-box;
    padding:
      var(--workspacePadTop)
      var(--workspacePadRight)
      var(--workspacePadBottom)
      var(--workspacePadLeft);
    background: var(--uiScrim);

    &.right { justify-content: flex-end; }

    // 只在放大 / 还原时过渡宽度；进出场期间不写，免得盖掉滑入滑出的 transform 过渡。
    &:not([class*="-active"]) .drawerSheet.right {
      transition: width var(--uiDurationFold) var(--uiEaseOutExpo);
    }

    .drawerSheet {
      height: 100%;
      border-radius: var(--uiRadiusMd);
      // 抽屉压在对话之上，用实色底：macGlass 下 --uiBgSurface 半透明，会透出后面的内容。
      background: var(--uiBgElevated);
      box-shadow: var(--uiShadowModal);
      overflow: hidden;

      &.left { width: min(280px, 100%); }

      &.right {
        width: min(480px, calc(100% - var(--uiSpace32)));

        &.maximized { width: 100%; }
      }
    }
  }
}

html.macLiveResizing .scienceWorkspace {
  .workspacePlate,
  .leftDockWrap,
  .rightDockWrap,
  .centerDockWrap,
  .columnResizer,
  .dockInner,
  .centerDockInner,
  :deep(.stageTopBar),
  :deep(.inspectorTabs) {
    transition: none !important;
  }
}

@media (prefers-reduced-motion: reduce) {
  .scienceWorkspace {
    .workspacePlate,
    .leftDockWrap,
    .rightDockWrap,
    .centerDockWrap,
    .columnResizer,
    .dockInner,
    .centerDockInner,
    .drawerBackdrop:not([class*="-active"]) .drawerSheet.right,
    :deep(.stageTopBar),
    :deep(.inspectorTabs),
    .pickerModalBody .pickerDocList .pickerDocBtn {
      transition: none;
    }

    .leftDockWrap.isCollapsed > .dockInner,
    .rightDockWrap.isCollapsed > .dockInner,
    &.swapped:not(.narrow) .workspacePlate .rightDockWrap.isCollapsed > .dockInner,
    &.maximized:not(.narrow) .workspacePlate .centerDockWrap > .centerDockInner {
      transform: none;
    }
  }
}
</style>
