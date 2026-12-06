<template>
  <main class="harnessPage" :class="{ embedded }" data-density="dense">
    <div v-if="hasInsetTitlebar" class="windowDragRegion electrobun-webkit-app-region-drag" aria-hidden="true" />
    <div class="piPage" :class="{ embedded }">
      <header class="piHeader">
        <div class="headerLeft">
          <button
            v-if="embedded || !isStandaloneApp"
            class="exitHomeButton"
            type="button"
            :aria-label="exitLabel"
            :title="exitLabel"
            @click="exitPage">
            <icon-arrow-left :size="14" aria-hidden="true" />
            <span>{{ embedded ? "返回工作台" : "退出 Harness" }}</span>
          </button>
          <div v-else class="standaloneBrand">
            <component :is="harnessMark" v-if="harnessMark" :size="20" />
            <svg v-else class="harnessMarkFallback" style="--markSize: 20px" viewBox="0 0 24 24" aria-hidden="true">
              <rect class="markTile" x="1" y="1" width="22" height="22" rx="6.5" />
              <line class="markSlash" x1="6" y1="17.5" x2="9.25" y2="6.5" />
              <line class="markSlash" x1="10.25" y1="17.5" x2="13.5" y2="6.5" />
              <rect class="markCursor" x="14.25" y="14.25" width="4.75" height="4.25" rx="1.4" />
            </svg>
            <span class="standaloneTitle" :title="currentDirectory || 'Coda Harness'">
              {{ currentProjectName || "Coda Harness" }}
            </span>
          </div>
          <selectBox
            v-if="!embedded && displayProjects.length"
            :modelValue="displayDirectory"
            size="small"
            filterable
            placeholder="选择项目文件夹"
            class="projectSelect"
            ariaLabel="选择项目文件夹"
            :disabled="switchingDirectory"
            @change="selectProjectDirectory(String($event))">
            <selectOption
              v-for="item in displayProjects"
              :key="item.directory"
              :label="item.name"
              :value="item.directory">
              <span class="projectOptionName">{{ item.name }}</span>
              <span v-if="mirrorOf(item.directory)" class="mirrorTag" :title="`镜像自 ${mirrorOf(item.directory)?.hostAlias}：${mirrorOf(item.directory)?.binding.remotePath}`">
                <icon-cloud :size="12" aria-hidden="true" />{{ mirrorOf(item.directory)?.hostAlias }}
                <span v-if="writerOf(item.directory)" class="writerTag" :title="`实时双向同步，当前${writerOf(item.directory)}`">{{ writerOf(item.directory) }}</span>
                <span class="mirrorDot" :data-tone="toneOf(item.directory)" :title="toneText(item.directory)" aria-hidden="true" />
              </span>
              <span class="projectOptionPath" dir="ltr">{{ formatShortPath(item.directory) }}</span>
            </selectOption>
          </selectBox>
          <button
            v-if="reconnectTarget"
            type="button"
            class="reconnectCapsule"
            :title="`${reconnectTarget.hostAlias} 未连接，镜像同步已暂停`"
            @click="reconnectMirror(reconnectTarget.binding.hostId)">
            <icon-plug-connected :size="13" aria-hidden="true" />连接 {{ reconnectTarget.hostAlias }} 并恢复同步
          </button>
        </div>
        <div class="headerRight">
          <button
            v-if="currentDirectory"
            class="iconActionButton"
            :class="{ active: sidebarOpen && sidebarTab === 'memory' }"
            type="button"
            aria-label="工程记忆"
            :aria-pressed="sidebarOpen && sidebarTab === 'memory'"
            title="工程记忆（.memory/MEMORY.md）"
            @click="toggleSidebar('memory')">
            <icon-brain :size="16" aria-hidden="true" />
          </button>
          <button
            v-if="remoteTerminalEnabled"
            class="iconActionButton remoteToggle"
            :class="{ active: sidebarOpen && sidebarTab === 'remote' }"
            type="button"
            :aria-label="`远程终端（VPS），已连接 ${remoteSession.connectedCount.value} 台`"
            :aria-pressed="sidebarOpen && sidebarTab === 'remote'"
            title="远程终端（VPS）"
            @click="toggleSidebar('remote')">
            <icon-server :size="16" aria-hidden="true" />
            <span v-if="remoteSession.connectedCount.value" class="remoteCount" aria-hidden="true">{{ remoteSession.connectedCount.value }}</span>
            <span v-if="overallTone" class="mirrorDot overall" :data-tone="overallTone" aria-hidden="true" />
          </button>
          <template v-if="!embedded">
            <button
              class="iconActionButton"
              type="button"
              :disabled="pickingDirectory"
              aria-label="打开项目文件夹"
              title="打开项目文件夹"
              @click="pickProjectDirectory">
              <icon-folder-plus :size="16" aria-hidden="true" />
            </button>
            <button
              class="iconActionButton"
              type="button"
              aria-label="设置"
              title="设置"
              @click="settingsVisible = true">
              <icon-settings :size="16" aria-hidden="true" />
            </button>
          </template>
          <span v-else-if="currentDirectory" class="projectBadge" :title="currentDirectory">
            <icon-folder :size="14" aria-hidden="true" />
            <span class="projectBadgeText">{{ currentProjectName }}</span>
          </span>
        </div>
      </header>
      <div ref="bodyRef" class="piBody">
        <div v-if="currentDirectory" class="piWorkspaceRow" :class="{ withSidebar: sidebarOpen && inlineSidebar }">
          <div class="piStage">
            <agent ref="agentView" v-model="agentVisible" />
          </div>
          <rightSidebar v-if="sidebarOpen && inlineSidebar" v-model:tab="sidebarTab" :memoryAvailable="true" @close="sidebarOpen = false">
            <template #memory>
              <component
                :is="memoryPanel"
                ref="memoryPanelRef"
                :target="{ kind: 'workspace', directory: currentDirectory, refreshKey: memoryRefreshKey }" />
            </template>
          </rightSidebar>
        </div>
        <div v-else-if="isGuidePreview" class="harnessPreviewStage" aria-hidden="true">
          <div class="previewTimelineRail">
            <div class="previewStep">
              <span class="stepDot" />
              <span>读取 <code>routes/mod.rs</code></span>
              <em>0.08s</em>
            </div>
            <div class="previewStep">
              <span class="stepDot" />
              <span>编辑 <code>routes/fetchModels.rs</code>（+38 / -6）</span>
              <em>0.24s</em>
            </div>
            <div class="previewStep">
              <span class="stepDot okDot" />
              <span>执行 <code>cargo check --locked -p coda-runtime</code></span>
              <em>1.82s</em>
            </div>
          </div>

          <div class="previewDiffCard">
            <div class="previewDiffHead">
              <span>crates/codaRuntime/src/routes/fetchModels.rs</span>
              <span class="diffStat"><em class="addCount">+38</em> <em class="delCount">-6</em></span>
            </div>
            <div class="previewDiffBody">
              <div class="diffLine"><span>42</span><code>let inferred = compat::resolve(id);</code></div>
              <div class="diffLine delLine"><span>43</span><code>- out.push(json!({ "id": id }));</code></div>
              <div class="diffLine addLine"><span>43</span><code>+ if let Some(cw) = compat::contextWindow(entry) {</code></div>
              <div class="diffLine addLine"><span>44</span><code>+   model.insert("contextWindow".into(), json!(cw));</code></div>
              <div class="diffLine addLine"><span>45</span><code>+ }</code></div>
            </div>
          </div>

          <div class="previewTerminal">
            <div class="termCmd"><code>$ cargo check --locked -p coda-runtime</code></div>
            <div class="termPass">Finished `dev` profile in 1.82s · exit code 0</div>
          </div>
        </div>
        <div v-else class="piWorkspaceRow">
          <div class="piEmpty">
            <div class="emptyColumn">
              <div class="emptyIntro">
                <component :is="harnessMark" v-if="harnessMark" :size="48" />
                <svg v-else class="harnessMarkFallback" style="--markSize: 48px" viewBox="0 0 24 24" aria-hidden="true">
                  <rect class="markTile" x="1" y="1" width="22" height="22" rx="6.5" />
                  <line class="markSlash" x1="6" y1="17.5" x2="9.25" y2="6.5" />
                  <line class="markSlash" x1="10.25" y1="17.5" x2="13.5" y2="6.5" />
                  <rect class="markCursor" x="14.25" y="14.25" width="4.75" height="4.25" rx="1.4" />
                </svg>
                <h1 class="emptyTitle">Coda Harness</h1>
                <p class="emptySubtitle">打开本地项目文件夹，直接编码、审查改动并运行命令</p>
              </div>
              <actionButton
                variant="ink"
                size="medium"
                compactTouch
                :loading="pickingDirectory"
                @click="pickProjectDirectory">
                <icon-folder-open v-if="!pickingDirectory" :size="14" aria-hidden="true" />
                <span>打开项目文件夹</span>
              </actionButton>
              <actionButton v-if="remoteTerminalEnabled" variant="secondary" size="medium" compactTouch @click="openRemoteAdd">
                <icon-server :size="14" aria-hidden="true" />
                <span>连接远程 VPS</span>
              </actionButton>
              <section v-if="projectList.length" class="recentSection" aria-label="最近工程">
                <span class="recentLabel">最近工程</span>
                <div class="recentList" @pointerleave="activeRecentDirectory = null">
                  <button
                    v-for="item in projectList"
                    :key="item.directory"
                    type="button"
                    class="recentItem"
                    :class="{ isActive: activeRecentDirectory === item.directory }"
                    :disabled="switchingDirectory"
                    :title="item.directory"
                    @pointerenter="activeRecentDirectory = item.directory"
                    @focus="activeRecentDirectory = item.directory"
                    @blur="clearActiveRecent(item.directory)"
                    @click="activateDirectory(item.directory)">
                    <span class="recentName">{{ item.name }}</span>
                    <span class="recentPath" dir="ltr">{{ formatShortPath(item.directory) }}</span>
                  </button>
                </div>
              </section>
            </div>
          </div>
          <rightSidebar v-if="sidebarOpen && inlineSidebar" v-model:tab="sidebarTab" :memoryAvailable="false" @close="sidebarOpen = false" />
        </div>
      </div>
      <workspacePicker ref="directoryPickerRef" hideTrigger />
    </div>
    <component
      :is="modalDialog"
      v-if="sidebarOpen && !inlineSidebar"
      :modelValue="true"
      class="workDialog harnessMemoryDialog"
      width="540px"
      alignCenter
      @update:modelValue="(val: boolean) => { if (!val) sidebarOpen = false; }">
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="info"><icon-server :size="16" aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">{{ sidebarTab === "memory" ? `工程记忆 · ${currentProjectName}` : sidebarTab === "files" ? "远端文件（VPS）" : "远程终端（VPS）" }}</span>
      </template>
      <div class="harnessMemoryDialogBody">
        <rightSidebar v-model:tab="sidebarTab" :memoryAvailable="Boolean(currentDirectory)" floating>
          <template #memory>
            <component
              :is="memoryPanel"
              ref="memoryPanelRef"
              :target="{ kind: 'workspace', directory: currentDirectory, refreshKey: memoryRefreshKey }" />
          </template>
        </rightSidebar>
      </div>
    </component>
    <settings v-if="!embedded && appMode === 'harness'" v-model="settingsVisible" />
  </main>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, provide, ref, toRef, watch } from "vue";
