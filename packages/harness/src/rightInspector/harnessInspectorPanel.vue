<template>
  <aside ref="panelRef" class="rightInspector" :aria-label="remoteFace ? '远程终端与远端文件' : '代码文件、Git 变更、工程记忆与浏览器检视栏'">
    <!-- 右栏两个面：检视面（文件 / 变更 / 记忆）与远程面（终端 / 远端文件，顶栏在 remotePanel 里），各用各的顶栏、互不混排；
         收放与放大由工作区最右侧固定按钮控制，两面切换由中栏远程开关触发。 -->
    <header
      v-show="!remoteFace"
      class="inspectorTabs"
      :class="{ 'electrobun-webkit-app-region-drag': windowDrag, reserveLeft, reserveRight }">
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
        </button>
        <div
          v-if="browserTabOpen && browserPane && !isGuidePreview"
          class="browserTabWrap"
          :class="{ active: activeTab === 'browser' }">
          <button
            type="button"
            class="inspectorTabBtn browserTabBtn"
            role="tab"
            title="受控浏览器"
            :aria-selected="activeTab === 'browser'"
            @click="emit('update:activeTab', 'browser')">
            <icon-browser :size="14" aria-hidden="true" />
            <span>浏览器</span>
            <span
              v-if="browserAttention || browserControl === 'human' || browserRunning"
              class="browserTabDot"
              :class="{
                attention: browserAttention,
                human: !browserAttention && browserControl === 'human',
              }"
              aria-hidden="true" />
          </button>
          <button
            type="button"
            class="browserTabCloseBtn"
            aria-label="关闭浏览器栏"
            title="关闭浏览器栏"
            @click.stop="emit('closeBrowserTab')">
            <icon-x :size="12" aria-hidden="true" />
          </button>
        </div>
      </div>
      <dockActions v-bind="dockProps" v-on="dockEvents" />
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
        :active="activeTab === 'git' && panelOpen !== false"
        :maximized="maximized"
        :wideSplit="isWide"
        :isGuidePreview="isGuidePreview"
        :beforeCheckout="beforeCheckout"
        :beforeDiscard="beforeDiscard"
        @openFile="onOpenFileFromGit"
        @filesChanged="fileRef?.refreshAfterTurn()"
        @statusSummary="onGitStatusSummary"
        @branchSwitched="fileRef?.refreshAfterTurn()"
        @quote="(item, done) => emit('quote', item, done)" />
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
        v-if="browserPane && browserTabOpen && !isGuidePreview"
        v-show="activeTab === 'browser'"
        class="browserInspectorPane">
        <component
          :is="browserPane"
          :active="activeTab === 'browser' && Boolean(browserActive)"
          :sessionId="browserSessionId"
          :directory="directory"
          @update:sessionId="emit('update:browserSessionId', $event)" />
      </div>
      <!-- 远程面常驻挂载（隐藏时其中的连接、对齐与转发监听照常工作） -->
      <div
        v-if="!isGuidePreview"
        v-show="remoteFace"
        class="remoteInspectorPane">
        <remotePanel
          :view="activeTab === 'remoteFiles' ? 'files' : 'terminal'"
          :dragRegion="windowDrag"
          :reserveLeft="reserveLeft"
          :reserveRight="reserveRight"
          @update:view="onRemoteView">
          <template #actions>
            <dockActions v-bind="dockProps" v-on="dockEvents" />
          </template>
        </remotePanel>
      </div>
    </div>
  </aside>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch, type Component } from "vue";
import { IconBrain, IconBrowser, IconFileCode, IconGitCompare, IconX } from "@tabler/icons-vue";
import { useHost, type HarnessQuoteItem } from "../host";
import { fileRevealRequest } from "../remote/files/fileReveal";
import remotePanel from "../remote/remotePanel.vue";
import type { RemotePanelView } from "../remote/remoteSession";
import dockActions from "./dockActions.vue";
import fileInspector from "./fileInspector.vue";
import gitDiffInspector, { type GitSummary } from "./gitDiffInspector.vue";

