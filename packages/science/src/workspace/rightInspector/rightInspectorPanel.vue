<template>
  <aside class="rightInspector" aria-label="上下文检视与图表留痕抽屉">
    <header class="inspectorTabs">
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
      <button
        type="button"
        class="collapseBtn"
        aria-label="收起右栏"
        title="收起右栏"
        @click="emit('collapse')">
        <icon-layout-sidebar-right-collapse :size="16" aria-hidden="true" />
      </button>
    </header>

    <div class="inspectorStage">
      <paperInspector
        v-show="activeTab === 'paper'"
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
        :pinnedRefs="pinnedRefs"
        @togglePin="emit('togglePin', $event)"
        @openPaper="emit('openPaper', $event)"
        @openOcrWorkflow="emit('openOcrFromMarkdown', $event)"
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
        :initialMarkdownPath="selectedMarkdown?.path ?? null"
        @treeRefresh="emit('treeRefresh')" />
    </div>
  </aside>
</template>

<script setup lang="ts">
import { ref } from "vue";
import { IconBook, IconChartLine, IconLayoutSidebarRightCollapse, IconNotes, IconScan } from "@tabler/icons-vue";
import type { PinnedReference, ScienceMarkdownItem, ScienceWorkspaceTree } from "../../api";
import figureInspector from "./figureInspector.vue";
import markdownInspector from "./markdownInspector.vue";
import ocrWorkflowInspector from "./ocrWorkflowInspector.vue";
import paperInspector from "./paperInspector.vue";

export type InspectorTab = "paper" | "markdown" | "figure" | "ocrWorkflow";

const tabs: readonly { id: InspectorTab; label: string; title: string; icon: typeof IconBook }[] = [
  { id: "paper", label: "文献", title: "文献对照阅读", icon: IconBook },
  { id: "markdown", label: "文稿", title: "知识卡片与文稿", icon: IconNotes },
  { id: "figure", label: "图表", title: "科研图表留痕", icon: IconChartLine },
  { id: "ocrWorkflow", label: "审校", title: "OCR 与三审三校工作流", icon: IconScan },
];

defineProps<{
  directory: string;
  tree: ScienceWorkspaceTree | null;
  activeTab: InspectorTab;
  selectedPaperSlug: string | null;
  selectedMarkdown: ScienceMarkdownItem | null;
  selectedFigureId: string | null;
  pinnedRefs: readonly PinnedReference[];
}>();

const emit = defineEmits<{
  "update:activeTab": [tab: InspectorTab];
  collapse: [];
  togglePin: [refItem: PinnedReference];
  openPaper: [slug: string];
  openOcrFromPaper: [slug: string];
  openOcrFromMarkdown: [path: string];
  treeRefresh: [];
}>();

const markdownRef = ref<InstanceType<typeof markdownInspector>>();
const ocrWorkflowRef = ref<InstanceType<typeof ocrWorkflowInspector>>();

defineExpose({
  isMarkdownDirty: () => markdownRef.value?.isDirty() ?? false,
  flushMarkdownSave: () => markdownRef.value?.flushSave() ?? Promise.resolve(),
  openOcrFromPaper: (slug: string) => ocrWorkflowRef.value?.openFromPaper(slug),
  openOcrFromMarkdown: (path: string) => ocrWorkflowRef.value?.openFromMarkdown(path),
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
    gap: var(--uiSpace6);
    flex-shrink: 0;
    height: 44px;
    padding: var(--uiSpace4) var(--uiSpace12) 0;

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
        gap: var(--uiSpace4);
        flex-shrink: 0;
        height: 34px;
        padding: 0 var(--uiSpace10);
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
          background: var(--uiBrandTintStrong);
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

    .collapseBtn {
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

      &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
    }
  }

  .inspectorStage {
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }
}

@media (prefers-reduced-motion: reduce) {
  .rightInspector .inspectorTabs .tabButtons .inspectorTabBtn::after {
    transition: none;
  }
}
</style>