import { useRoute } from "vue-router";
import { IconArrowLeft, IconBrain, IconCloud, IconFolder, IconFolderOpen, IconFolderPlus, IconPlugConnected, IconServer, IconSettings } from "@tabler/icons-vue";
import { useHost, type AgentHandle, type WorkspacePickerHandle } from "./host";
import rightSidebar from "./remote/rightSidebar.vue";
import { createRemoteSession, remoteSessionKey, remoteTerminalEnabled, type SidebarTab } from "./remote/remoteSession";
import { syncTone, toneTexts, writerText, type SyncTone } from "./remote/sync/syncFormat";
import { useSyncStore } from "./remote/sync/syncStore";

const {
  workspace: workspaceStore,
  hasInsetTitlebar,
  isStandaloneApp = false,
  appMode,
  useMenuCommand,
  agentScopeKey,
  toast,
  exitHarness,
  components: { agent, settings, actionButton, modalDialog, selectBox, selectOption, workspacePicker, memoryPanel, harnessMark },
} = useHost();

// ACT: 独立页与工作区 Harness 覆盖层共用内置 Agent 组件；嵌入工作区时与悬浮面板各自持有独立视图状态，由服务端会话锁保证同一会话不并发写入。
const props = defineProps<{ embedded?: boolean; projectDirectory?: string }>();
const emit = defineEmits<{ exit: [] }>();
const route = useRoute();
const isGuidePreview = computed(() => !props.embedded && route.query.guidePreview === "1");
const previewProjects = [
  { name: "coda-runtime", directory: "~/Code/coda/crates/codaRuntime" },
  { name: "design-tokens", directory: "~/Code/coda/packages/tokens" },
  { name: "worker-collab", directory: "~/Code/coda/apps/workspace" },
];
const projectList = toRef(workspaceStore, "projectList");
const displayProjects = computed(() => (projectList.value.length ? projectList.value : isGuidePreview.value ? previewProjects : []));
const agentView = ref<AgentHandle>();
const directoryPickerRef = ref<WorkspacePickerHandle>();
const switchingDirectory = ref(false);
const pickingDirectory = computed(() => switchingDirectory.value || Boolean(directoryPickerRef.value?.selecting));
const agentVisible = ref(true);
const settingsVisible = ref(false);
const sidebarOpen = ref(false);
const sidebarTab = ref<SidebarTab>("memory");
const remoteSession = createRemoteSession();
const syncStore = useSyncStore();
const bodyRef = ref<HTMLElement>();
const bodyWidth = ref(0);
const inlineSidebar = computed(() => bodyWidth.value >= 1060);
const memoryPanelRef = ref<{ reload?: () => Promise<void> }>();
const memoryRefreshKey = ref("0");
let memoryRefreshSeq = 0;
const activeRecentDirectory = ref<string | null>(null);
defineExpose({ isBusy: () => agentView.value?.isBusy() ?? false });

