<template>
  <aside ref="panelRef" class="rightInspector" aria-label="代码文件、Git 变更与工程记忆检视栏">
    <header class="inspectorTabs">
      <div class="tabRow">
        <button
          v-if="showExpandLeft"
          type="button"
          class="inspectorIconBtn"
          aria-label="展开工程与会话栏"
          title="展开左栏"
          @click="emit('expandLeft')">
          <icon-layout-sidebar-left-expand :size="16" aria-hidden="true" />
        </button>
        <div class="tabButtons" role="tablist" aria-label="检视器切换">
          <button
            v-for="tab in inspectorTabs"
            :key="tab.id"
            type="button"
            class="inspectorTabBtn"
            role="tab"
            :title="tab.title"
            :aria-selected="activeTab === tab.id"
            @click="emit('update:activeTab', tab.id)">
            <component :is="tab.icon" :size="14" aria-hidden="true" />
            <span>{{ tab.label }}</span>
            <span
              v-if="tab.id === 'git' && gitChangedCount > 0"
              class="tabCountBadge tabularNums">
              {{ gitChangedCount > 99 ? "99+" : gitChangedCount }}
            </span>
            <span
              v-else-if="tab.id === 'remote' && (remoteConnectedCount ?? 0) > 0"
              class="tabCountBadge tabularNums">
              {{ (remoteConnectedCount ?? 0) > 99 ? "99+" : remoteConnectedCount }}
            </span>
            <span
              v-if="tab.id === 'remote' && remoteOverallTone"
              class="tabToneDot"
              :data-tone="remoteOverallTone"
              aria-hidden="true" />
          </button>
        </div>
      </div>

      <div class="inspectorActions">
        <button
          v-if="maximized"
          type="button"
          class="inspectorChatToggle"
          :class="{ active: chatDrawerOpen }"
          :aria-pressed="chatDrawerOpen"
          title="从右侧滑出或收起 Harness 对话抽屉"
          @click="emit('toggleChatDrawer')">
          <span v-if="streaming" class="liveDot" aria-hidden="true" />
          <icon-message-circle :size="14" aria-hidden="true" />
          <span>{{ chatDrawerOpen ? "收起对话" : "唤出对话" }}</span>
        </button>
        <button
          v-if="canMaximize"
          type="button"
          class="inspectorIconBtn"
          :class="{ active: maximized }"
          :aria-pressed="Boolean(maximized)"
          :aria-label="maximized ? '还原三栏视图' : '一键放大代码与变更检视区'"
          :title="maximized ? '还原三栏视图 (Cmd/Ctrl+Shift+M)' : '一键放大 (Cmd/Ctrl+Shift+M)'"
          @click="emit('toggleMaximize')">
          <icon-arrows-minimize v-if="maximized" :size="16" aria-hidden="true" />
          <icon-arrows-maximize v-else :size="16" aria-hidden="true" />
        </button>
        <button
          v-if="canSwap && !maximized"
          type="button"
          class="inspectorIconBtn"
          :class="{ active: swapped }"
          :aria-pressed="swapped"
          :aria-label="swapped ? '恢复对话居中、检视栏居右' : '互换对话与检视栏位置'"
          :title="swapped ? '恢复对话居中、检视栏居右' : '互换对话与检视栏位置'"
          @click="emit('toggleSwap')">
          <icon-arrows-exchange :size="16" aria-hidden="true" />
        </button>
        <button
          v-if="!maximized"
          type="button"
          class="inspectorIconBtn"
          :aria-label="swapped ? '收起检视栏' : '收起右栏'"
          :title="swapped ? '收起检视栏' : '收起右栏'"
          @click="emit('collapse')">
          <icon-layout-sidebar-right-collapse :size="16" aria-hidden="true" />
        </button>
      </div>
    </header>

    <div class="inspectorStage">
      <fileInspector
        v-show="activeTab === 'files'"
        ref="fileRef"
        :directory="directory"
        :active="activeTab === 'files'"
        :maximized="maximized"
        :wideSplit="isWide"
        :isGuidePreview="isGuidePreview"
        @fileSaved="gitRef?.refresh()" />
      <gitDiffInspector
        v-show="activeTab === 'git'"
        ref="gitRef"
        :directory="directory"
        :active="activeTab === 'git'"
        :maximized="maximized"
        :wideSplit="isWide"
        :isGuidePreview="isGuidePreview"
        @openFile="onOpenFileFromGit"
        @statusSummary="onGitStatusSummary"
        @branchSwitched="fileRef?.refreshQuietly()" />
      <div v-show="activeTab === 'memory'" class="memoryInspectorPane">
        <component
          :is="memoryPanel"
          v-if="!isGuidePreview"
          ref="memoryPanelRef"
          :target="{ kind: 'workspace', directory, refreshKey: memoryRefreshKey }" />
        <div v-else class="memoryPreviewNote">
          <icon-brain :size="20" aria-hidden="true" />
          <span>工程记忆将维护工作区 `.memory/MEMORY.md` 并与 Coda Bot 共享检索。</span>
        </div>
      </div>
      <div
        v-if="remoteTerminalEnabled && !isGuidePreview"
        v-show="activeTab === 'remote'"
        class="remoteInspectorPane">
        <remotePanel />
      </div>
      <div
        v-if="remoteTerminalEnabled && !isGuidePreview && remoteFilesOpened"
        v-show="activeTab === 'remoteFiles'"
        class="remoteInspectorPane">
        <fileBrowser :active="activeTab === 'remoteFiles'" />
      </div>
    </div>
  </aside>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch, type Component } from "vue";