// 右栏的标签：检视面的本地文件、Git 变更、工程记忆、按需展开的受控浏览器，以及远程面（终端 remote / 远端文件 remoteFiles）。
export type HarnessInspectorTab = "files" | "git" | "memory" | "browser" | "remote" | "remoteFiles";
export type InspectorLocalTab = "files" | "git" | "memory";

type InspectorTabSpec = {
  id: InspectorLocalTab;
  label: string;
  title: string;
  icon: Component;
};

const inspectorTabs: readonly InspectorTabSpec[] = [
  { id: "files", label: "文件", title: "工作区文件预览与编辑", icon: IconFileCode },
  { id: "git", label: "变更", title: "Git 状态与行级 Diff", icon: IconGitCompare },
  { id: "memory", label: "记忆", title: "工程记忆（.memory/MEMORY.md）", icon: IconBrain },
];

const { components: { memoryPanel, browserPane } } = useHost();

const props = defineProps<{
  directory: string;
  activeTab: HarnessInspectorTab;
  browserTabOpen?: boolean;
  browserSessionId?: string;
  browserActive?: boolean;
  browserAttention?: boolean;
  browserControl?: "agent" | "human";
  browserRunning?: boolean;
  canSwap?: boolean;
  swapped?: boolean;
  maximized?: boolean;
  chatDrawerOpen?: boolean;
  streaming?: boolean;
  reserveLeft?: boolean;
  reserveRight?: boolean;
  isGuidePreview?: boolean;
  closable?: boolean;
  drawerMaximized?: boolean;
  maximizeTitle?: string;
  panelOpen?: boolean;
  beforeCheckout?: () => Promise<boolean>;
  beforeDiscard?: () => boolean;
  // 停靠在独立窗口里时顶栏空白处兼作窗口拖动区（窄屏抽屉不用）。
  windowDrag?: boolean;
}>();

const emit = defineEmits<{
  "update:activeTab": [tab: HarnessInspectorTab];
  "update:browserSessionId": [sessionId: string | undefined];
  closeBrowserTab: [];
  collapse: [];
  toggleSwap: [];
  toggleMaximize: [];
  toggleChatDrawer: [];
  gitSummary: [summary: GitSummary];
  quote: [item: HarnessQuoteItem, done?: (accepted: boolean) => void];
}>();

const remoteFace = computed(() => !props.isGuidePreview && (props.activeTab === "remote" || props.activeTab === "remoteFiles"));
const dockProps = computed(() => ({
  maximized: props.maximized,
  canSwap: props.canSwap,
  swapped: props.swapped,
  chatDrawerOpen: props.chatDrawerOpen,
  streaming: props.streaming,
  closable: props.closable,
  drawerMaximized: props.drawerMaximized,
  maximizeTitle: props.maximizeTitle,
}));
const dockEvents = {
  toggleChatDrawer: () => emit("toggleChatDrawer"),
  toggleSwap: () => emit("toggleSwap"),
  toggleMaximize: () => emit("toggleMaximize"),
  close: () => emit("collapse"),
};

function onRemoteView(view: RemotePanelView) {
  emit("update:activeTab", view === "files" ? "remoteFiles" : "remote");
}

const panelRef = ref<HTMLElement>();
const fileRef = ref<InstanceType<typeof fileInspector>>();
const gitRef = ref<InstanceType<typeof gitDiffInspector>>();
const memoryPanelRef = ref<{ reload?: () => Promise<void> }>();
const isWide = ref(false);
const gitChangedCount = ref(0);
const memoryRefreshKey = ref("0");
let refreshCounter = 0;
let panelObserver: ResizeObserver | undefined;

function onGitStatusSummary(summary: GitSummary) {
  if (summary.changedCount !== undefined) {
    gitChangedCount.value = summary.changedCount;
  }
  emit("gitSummary", summary);
}

function onOpenFileFromGit(path: string) {
  emit("update:activeTab", "files");
  void fileRef.value?.openFile(path);
}