const currentDirectory = ref(
  props.embedded
    ? (props.projectDirectory ?? workspaceStore.project?.directory ?? "")
    : (workspaceStore.project?.directory ?? projectList.value[0]?.directory ?? ""),
);
const displayDirectory = computed(() =>
  currentDirectory.value || (isGuidePreview.value ? (previewProjects[0]?.directory ?? "") : ""),
);
const exitLabel = computed(() => (props.embedded ? "返回 Coda for Work 工作台" : "退出 Coda Harness"));
const currentProjectName = computed(() => {
  const dir = currentDirectory.value;
  if (!dir) return "";
  return projectList.value.find(item => item.directory === dir)?.name
    || dir.split(/[\\/]/).filter(Boolean).at(-1)
    || dir;
});

provide(remoteSessionKey, remoteSession);
provide(agentScopeKey, {
  kind: "project",
  surface: "harness",
  directory: () => currentDirectory.value || undefined,
});

function formatShortPath(directory: string) {
  const normalized = directory.replace(/\\/g, "/").replace(/\/+$/, "");
  if (!normalized) return directory;
  const homeMatch = /^(?:\/Users\/[^/]+|\/home\/[^/]+|[A-Za-z]:\/Users\/[^/]+)(?:\/(.*))?$/.exec(normalized);
  if (homeMatch) {
    const rest = homeMatch[1];
    if (!rest) return "~";
    const segments = rest.split("/").filter(Boolean);
    return segments.length <= 2 ? `~/${segments.join("/")}` : `~/…/${segments.slice(-2).join("/")}`;
  }
  const segments = normalized.split("/").filter(Boolean);
  if (segments.length <= 3) return normalized;
  return `…/${segments.slice(-2).join("/")}`;
}

