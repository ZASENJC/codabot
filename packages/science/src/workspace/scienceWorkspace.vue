<template>
  <div class="scienceWorkspace" :class="{ narrow: effectiveNarrow }" :aria-busy="loadingTree && !tree">
    <!-- 桌面停靠左栏 / 窄屏抽屉 -->
    <template v-if="!effectiveNarrow">
      <div v-show="!leftCollapsed" class="leftDockWrap">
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

    <!-- 中栏：强对话与异构多模型圆桌 -->
    <main class="centerDockWrap">
      <div v-if="treeError" class="treeErrorBanner" role="alert">
        <icon-alert-circle :size="15" aria-hidden="true" />
        <span class="errText">{{ treeError }}</span>
        <actionButton variant="secondary" size="compact" compactTouch @click="loadTree">重试加载</actionButton>
      </div>

      <centerStagePanel
        ref="centerStageRef"
        :directory="directory"
        :pinnedRefs="pinnedRefs"
        :leftCollapsed="effectiveLeftCollapsed"
        :rightCollapsed="effectiveRightCollapsed"
        @expandLeft="expandLeft"
        @expandRight="expandRight"
        @treeRefresh="loadTree"
        @cardSaved="onCardSaved" />
    </main>

    <!-- 桌面停靠右栏 / 窄屏抽屉 -->
    <template v-if="!effectiveNarrow">
      <div v-show="!rightCollapsed" class="rightDockWrap">
        <rightInspectorPanel
          ref="rightInspectorRef"
          v-model:activeTab="inspectorTab"
          :directory="directory"
          :tree="tree"
          :selectedPaperSlug="selectedPaperSlug"
          :selectedMarkdown="selectedMarkdown"
          :selectedFigureId="selectedFigureId"
          :pinnedRefs="pinnedRefs"
          @collapse="rightCollapsed = true"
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
import centerStagePanel from "./centerStage/centerStagePanel.vue";
import leftRailPanel from "./leftRail/leftRailPanel.vue";
import rightInspectorPanel, { type InspectorTab } from "./rightInspector/rightInspectorPanel.vue";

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

const inspectorTab = ref<InspectorTab>("paper");
const selectedPaperSlug = ref<string | null>(null);
const selectedMarkdown = ref<ScienceMarkdownItem | null>(null);
const selectedFigureId = ref<string | null>(null);

const centerStageRef = ref<InstanceType<typeof centerStagePanel>>();
const rightInspectorRef = ref<InstanceType<typeof rightInspectorPanel>>();

let treeController: AbortController | undefined;
let narrowQuery: MediaQueryList | undefined;
let initialSelectionDone = false;

const effectiveNarrow = computed(() => Boolean(narrowScreen?.value) || mediaNarrow.value);
const effectiveLeftCollapsed = computed(() => (effectiveNarrow.value ? !leftDrawerOpen.value : leftCollapsed.value));
const effectiveRightCollapsed = computed(() => (effectiveNarrow.value ? !rightDrawerOpen.value : rightCollapsed.value));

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
  window.addEventListener("keydown", onWindowKeydown);
});

onBeforeUnmount(() => {
  treeController?.abort();
  narrowQuery?.removeEventListener("change", syncNarrowMedia);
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
  if (!dir || typeof localStorage === "undefined") return;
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
  padding-top: var(--windowInsetTop, 0px);
  background: var(--uiBgCanvas);
  color: var(--uiTextPrimary);
  overflow: hidden;

  .leftDockWrap {
    flex-shrink: 0;
    height: 100%;
    min-height: 0;
    border-right: 1px solid var(--uiBorderDefault);
  }

  .centerDockWrap {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
    height: 100%;
    min-height: 0;

    .treeErrorBanner {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      flex-shrink: 0;
      padding: var(--uiSpace6) var(--uiSpace12);
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
      font-size: var(--uiFontLabel);

      .errText { flex: 1; min-width: 0; }
    }
  }

  .rightDockWrap {
    flex-shrink: 0;
    height: 100%;
    min-height: 0;
    border-left: 1px solid var(--uiBorderDefault);
  }

  .drawerBackdrop {
    position: fixed;
    inset: var(--windowInsetTop, 0px) 0 0;
    z-index: var(--uiZFloatingPanel);
    display: flex;
    background: var(--uiScrim);

    &.right { justify-content: flex-end; }

    .drawerSheet {
      height: 100%;
      max-width: calc(100vw - var(--uiSpace32));
      background: var(--uiBgSurface);
      box-shadow: var(--uiShadowDialog);
      overflow: hidden;

      :deep(.leftRail) {
        max-width: 100%;
      }

      :deep(.rightInspector) {
        width: min(560px, calc(100vw - var(--uiSpace32)));
        max-width: 100%;
      }
    }
  }
}
</style>
