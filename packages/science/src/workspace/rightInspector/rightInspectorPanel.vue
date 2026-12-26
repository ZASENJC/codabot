<template>
  <aside class="rightInspector" aria-label="上下文检视与图表留痕抽屉">
    <header class="inspectorTabs" :class="{ reserveLeft, reserveRight }">
      <div class="tabRow">
        <div class="tabButtons" role="tablist" aria-label="检视器切换">
          <button
            v-for="tab in tabs"
            :key="tab.id"
            type="button"
            class="inspectorTabBtn"
            role="tab"
            :title="tab.title"
            :aria-selected="activeTab === tab.id"
            @click="emit('update:activeTab', tab.id)">
            <component :is="tab.icon" :size="14" aria-hidden="true" />
            <span>{{ tab.label }}</span>
          </button>
        </div>
      </div>
      <div class="inspectorActions">
        <transition name="sciCheckPop">
          <button
            v-if="maximized"
            type="button"
            class="inspectorChatToggle"
            :class="{ active: chatDrawerOpen }"
            :aria-pressed="chatDrawerOpen"
            title="从右侧滑出或收起 Coda 对话/圆桌抽屉"
            @click="emit('toggleChatDrawer')">
            <span v-if="streaming" class="liveDot" aria-hidden="true" />
            <icon-message-circle :size="14" aria-hidden="true" />
            <span>{{ chatDrawerOpen ? "收起 Coda" : "唤出 Coda" }}</span>
          </button>
        </transition>
        <button
          v-if="canMaximize"
          type="button"
          class="inspectorIconBtn"
          :class="{ active: enlarged }"
          :aria-pressed="enlarged"
          :aria-label="enlarged ? restoreLabel : '一键放大文稿/检视区'"
          :title="`${enlarged ? restoreLabel : '一键放大'}${maximizeHint ? ` (${maximizeHint})` : ''}`"
          @click="emit('toggleMaximize')">
          <icon-arrows-minimize v-if="enlarged" :size="16" aria-hidden="true" />
          <icon-arrows-maximize v-else :size="16" aria-hidden="true" />
        </button>
        <button
          v-if="canSwap && !maximized"
          type="button"
          class="inspectorIconBtn"
          :class="{ active: swapped }"
          :aria-pressed="swapped"
          :aria-label="swapped ? '恢复对话居中、功能区居右' : '互换对话与功能区位置'"
          :title="swapped ? '恢复对话居中、功能区居右' : '互换对话与功能区位置'"
          @click="emit('toggleSwap')">
          <icon-arrows-exchange :size="16" aria-hidden="true" />
        </button>
        <button
          v-if="closable"
          type="button"
          class="inspectorIconBtn"
          aria-label="收起右栏"
          title="收起右栏"
          @click="emit('collapse')">
          <icon-layout-sidebar-right :size="16" aria-hidden="true" />
        </button>
      </div>
    </header>

    <div class="inspectorStage">
      <paperInspector
        v-show="activeTab === 'paper'"
        ref="paperRef"
        :active="activeTab === 'paper'"
        :directory="directory"
        :slug="selectedPaperSlug"
        :pinnedRefs="pinnedRefs"
        @togglePin="emit('togglePin', $event)"
        @openOcrWorkflow="emit('openOcrFromPaper', $event)"
        @treeRefresh="emit('treeRefresh')" />
      <markdownInspector
        v-show="activeTab === 'markdown'"
        ref="markdownRef"
        :directory="directory"
        :item="selectedMarkdown"
        :papers="tree?.literature ?? []"
        :pinnedRefs="pinnedRefs"
        :maximized="maximized"
        @togglePin="emit('togglePin', $event)"
        @openPaper="(slug, page) => emit('openPaper', slug, page)"
        @openOcrWorkflow="emit('openOcrFromMarkdown', $event)"
        @switchDocument="emit('switchMarkdown', $event)"
        @requestRewrite="emit('requestRewrite', $event)"
        @requestRoundtableCritique="emit('requestRoundtableCritique', $event)"
        @quoteSelection="emit('quoteSelection', $event)"
        @saved="emit('treeRefresh')" />
      <figureInspector
        v-show="activeTab === 'figure'"
        :directory="directory"
        :figId="selectedFigureId"
        @treeRefresh="emit('treeRefresh')" />
      <ocrWorkflowInspector
        v-show="activeTab === 'ocrWorkflow'"
        ref="ocrWorkflowRef"
        :directory="directory"
        :tree="tree"
        :initialPaperSlug="selectedPaperSlug"
        :initialMarkdownPath="selectedMarkdown?.workspaceFile ? null : selectedMarkdown?.path ?? null"
        @treeRefresh="emit('treeRefresh')" />
      <div v-show="activeTab === 'memory'" class="memoryInspectorPane">
        <component
          :is="memoryPanel"
          ref="memoryPanelRef"
          :target="{ kind: 'science', directory, refreshKey: memoryRefreshKey }" />
      </div>
    </div>
  </aside>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import {
  IconArrowsExchange,
  IconArrowsMaximize,
  IconArrowsMinimize,
  IconBook,
  IconBrain,
  IconChartLine,
  IconLayoutSidebarRight,
  IconMessageCircle,
  IconNotes,
  IconScan,
} from "@tabler/icons-vue";
import type { PinnedReference, ScienceMarkdownItem, ScienceWorkspaceTree } from "../../api";
import { useScienceHost } from "../../host";
import figureInspector from "./figureInspector.vue";
import markdownInspector from "./markdownInspector.vue";
import ocrWorkflowInspector from "./ocrWorkflowInspector.vue";
import paperInspector from "./paperInspector.vue";

