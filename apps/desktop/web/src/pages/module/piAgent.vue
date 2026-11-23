<template>
  <div class="piPage">
    <header class="piHeader">
      <div class="headerLeft">
        <button
          class="exitHomeButton"
          type="button"
          :aria-label="exitLabel"
          :title="exitLabel"
          @click="emit('exit')">
          <icon-arrow-left :size="16" aria-hidden="true" />
          <span>{{ embedded ? "返回工作台" : "退出 Coda Bot Work" }}</span>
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
        </template>
        <span v-else-if="currentDirectory" class="projectBadge" :title="currentDirectory">
          <icon-folder :size="14" aria-hidden="true" />
          <span class="projectBadgeText">{{ currentProjectName }}</span>
        </span>
        <button
          class="iconActionButton"
          type="button"
          aria-label="更换本地 harness"
          title="更换本地 harness"
          aria-haspopup="dialog"
          @click="harnessPickerVisible = true">
          <icon-switch-horizontal :size="16" aria-hidden="true" />
        </button>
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
    <harnessPicker v-model="harnessPickerVisible" @select="emit('changeHarness', $event)" />
  </div>
</template>

<script setup lang="ts">
import { storeToRefs } from "pinia";
import { computed, onMounted, provide, ref, watch } from "vue";
import { IconArrowLeft, IconFolder, IconFolderOpen, IconFolderPlus, IconSwitchHorizontal } from "@tabler/icons-vue";
import agent from "@/components/agent/index.vue";
import { agentScopeKey } from "@/components/agent/scope";
import harnessPicker from "@/components/harnessPicker.vue";
import actionButton from "@/components/ui/actionButton.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { toast } from "@/components/ui/toast";
import type { LocalHarness } from "@/lib/codaWork";
import workspacePicker from "@/pages/home/workspacePicker.vue";
import { useWorkspaceStore } from "@/stores/workspace";

// ACT: 独立页与工作区 Work 覆盖层共用内置 Agent 组件；嵌入工作区时与悬浮面板各自持有独立视图状态，由服务端会话锁保证同一会话不并发写入。
const props = defineProps<{ embedded?: boolean; projectDirectory?: string }>();
const emit = defineEmits<{ exit: []; changeHarness: [harness: LocalHarness] }>();
const workspaceStore = useWorkspaceStore();
const { projectList } = storeToRefs(workspaceStore);
const agentView = ref<InstanceType<typeof agent>>();
const directoryPickerRef = ref<InstanceType<typeof workspacePicker>>();
const harnessPickerVisible = ref(false);
const switchingDirectory = ref(false);
const pickingDirectory = computed(() => switchingDirectory.value || Boolean(directoryPickerRef.value?.selecting));
const agentVisible = ref(true);
defineExpose({ isBusy: () => agentView.value?.isBusy() ?? false });
const currentDirectory = ref(
  props.embedded
    ? (props.projectDirectory ?? workspaceStore.project?.directory ?? "")
    : (workspaceStore.project?.directory ?? projectList.value[0]?.directory ?? ""),
);
const exitLabel = computed(() => props.embedded ? "返回 Coda Bot 工作台" : "退出 Coda Bot Work 回到首页");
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

watch(agentVisible, visible => {
  if (!visible) {
    agentVisible.value = true;
    emit("exit");
  }
});

watch(() => props.projectDirectory, directory => {
  if (props.embedded) currentDirectory.value = directory ?? workspaceStore.project?.directory ?? "";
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
.piPage {
  display: flex;
  flex-direction: column;
  width: 100%;
  height: 100%;
  min-height: 0;
  overflow: hidden;
  background: var(--uiBgCanvas);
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
    background: var(--uiBgCanvas);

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

.projectOptionName {
  font-weight: 500;
}

.projectOptionPath {
  margin-left: var(--uiSpace8);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
}
</style>