import {
  IconArrowsExchange,
  IconArrowsMaximize,
  IconArrowsMinimize,
  IconBrain,
  IconCloud,
  IconFileCode,
  IconGitCompare,
  IconLayoutSidebarLeftExpand,
  IconLayoutSidebarRightCollapse,
  IconMessageCircle,
  IconServer,
} from "@tabler/icons-vue";
import { useHost } from "../host";
import fileBrowser from "../remote/files/fileBrowser.vue";
import { fileRevealRequest } from "../remote/files/fileReveal";
import remotePanel from "../remote/remotePanel.vue";
import { remoteTerminalEnabled } from "../remote/remoteSession";
import type { SyncTone } from "../remote/sync/syncFormat";
import fileInspector from "./fileInspector.vue";
import gitDiffInspector, { type GitSummary } from "./gitDiffInspector.vue";

// 右栏按注册表驱动 Tab 切换：包含本地文件、Git 变更、工程记忆，以及开启预览后接入的远程终端与远端文件。
export type HarnessInspectorTab = "files" | "git" | "memory" | "remote" | "remoteFiles";

type InspectorTabSpec = {
  id: HarnessInspectorTab;
  label: string;
  title: string;
  icon: Component;
};

const baseInspectorTabs: readonly InspectorTabSpec[] = [
  { id: "files", label: "文件", title: "工作区文件预览与编辑", icon: IconFileCode },
  { id: "git", label: "变更", title: "Git 状态与行级 Diff", icon: IconGitCompare },
  { id: "memory", label: "记忆", title: "工程记忆（.memory/MEMORY.md）", icon: IconBrain },
];

const remoteInspectorTabs: readonly InspectorTabSpec[] = [
  { id: "remote", label: "远程", title: "远程终端（VPS）", icon: IconServer },
  { id: "remoteFiles", label: "远端文件", title: "远端文件（VPS）", icon: IconCloud },
];

const { components: { memoryPanel } } = useHost();

const props = defineProps<{
  directory: string;
  activeTab: HarnessInspectorTab;
  canSwap?: boolean;
  swapped?: boolean;
  canMaximize?: boolean;
  maximized?: boolean;
  chatDrawerOpen?: boolean;
  streaming?: boolean;
  showExpandLeft?: boolean;
  isGuidePreview?: boolean;
  remoteConnectedCount?: number;
  remoteOverallTone?: SyncTone | "";
}>();

const inspectorTabs = computed<readonly InspectorTabSpec[]>(() =>
  remoteTerminalEnabled && !props.isGuidePreview
    ? [...baseInspectorTabs, ...remoteInspectorTabs]
    : baseInspectorTabs,
);

const emit = defineEmits<{
  "update:activeTab": [tab: HarnessInspectorTab];
  collapse: [];
  toggleSwap: [];
  toggleMaximize: [];
  toggleChatDrawer: [];
  expandLeft: [];
  gitSummary: [summary: GitSummary];
}>();