export type InspectorTab = "paper" | "markdown" | "figure" | "ocrWorkflow" | "memory";

const tabs: readonly { id: InspectorTab; label: string; title: string; icon: typeof IconBook }[] = [
  { id: "paper", label: "文献", title: "文献对照阅读", icon: IconBook },
  { id: "markdown", label: "文稿", title: "知识卡片与文稿", icon: IconNotes },
  { id: "figure", label: "图表", title: "科研图表留痕", icon: IconChartLine },
  { id: "ocrWorkflow", label: "审校", title: "OCR 与三审三校工作流", icon: IconScan },
  { id: "memory", label: "记忆", title: "本论文工作区专属记忆卡片", icon: IconBrain },
];

const props = defineProps<{
  directory: string;
  tree: ScienceWorkspaceTree | null;
  activeTab: InspectorTab;
  selectedPaperSlug: string | null;
  selectedMarkdown: ScienceMarkdownItem | null;
  selectedFigureId: string | null;
  pinnedRefs: readonly PinnedReference[];
  canSwap?: boolean;
  swapped?: boolean;
  canMaximize?: boolean;
  maximized?: boolean;
  /** 窄屏抽屉的放大态：只改抽屉宽度，没有唤出对话。 */
  drawerMaximized?: boolean;
  chatDrawerOpen?: boolean;
  streaming?: boolean;
  reserveLeft?: boolean;
  reserveRight?: boolean;
  closable?: boolean;
}>();

const emit = defineEmits<{
  "update:activeTab": [tab: InspectorTab];
  collapse: [];
  toggleSwap: [];
  toggleMaximize: [];
  toggleChatDrawer: [];
  togglePin: [refItem: PinnedReference];
  openPaper: [slug: string, page?: number];
  openOcrFromPaper: [slug: string];
  openOcrFromMarkdown: [path: string];
  switchMarkdown: [item: ScienceMarkdownItem];
  requestRewrite: [payload: { path: string; selectedText: string; instruction: string; contextBefore?: string; contextAfter?: string }];
  requestRoundtableCritique: [payload: { path: string; selectedText: string }];
  quoteSelection: [payload: { path: string; kind: "knowledge" | "manuscript"; title: string; text: string; comment?: string }];
  treeRefresh: [];
}>();

const { appShortcutHint, components: { memoryPanel } } = useScienceHost();
const enlarged = computed(() => Boolean(props.maximized || props.drawerMaximized));
const restoreLabel = computed(() => (props.drawerMaximized ? "还原右栏" : "还原三栏视图"));
const maximizeHint = computed(() => appShortcutHint?.("science.toggleMaximize") ?? "");
const paperRef = ref<InstanceType<typeof paperInspector>>();
const markdownRef = ref<InstanceType<typeof markdownInspector>>();
const ocrWorkflowRef = ref<InstanceType<typeof ocrWorkflowInspector>>();
const memoryPanelRef = ref<{ reload?: () => Promise<void> }>();
const memoryRefreshKey = ref("0");
let refreshCounter = 0;

watch(
  () => props.activeTab,
  next => {
    if (next === "memory") {
      memoryRefreshKey.value = String(++refreshCounter);
    }
  },
);

watch(
  () => props.streaming,
  (isStreaming, wasStreaming) => {
    if (wasStreaming && !isStreaming && props.activeTab === "memory") {
      memoryRefreshKey.value = String(++refreshCounter);
    }
  },
);