// ---- 镜像工程：项目切换器的云标记、状态点与重连胶囊 ----
const mirrorOf = (directory: string) => syncStore.forDirectory(directory);
const toneOf = (directory: string): SyncTone => {
  const mirror = mirrorOf(directory);
  if (!mirror) return "offline";
  // 主机未连接时同步引擎可能还没来得及上报离线，这里按连接状态兜底显示灰点。
  return remoteSession.hostStates.value[mirror.binding.hostId]?.status === "connected" ? syncTone(mirror) : "offline";
};
const toneText = (directory: string) => toneTexts[toneOf(directory)];
const writerOf = (directory: string) => {
  const mirror = mirrorOf(directory);
  return mirror ? writerText(mirror) : "";
};
const overallTone = computed<SyncTone | "">(() => {
  const tones = syncStore.list.value.map(item => syncTone(item));
  for (const tone of ["error", "paused", "attention", "transferring"] as const) if (tones.includes(tone)) return tone;
  return tones.length ? (tones.includes("synced") ? "synced" : "offline") : "";
});
const reconnectTarget = computed(() => {
  if (!remoteTerminalEnabled) return undefined;
  const mirror = mirrorOf(currentDirectory.value);
  if (!mirror) return undefined;
  return remoteSession.hostStates.value[mirror.binding.hostId]?.status === "connected" ? undefined : mirror;
});

function reconnectMirror(hostId: string) {
  sidebarTab.value = "remote";
  sidebarOpen.value = true;
  remoteSession.start();
  syncStore.pendingConnectHostId.value = hostId;
}

// 左 → 右对齐：切到镜像工程且主机在线时选中该主机的终端标签页。
function focusMirrorTerminal(directory: string) {
  const mirror = mirrorOf(directory);
  if (!mirror || remoteSession.hostStates.value[mirror.binding.hostId]?.status !== "connected") return;
  remoteSession.selectHost(mirror.binding.hostId);
}

