<template>
  <main class="harnessPage" :class="{ embedded }">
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
            <icon-arrow-left :size="16" aria-hidden="true" />
            <span>{{ embedded ? "返回工作台" : "退出 Harness" }}</span>
          </button>
        </div>
        <div class="headerRight">
          <template v-if="!embedded">
            <selectBox
              v-if="projectList.length"
              :modelValue="currentDirectory"
              size="small"
              filterable
              placeholder="选择项目文件夹"
              class="projectSelect"
              aria-label="选择项目文件夹"
              :disabled="switchingDirectory"
              @change="selectProjectDirectory(String($event))">
              <selectOption
                v-for="item in projectList"
                :key="item.directory"
                :label="item.name"
                :value="item.directory">
                <span class="projectOptionName">{{ item.name }}</span>
                <span class="projectOptionPath">{{ item.directory }}</span>
              </selectOption>
            </selectBox>
            <button
              class="iconActionButton"
              type="button"
              :disabled="switchingDirectory || Boolean(directoryPickerRef?.selecting)"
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
      <div class="piBody">
        <div v-if="currentDirectory" class="piStage">
          <agent ref="agentView" v-model="agentVisible" />
        </div>
        <div v-else class="piEmpty">
          <actionButton
            variant="primary"
            size="medium"
            compactTouch
            :loading="pickingDirectory"
            @click="pickProjectDirectory">
            <icon-folder-open v-if="!pickingDirectory" :size="16" aria-hidden="true" />
            <span>选择项目文件夹</span>
          </actionButton>
        </div>
      </div>
      <workspacePicker ref="directoryPickerRef" hideTrigger />
    </div>
    <settings v-if="!embedded && appMode === 'harness'" v-model="settingsVisible" />
  </main>
</template>

<script setup lang="ts">
import { computed, onMounted, provide, ref, toRef, watch } from "vue";
import { IconArrowLeft, IconFolder, IconFolderOpen, IconFolderPlus, IconSettings } from "@tabler/icons-vue";
import { useHost, type AgentHandle, type WorkspacePickerHandle } from "./host";

const {
  workspace: workspaceStore, hasInsetTitlebar, isStandaloneApp = false, appMode, useMenuCommand, agentScopeKey, toast, exitHarness,
  components: { agent, settings, actionButton, selectBox, selectOption, workspacePicker },
} = useHost();

// ACT: 独立页与工作区 Harness 覆盖层共用内置 Agent 组件；嵌入工作区时与悬浮面板各自持有独立视图状态，由服务端会话锁保证同一会话不并发写入。
const props = defineProps<{ embedded?: boolean; projectDirectory?: string }>();
const emit = defineEmits<{ exit: [] }>();
const projectList = toRef(workspaceStore, "projectList");
const agentView = ref<AgentHandle>();
const directoryPickerRef = ref<WorkspacePickerHandle>();
const switchingDirectory = ref(false);
const pickingDirectory = computed(() => switchingDirectory.value || Boolean(directoryPickerRef.value?.selecting));
const agentVisible = ref(true);
const settingsVisible = ref(false);
defineExpose({ isBusy: () => agentView.value?.isBusy() ?? false });

const currentDirectory = ref(
  props.embedded
    ? (props.projectDirectory ?? workspaceStore.project?.directory ?? "")
    : (workspaceStore.project?.directory ?? projectList.value[0]?.directory ?? ""),
);
const exitLabel = computed(() => props.embedded ? "返回 Coda for Work 工作台" : "退出 Coda Harness");
const currentProjectName = computed(() => {
  const dir = currentDirectory.value;
  if (!dir) return "";
  return projectList.value.find(item => item.directory === dir)?.name
    || dir.split(/[\\/]/).filter(Boolean).at(-1)
    || dir;
});

provide(agentScopeKey, {
  kind: "project",
  directory: () => currentDirectory.value || undefined,
});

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

onMounted(() => {
  if (!props.embedded && currentDirectory.value) void activateDirectory(currentDirectory.value, true);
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
      height: 48px;
      padding: 0 var(--uiSpace16);
      border-bottom: 1px solid var(--uiBorderSubtle);
      background: var(--uiBgAppNested);

      .headerLeft,
      .headerRight {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        min-width: 0;
      }

      .exitHomeButton {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
        height: 32px;
        padding: 0 14px;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
        font-weight: 500;
        cursor: pointer;
        white-space: nowrap;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover:not(:disabled) { background: var(--uiFillStrong); }
        &:focus-visible { outline: 2px solid var(--uiBrandFill); outline-offset: 2px; }
      }

      .iconActionButton {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        flex-shrink: 0;
        width: 32px;
        height: 32px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover:not(:disabled) {
          background: var(--uiFillStrong);
          color: var(--uiTextPrimary);
        }
        &:disabled { opacity: 0.5; cursor: not-allowed; }
        &:focus-visible { outline: 2px solid var(--uiBrandFill); outline-offset: 2px; }
      }

      .projectSelect {
        width: clamp(140px, 24vw, 220px);
      }

      .projectBadge {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
        max-width: 260px;
        height: 32px;
        padding: 0 12px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillSubtle);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontBodySm);

        .projectBadgeText {
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
        }
      }
    }

    &:not(.embedded) .piBody {
      padding-bottom: calc(64px + env(safe-area-inset-bottom));
    }

    .piBody {
      display: flex;
      flex: 1;
      flex-direction: column;
      box-sizing: border-box;
      min-height: 0;
      padding: 0 64px var(--uiSpace8);
      overflow: hidden;

      @media (max-width: 720px) {
        padding: 0 var(--uiSpace8) 56px;
      }

      .piStage {
        display: flex;
        flex: 1;
        flex-direction: column;
        align-self: center;
        width: min(100%, 880px);
        min-height: 0;
        overflow: hidden;
      }

      .piEmpty {
        display: flex;
        flex: 1;
        align-items: center;
        justify-content: center;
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
  font-size: var(--uiFontLabel);
}
</style>
