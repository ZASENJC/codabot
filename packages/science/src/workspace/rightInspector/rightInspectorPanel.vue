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

const tabs: readonly { id: InspectorTab; label: string; icon: typeof IconBook }[] = [
  { id: "paper", label: "文献对照", icon: IconBook },
  { id: "markdown", label: "知识与文稿", icon: IconNotes },
  { id: "figure", label: "图表留痕", icon: IconChartLine },
  { id: "ocrWorkflow", label: "OCR 审校", icon: IconScan },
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
  width: clamp(380px, 38vw, 620px);
  height: 100%;
  min-height: 0;
  background: var(--uiBgSurface);
  color: var(--uiTextPrimary);

  .inspectorTabs {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    flex-shrink: 0;
    height: 48px;
    padding: 0 var(--uiSpace12);
    border-bottom: 1px solid var(--uiBorderSubtle);

    .tabButtons {
      display: inline-flex;
      gap: var(--uiSpace4);
      padding: var(--uiSpace2);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);

      .inspectorTabBtn {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        height: 28px;
        padding: 0 var(--uiSpace12);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        font-weight: 500;
        cursor: pointer;

        &:hover { color: var(--uiTextPrimary); }
        &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
        &[aria-selected="true"] {
          background: var(--uiBgElevated);
          box-shadow: var(--uiShadowFloat);
          color: var(--uiTextPrimary);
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
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
    }
  }

  .inspectorStage {
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }
}
</style>