// 同步界面经这里切换左侧工作区、向左侧对话发消息。
syncStore.hooks.openWorkspace = async directory => {
  if (props.embedded || switchingDirectory.value) return false;
  await activateDirectory(directory);
  return currentDirectory.value === directory;
};
syncStore.hooks.send = text => agentView.value?.send?.(text) ?? false;

watch(currentDirectory, directory => {
  syncStore.workspaceDirectory.value = directory;
  focusMirrorTerminal(directory);
}, { immediate: true });

function toggleSidebar(tab: SidebarTab) {
  if (sidebarOpen.value && sidebarTab.value === tab) {
    sidebarOpen.value = false;
    return;
  }
  sidebarTab.value = tab;
  sidebarOpen.value = true;
  if (tab === "remote") remoteSession.start();
}

// 首页「连接远程 VPS」：打开远程标签；已有主机时弹出添加主机对话框，还没有主机时先展示本机 ~/.ssh/config 导入列表。
function openRemoteAdd() {
  sidebarTab.value = "remote";
  sidebarOpen.value = true;
  remoteSession.pendingAddHost.value = true;
  remoteSession.start();
}

watch(currentDirectory, directory => {
  if (directory || sidebarTab.value !== "memory") return;
  if (remoteTerminalEnabled) sidebarTab.value = "remote";
  else sidebarOpen.value = false;
});

function clearActiveRecent(directory: string) {
  if (activeRecentDirectory.value === directory) activeRecentDirectory.value = null;
}

function exitPage() {
  if (props.embedded) {
    emit("exit");
    return;
  }
  if (isStandaloneApp) return;
  void exitHarness();
}

watch(agentVisible, visible => {
  if (!visible) {
    agentVisible.value = true;
    if (props.embedded || !isStandaloneApp) exitPage();
  }
});

watch(() => props.projectDirectory, directory => {
  if (props.embedded) currentDirectory.value = directory ?? workspaceStore.project?.directory ?? "";
});

watch(appMode, mode => {
  if (mode !== "harness") settingsVisible.value = false;
});
useMenuCommand("settings", () => {
  if (!props.embedded && appMode.value === "harness") settingsVisible.value = true;
});

async function activateDirectory(path: string, silent = false) {
  if (!path || switchingDirectory.value) return;
  switchingDirectory.value = true;
  try {
    const opened = await workspaceStore.addProject(path);
    currentDirectory.value = opened.project.directory;
  } catch (error) {
    if (silent) currentDirectory.value = "";
    else toast.error(error instanceof Error ? error.message : "打开项目文件夹失败");
  } finally {
    switchingDirectory.value = false;
  }
}

function selectProjectDirectory(value: string) {
  if (value && value !== currentDirectory.value) void activateDirectory(value);
}

async function pickProjectDirectory() {
  const chosen = await directoryPickerRef.value?.chooseDirectory();
  if (chosen) await activateDirectory(chosen);
}

const bodyObserver = new ResizeObserver(([entry]) => {
  if (entry) bodyWidth.value = entry.contentRect.width;
});
let busyPoll: ReturnType<typeof setInterval> | undefined;
let wasAgentBusy = false;

onMounted(() => {
  if (bodyRef.value) bodyObserver.observe(bodyRef.value);
  busyPoll = setInterval(() => {
    const nowBusy = agentView.value?.isBusy() ?? false;
    if (wasAgentBusy && !nowBusy && sidebarOpen.value && sidebarTab.value === 'memory') {
      memoryRefreshKey.value = String(++memoryRefreshSeq);
    }
    wasAgentBusy = nowBusy;
  }, 1500);
  if (remoteTerminalEnabled && !isGuidePreview.value) void Promise.all([remoteSession.refresh(), syncStore.load()]).then(() => {
    // 已有连接、终端或同步绑定时常驻事件流，使顶栏连接数与同步状态实时更新；否则等用户打开远程标签再连。
    if (remoteSession.connectedCount.value || remoteSession.terminals.value.length || syncStore.list.value.length) remoteSession.start();
  });
  if (!props.embedded && currentDirectory.value) void activateDirectory(currentDirectory.value, true);
});

onBeforeUnmount(() => {
  syncStore.hooks.openWorkspace = undefined;
  syncStore.hooks.send = undefined;
  bodyObserver.disconnect();
  remoteSession.stop();
  if (busyPoll) clearInterval(busyPoll);
});
</script>