defineExpose({
  isMarkdownDirty: () => markdownRef.value?.isDirty() ?? false,
  flushMarkdownSave: () => markdownRef.value?.flushSave() ?? Promise.resolve(),
  reloadManuscriptSuggestions: () => markdownRef.value?.reloadSuggestions() ?? Promise.resolve(),
  insertIntoManuscript: (md: string) => markdownRef.value?.insertMarkdown(md),
  openPaperPage: (page?: number) => paperRef.value?.openPage(page),
  openOcrFromPaper: (slug: string) => ocrWorkflowRef.value?.openFromPaper(slug),
  openOcrFromMarkdown: (path: string) => ocrWorkflowRef.value?.openFromMarkdown(path),
  reloadMemory: () => memoryPanelRef.value?.reload?.() ?? Promise.resolve(),
});
</script>

<style scoped lang="scss">
.rightInspector {
  display: flex;
  flex-direction: column;
  width: 100%;
  min-width: 0;
  height: 100%;
  min-height: 0;
  background: transparent;
  color: var(--uiTextPrimary);

  .inspectorTabs {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace4);
    flex-shrink: 0;
    height: var(--sciencePanelHeaderHeight, 42px);
    padding: 0 var(--uiSpace8);
    transition:
      padding-left var(--uiDurationFold) var(--uiEaseOutExpo),
      padding-right var(--uiDurationFold) var(--uiEaseOutExpo);

    &.reserveLeft {
      padding-left: calc(var(--workspaceToggleInset, var(--uiSpace10)) - var(--scienceRightPlateInset, var(--uiSpace6)) + 28px + var(--uiSpace6));
    }

    &.reserveRight {
      padding-right: calc(var(--workspaceToggleInset, var(--uiSpace10)) - var(--scienceRightPlateInset, var(--uiSpace6)) + 28px + var(--uiSpace2));
    }

    .tabRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace4);
      flex: 1;
      min-width: 0;
    }

    .tabButtons {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace2);
      min-width: 0;
      overflow-x: auto;
      scrollbar-width: none;

      &::-webkit-scrollbar {
        display: none;
      }

      .inspectorTabBtn {
        position: relative;
        display: inline-flex;
        align-items: center;
        gap: 3px;
        flex-shrink: 0;
        height: 30px;
        padding: 0 var(--uiSpace6);
        border: 0;
        border-radius: var(--uiRadiusSm);
        background: transparent;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
        font-weight: 500;
        white-space: nowrap;
        cursor: pointer;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard);

        &::after {
          position: absolute;
          left: 50%;
          bottom: 2px;
          width: 20px;
          height: 2px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiBrand);
          transform: translateX(-50%) scaleX(0);
          opacity: 0;
          transition:
            transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy),
            opacity var(--uiDurationFast) var(--uiEaseStandard);
          content: "";
        }

        &:hover {
          background: var(--uiFillSubtle);
          color: var(--uiTextPrimary);
        }

        &:focus-visible {
          outline: none;
          background: var(--uiFocusPlate);
          color: var(--uiTextPrimary);
        }

        &[aria-selected="true"] {
          color: var(--uiTextPrimary);

          &::after {
            transform: translateX(-50%) scaleX(1);
            opacity: 1;
          }
        }
      }
    }

    .inspectorActions {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace2);
      flex-shrink: 0;
    }

    .inspectorChatToggle {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      height: 28px;
      padding: 0 var(--uiSpace10);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      font-weight: 500;
      cursor: pointer;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationInstant) var(--uiEaseStandard);

      &:hover {
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
      }

      &:active {
        transform: scale(0.97);
      }

      &.active {
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
      }

      .liveDot {
        width: 6px;
        height: 6px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrand);
      }
    }

    .inspectorIconBtn {
      display: grid;
      place-items: center;
      flex-shrink: 0;
      width: 28px;
      height: 28px;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      cursor: pointer;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationInstant) var(--uiEaseStandard);

      &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:active { transform: scale(0.94); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }

      &.active {
        background: var(--uiBrandTint);
        color: var(--uiBrandText);

        &:hover {
          background: var(--uiBrandContainer);
          color: var(--uiBrandText);
        }
      }
    }
  }

  .inspectorStage {
    flex: 1;
    min-height: 0;
    overflow: hidden;

    .memoryInspectorPane {
      box-sizing: border-box;
      height: 100%;
      padding: var(--uiSpace12) var(--uiSpace16) var(--uiSpace24);
      overflow-y: auto;
      overscroll-behavior: contain;
      scrollbar-width: none;

      &::-webkit-scrollbar {
        display: none;
      }
    }
  }
}

@media (prefers-reduced-motion: reduce) {
  .rightInspector .inspectorTabs,
  .rightInspector .inspectorTabs .tabButtons .inspectorTabBtn::after {
    transition: none;
  }
}
</style>