const panelRef = ref<HTMLElement>();
const fileRef = ref<InstanceType<typeof fileInspector>>();
const gitRef = ref<InstanceType<typeof gitDiffInspector>>();
const memoryPanelRef = ref<{ reload?: () => Promise<void> }>();
const isWide = ref(false);
const gitChangedCount = ref(0);
const memoryRefreshKey = ref("0");
const remoteFilesOpened = ref(props.activeTab === "remoteFiles");
let refreshCounter = 0;
let panelObserver: ResizeObserver | undefined;

function onGitStatusSummary(summary: GitSummary) {
  gitChangedCount.value = summary.changedCount;
  emit("gitSummary", summary);
}

function onOpenFileFromGit(path: string) {
  emit("update:activeTab", "files");
  void fileRef.value?.openFile(path);
}

function refreshAfterTurn() {
  void gitRef.value?.refresh();
  if (props.activeTab === "files") {
    void fileRef.value?.refreshQuietly();
  } else if (props.activeTab === "memory") {
    memoryRefreshKey.value = String(++refreshCounter);
  }
}

watch(
  () => props.activeTab,
  next => {
    if (next === "memory") {
      memoryRefreshKey.value = String(++refreshCounter);
    } else if (next === "remoteFiles") {
      remoteFilesOpened.value = true;
    }
  },
);

// 远程终端里点开目录或「在远端文件中显示」：切到「远端文件」标签，由文件栏取走请求。
watch(fileRevealRequest, request => {
  if (request && remoteTerminalEnabled && !props.isGuidePreview) emit("update:activeTab", "remoteFiles");
});

onMounted(() => {
  if (panelRef.value && typeof ResizeObserver !== "undefined") {
    panelObserver = new ResizeObserver(([entry]) => {
      if (entry) isWide.value = entry.contentRect.width >= 620;
    });
    panelObserver.observe(panelRef.value);
  }
});

onBeforeUnmount(() => {
  panelObserver?.disconnect();
});

defineExpose({
  openFile: (path: string) => {
    emit("update:activeTab", "files");
    return fileRef.value?.openFile(path);
  },
  refreshGit: () => gitRef.value?.refresh(),
  refreshAfterTurn,
  isDirty: () => fileRef.value?.isDirty() ?? false,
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
    height: 42px;
    padding: var(--uiSpace4) var(--uiSpace8) 0;
    -webkit-user-select: none;
    user-select: none;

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

      &::-webkit-scrollbar { display: none; }

      .inspectorTabBtn {
        position: relative;
        display: inline-flex;
        align-items: center;
        gap: 4px;
        flex-shrink: 0;
        height: 30px;
        padding: 0 var(--uiSpace8);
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

        .tabCountBadge {
          display: inline-flex;
          align-items: center;
          justify-content: center;
          min-width: 16px;
          height: 16px;
          padding: 0 4px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillDefault);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          font-weight: 600;
          line-height: 1;
        }

        .tabToneDot {
          display: inline-block;
          flex-shrink: 0;
          width: 6px;
          height: 6px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiTextDisabled);

          &[data-tone="synced"] { background: var(--uiSuccessIcon); }
          &[data-tone="transferring"] { background: var(--uiInfoIcon); }
          &[data-tone="attention"] { background: var(--uiWarningIcon); }
          &[data-tone="paused"] { background: var(--uiTextSecondary); }
          &[data-tone="error"] { background: var(--uiDangerIcon); }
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

      &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:active { transform: scale(0.97); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
      &.active { background: var(--uiFillStrong); color: var(--uiTextPrimary); }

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

      &::-webkit-scrollbar { display: none; }

      .memoryPreviewNote {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        padding: var(--uiSpace12);
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillSubtle);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
      }
    }

    .remoteInspectorPane {
      display: flex;
      flex-direction: column;
      box-sizing: border-box;
      width: 100%;
      height: 100%;
      min-height: 0;
      padding: var(--uiSpace4) var(--uiSpace8) var(--uiSpace8);
      overflow: hidden;
    }
  }

  .tabularNums { font-variant-numeric: tabular-nums; }
}

@media (prefers-reduced-motion: reduce) {
  .rightInspector .inspectorTabs .tabButtons .inspectorTabBtn::after {
    transition: none;
  }
}
</style>