<style lang="scss" scoped>
// macOS 窗口顶部留出拖动带；独立打开时预留顶部标题栏高度，嵌入工作区时让出共享顶栏空间。
.harnessPage {
  position: relative;
  box-sizing: border-box;
  width: 100%;
  height: 100dvh;
  padding-top: var(--windowInsetTop);
  overflow: hidden;
  background: var(--uiBgApp);
  color: var(--uiTextPrimary);

  &.embedded {
    padding-top: var(--workspaceHeaderHeight, calc(64px + var(--windowInsetTop)));
    background: var(--uiBgAppNested);
  }

  .harnessMarkFallback {
    display: inline-block;
    flex-shrink: 0;
    width: var(--markSize);
    height: var(--markSize);

    .markTile {
      fill: var(--uiTextPrimary);
    }

    .markSlash {
      fill: none;
      stroke: var(--uiBgCanvas);
      stroke-width: 2.1;
      stroke-linecap: round;
    }

    .markCursor {
      fill: var(--uiBrand);
    }
  }

  .piPage {
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
    min-height: 0;
    overflow: hidden;
    background: var(--uiBgAppNested);
    color: var(--uiTextPrimary);

    .piHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace12);
      flex-shrink: 0;
      height: 44px;
      padding: 0 var(--uiSpace16);
      background: var(--uiBgAppNested);

      .headerLeft,
      .headerRight {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        min-width: 0;
      }

      .headerLeft {
        flex: 1 1 auto;
      }

      .headerRight {
        flex-shrink: 0;
      }

      .standaloneBrand {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace8);
        max-width: 220px;
        min-width: 0;
        height: 28px;

        .standaloneTitle {
          overflow: hidden;
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBodySm);
          font-weight: 600;
          line-height: var(--uiLineBodySm);
          letter-spacing: -0.006em;
          text-overflow: ellipsis;
          white-space: nowrap;
        }
      }

      .exitHomeButton {
        position: relative;
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
        flex-shrink: 0;
        height: 28px;
        padding: 0 var(--uiSpace12);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontLabel);
        font-weight: 500;
        line-height: var(--uiLineLabel);
        cursor: pointer;
        white-space: nowrap;
        touch-action: manipulation;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationInstant) var(--uiEaseStandard);

        &:hover:not(:disabled) {
          background: var(--uiFillStrong);
        }

        &:active:not(:disabled) {
          background: var(--uiFillStrong);
          transform: scale(0.97);
        }

        &:focus-visible {
          outline: none;
          background: var(--uiBrandTintStrong);
          color: var(--uiTextPrimary);
        }

        &.active {
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
        }
      }

      .iconActionButton {
        position: relative;
        display: inline-flex;
        align-items: center;
        justify-content: center;
        flex-shrink: 0;
        width: 28px;
        height: 28px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextSecondary);
        cursor: pointer;
        touch-action: manipulation;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationInstant) var(--uiEaseStandard);

        &:hover:not(:disabled) {
          background: var(--uiFillSubtle);
          color: var(--uiTextPrimary);
        }

        &:active:not(:disabled) {
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
          transform: scale(0.97);
        }

        &:disabled {
          opacity: 0.4;
          cursor: not-allowed;
        }

        &:focus-visible {
          outline: none;
          background: var(--uiBrandTintStrong);
          color: var(--uiTextPrimary);
        }

        &.active {
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
        }
      }

      .remoteToggle {
        position: relative;

        .remoteCount {
          position: absolute;
          top: 1px;
          right: 1px;
          min-width: 12px;
          height: 12px;
          padding: 0 2px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiBrandFill);
          color: var(--uiTextOnBrand);
          font-size: 9px;
          line-height: 12px;
          text-align: center;
        }
      }

      .projectSelect {
        width: clamp(148px, 24vw, 240px);
        min-width: 0;
      }

      .projectBadge {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
        max-width: 240px;
        height: 28px;
        padding: 0 var(--uiSpace10);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillSubtle);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);

        .projectBadgeText {
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
        }
      }

      @media (max-width: 640px), (pointer: coarse) {
        .exitHomeButton,
        .iconActionButton {
          &::before {
            content: "";
            position: absolute;
            top: 50%;
            left: 50%;
            width: max(100%, 44px);
            height: max(100%, 44px);
            transform: translate(-50%, -50%);
          }

          &:active:not(:disabled) {
            transform: none;
          }
        }
      }
    }

    .piBody {
      display: flex;
      flex: 1;
      flex-direction: column;
      box-sizing: border-box;
      min-height: 0;
      padding-top: var(--uiSpace16);
      padding-right: var(--uiSpace32);
      padding-bottom: max(var(--uiSpace12), env(safe-area-inset-bottom));
      padding-left: max(var(--uiSpace32), var(--modeSwitchRailOffset, 0px));
      overflow: hidden;

      @media (max-width: 720px) {
        padding-right: var(--uiSpace12);
        padding-left: max(var(--uiSpace12), var(--modeSwitchRailOffset, 0px));
      }

      .piWorkspaceRow {
        display: flex;
        flex: 1;
        align-items: stretch;
        justify-content: center;
        gap: var(--uiSpace24);
        width: 100%;
        min-height: 0;
        overflow: hidden;

        .piStage {
          display: flex;
          flex: 1 1 auto;
          flex-direction: column;
          width: min(100%, 880px);
          max-width: 880px;
          min-width: 0;
          min-height: 0;
          overflow: hidden;
        }
      }

      .harnessPreviewStage {
        display: flex;
        flex: 1;
        flex-direction: column;
        justify-content: space-between;
        gap: var(--uiSpace16);
        align-self: center;
        width: min(100%, 880px);
        min-height: 0;
        padding: var(--uiSpace12) 0 var(--uiSpace16);
        pointer-events: none;

        .previewTimelineRail {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace8);
          padding-left: var(--uiSpace16);
          border-left: 1.5px solid var(--uiBorderDefault);

          .previewStep {
            display: flex;
            align-items: center;
            gap: var(--uiSpace8);
            color: var(--uiTextSecondary);
            font-size: var(--uiFontLabel);

            .stepDot {
              width: 6px;
              height: 6px;
              margin-left: -20px;
              border-radius: var(--uiRadiusFull);
              background: var(--uiBorderControl);

              &.okDot { background: var(--uiSuccessIcon); }
            }

            code {
              color: var(--uiTextPrimary);
              font-family: var(--uiFontMono);
            }

            em {
              margin-left: auto;
              color: var(--uiTextTertiary);
              font-family: var(--uiFontMono);
              font-style: normal;
              font-variant-numeric: tabular-nums;
            }
          }
        }

        .previewDiffCard {
          overflow: hidden;
          border-radius: var(--uiRadiusMd);
          background: var(--uiBgNode);
          box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);

          .previewDiffHead {
            display: flex;
            align-items: center;
            justify-content: space-between;
            padding: var(--uiSpace8) var(--uiSpace12);
            background: var(--uiFillSubtle);
            color: var(--uiTextSecondary);
            font-family: var(--uiFontMono);
            font-size: var(--uiFontCaption);

            .diffStat {
              display: flex;
              gap: var(--uiSpace8);
              font-variant-numeric: tabular-nums;

              em { font-style: normal; font-weight: 600; }
              .addCount { color: var(--uiDiffAddText); }
              .delCount { color: var(--uiDiffDelText); }
            }
          }

          .previewDiffBody {
            display: flex;
            flex-direction: column;
            padding: var(--uiSpace8) 0;
            font-family: var(--uiFontMono);
            font-size: var(--uiFontMonoSize);
            line-height: var(--uiLineMono);
            font-variant-numeric: tabular-nums slashed-zero;

            .diffLine {
              display: flex;
              gap: var(--uiSpace12);
              padding: 1px var(--uiSpace12);
              color: var(--uiTextSecondary);
              white-space: nowrap;
              overflow: hidden;

              > span {
                width: 24px;
                color: var(--uiTextTertiary);
                text-align: right;
              }

              &.addLine { background: var(--uiDiffAddTint); color: var(--uiDiffAddText); }
              &.delLine { background: var(--uiDiffDelTint); color: var(--uiDiffDelText); }
            }
          }
        }

        .previewTerminal {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace4);
          padding: var(--uiSpace10) var(--uiSpace12);
          border-radius: var(--uiRadiusMd);
          background: var(--uiTerminalBg);
          box-shadow: var(--uiSurfaceRim);
          font-family: var(--uiFontMono);
          font-size: var(--uiFontMonoSize);

          .termCmd { color: var(--uiTextSecondary); }
          .termPass { color: var(--uiSuccessText); }
        }
      }

      .piEmpty {
        display: flex;
        flex: 1;
        align-items: center;
        justify-content: center;
        min-height: 0;
        overflow-y: auto;

        .emptyColumn {
          display: flex;
          flex-direction: column;
          align-items: center;
          gap: var(--uiSpace16);
          width: 100%;
          max-width: 440px;
          padding: var(--uiSpace16) 0;

          .emptyIntro {
            display: flex;
            flex-direction: column;
            align-items: center;
            gap: var(--uiSpace8);
            text-align: center;

            .emptyTitle {
              margin: var(--uiSpace4) 0 0;
              color: var(--uiTextPrimary);
              font-family: var(--uiFontDisplayFamily);
              font-size: var(--uiFontHeading);
              font-weight: 600;
              line-height: var(--uiLineHeading);
              letter-spacing: -0.018em;
              text-wrap: balance;
            }

            .emptySubtitle {
              margin: 0;
              color: var(--uiTextSecondary);
              font-size: var(--uiFontBodySm);
              line-height: var(--uiLineBodySm);
              text-wrap: pretty;
            }
          }

          .recentSection {
            display: flex;
            flex-direction: column;
            gap: var(--uiSpace6);
            width: 100%;
            margin-top: var(--uiSpace8);

            .recentLabel {
              padding: 0 var(--uiSpace4);
              color: var(--uiTextTertiary);
              font-size: var(--uiFontCaption);
              font-weight: 500;
              line-height: var(--uiLineCaption);
              letter-spacing: 0.01em;
            }

            .recentList {
              display: flex;
              flex-direction: column;
              gap: var(--uiSpace2);
              max-height: 240px;
              overflow-y: auto;

              .recentItem {
                display: flex;
                align-items: center;
                justify-content: space-between;
                gap: var(--uiSpace12);
                box-sizing: border-box;
                flex-shrink: 0;
                width: 100%;
                height: 36px;
                padding: 0 var(--uiSpace12);
                border: 0;
                border-radius: var(--uiRadiusMd);
                background: var(--uiFillSubtle);
                box-shadow: none;
                color: var(--uiTextPrimary);
                font: inherit;
                text-align: left;
                cursor: pointer;
                touch-action: manipulation;
                transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

                &.isActive:not(:disabled) {
                  background: var(--uiFillDefault);
                }

                &:active:not(:disabled) {
                  background: var(--uiFillStrong);
                }

                &:focus-visible {
                  outline: none;
                }

                &.isActive:focus-visible:not(:disabled) {
                  background: var(--uiBrandTintStrong);
                }

                &:disabled {
                  opacity: 0.4;
                  cursor: not-allowed;
                }

                .recentName {
                  flex: 0 1 auto;
                  max-width: 48%;
                  overflow: hidden;
                  color: var(--uiTextPrimary);
                  font-size: var(--uiFontBodySm);
                  font-weight: 500;
                  line-height: var(--uiLineBodySm);
                  text-overflow: ellipsis;
                  white-space: nowrap;
                }

                .recentPath {
                  flex: 1 1 auto;
                  min-width: 0;
                  overflow: hidden;
                  color: var(--uiTextTertiary);
                  font-family: var(--uiFontMono);
                  font-size: var(--uiFontLabel);
                  line-height: var(--uiLineLabel);
                  font-variant-numeric: tabular-nums slashed-zero;
                  text-align: right;
                  text-overflow: ellipsis;
                  white-space: nowrap;
                }
              }
            }
          }
        }
      }
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .piPage {
      .piHeader {
        .exitHomeButton,
        .iconActionButton {
          transition: none;
        }
      }

      .piBody .piEmpty .emptyColumn .recentSection .recentList .recentItem {
        transition: none;
      }
    }
  }
}