function refreshAfterTurn() {
  void fileRef.value?.refreshAfterTurn();
  if (props.activeTab === "git" && props.panelOpen !== false) {
    void gitRef.value?.refresh();
  } else if (props.activeTab === "memory") {
    memoryRefreshKey.value = String(++refreshCounter);
  }
}

watch(
  () => props.directory,
  () => {
    gitChangedCount.value = 0;
  },
);

watch(
  () => props.activeTab,
  next => {
    if (next === "memory") memoryRefreshKey.value = String(++refreshCounter);
  },
);

// 远程终端里点开目录或「在远端文件中显示」：切到「远端文件」标签，由文件栏取走请求。
watch(fileRevealRequest, request => {
  if (request && !props.isGuidePreview) emit("update:activeTab", "remoteFiles");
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
  openFile: (path: string, line?: number) => {
    emit("update:activeTab", "files");
    return fileRef.value?.openFile(path, line);
  },
  refreshGit: () => gitRef.value?.refresh(),
  refreshAfterTurn,
  isDirty: () => fileRef.value?.isDirty() ?? false,
  dirtyRevision: () => fileRef.value?.dirtyRevision,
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

  // 顶栏默认 44；停靠在共用底板的内嵌圆角分割底板内时收为 36（dense 面板头），使按钮中线贴齐左/中栏顶栏。
  .inspectorTabs {
    display: flex;
    align-items: center;
    gap: var(--uiSpace4);
    flex-shrink: 0;
    height: var(--harnessPanelHeaderHeight, 44px);
    padding: 0 var(--uiSpace8);
    -webkit-user-select: none;
    user-select: none;
    transition:
      padding-left var(--uiDurationFold) var(--uiEaseOutExpo),
      padding-right var(--uiDurationFold) var(--uiEaseOutExpo);

    &.reserveLeft {
      padding-left: calc(var(--workspaceToggleInset, var(--uiSpace10)) - var(--harnessRightPlateInset, var(--uiSpace6)) + 28px + var(--uiSpace6));
    }

    &.reserveRight {
      padding-right: calc(var(--workspaceToggleInset, var(--uiSpace10)) - var(--harnessRightPlateInset, var(--uiSpace6)) + var(--workspaceRightTogglesWidth, 28px) + var(--uiSpace2));
    }

    .tabButtons {
      display: inline-flex;
      flex: 1;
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
        height: 28px;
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
          bottom: 0;
          width: 20px;
          height: 2px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiAccent);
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
      }

      .browserTabWrap {
        display: inline-flex;
        flex-shrink: 0;
        align-items: center;
        border-radius: var(--uiRadiusSm);
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover {
          background: var(--uiFillSubtle);
        }

        .browserTabBtn {
          padding-right: var(--uiSpace4);

          &:hover {
            background: transparent;
          }

          .browserTabDot {
            flex-shrink: 0;
            width: 6px;
            height: 6px;
            border-radius: var(--uiRadiusFull);
            background: var(--uiSuccessIcon);

            &.human { background: var(--uiBrandText); }
            &.attention { background: var(--uiWarningIcon); }
          }
        }

        .browserTabCloseBtn {
          display: inline-flex;
          flex-shrink: 0;
          align-items: center;
          justify-content: center;
          width: 18px;
          height: 18px;
          margin-right: var(--uiSpace4);
          padding: 0;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextTertiary);
          cursor: pointer;
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover {
            background: var(--uiFillStrong);
            color: var(--uiTextPrimary);
          }

          &:focus-visible {
            outline: none;
            background: var(--uiFocusPlate);
            color: var(--uiTextPrimary);
          }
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

    .browserInspectorPane,
    .remoteInspectorPane {
      display: flex;
      flex-direction: column;
      box-sizing: border-box;
      width: 100%;
      height: 100%;
      min-height: 0;
      overflow: hidden;
    }
  }

  .tabularNums { font-variant-numeric: tabular-nums; }
}

@media (prefers-reduced-motion: reduce) {
  .rightInspector .inspectorTabs,
  .rightInspector .inspectorTabs .tabButtons .inspectorTabBtn::after {
    transition: none;
  }
}
</style>