.projectOptionName {
  font-weight: 500;
}

.projectOptionPath {
  margin-left: var(--uiSpace8);
  color: var(--uiTextTertiary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
  font-variant-numeric: tabular-nums slashed-zero;
}

.mirrorTag {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace4);
  margin-left: var(--uiSpace8);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
}

.writerTag {
  padding: 0 var(--uiSpace6);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  white-space: nowrap;
}

.mirrorDot {
  display: inline-block;
  flex-shrink: 0;
  width: 7px;
  height: 7px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiTextDisabled);

  &.overall {
    position: absolute;
    bottom: 2px;
    left: 2px;
  }

  &[data-tone="synced"] { background: var(--uiSuccessIcon); }
  &[data-tone="transferring"] { background: var(--uiInfoIcon); }
  &[data-tone="attention"] { background: #d0a215; }
  &[data-tone="paused"] { background: #da702c; }
  &[data-tone="error"] { background: var(--uiDangerIcon); }
}

.reconnectCapsule {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  gap: var(--uiSpace4);
  height: 24px;
  padding: 0 var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiWarningTint);
  color: var(--uiWarningText);
  font: inherit;
  font-size: var(--uiFontCaption);
  white-space: nowrap;
  cursor: pointer;

  &:hover { background: var(--uiFillDefault); }
  &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
}

.harnessMemoryDialogBody {
  max-height: min(68vh, 560px);
  overflow-y: auto;
  overscroll-behavior: contain;
  scrollbar-width: none;

  &::-webkit-scrollbar {
    display: none;
  }
}
</style>
