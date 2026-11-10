<template>
  <div class="detailBody" @contextmenu="onFileContextMenu">
    <div v-if="!bot.members && !libraryOnly" class="workspaceCard" v-bind="fileDataset(workspaceFileTarget)" :title="activeWorkspacePath">
      <icon-folder class="itemIcon" :size="18" aria-hidden="true" />
      <div class="itemText">
        <strong>{{ bot.workspace ? workspaceDisplayName(bot.workspace) : "默认专属工作区" }}</strong>
        <span>{{ activeWorkspacePath }}</span>
      </div>
      <div v-if="hostCapabilities.agentTools" class="workspaceActions">
        <el-button text size="small" :loading="workspaceSaving" @click="chooseWorkspace">{{ bot.workspace ? "更换" : "绑定" }}</el-button>
        <el-button v-if="bot.workspace" text size="small" :disabled="workspaceSaving" @click="clearWorkspace">解绑</el-button>
      </div>
    </div>
    <workspacePicker v-if="!bot.members && !libraryOnly && hostCapabilities.agentTools" ref="pickerRef" hideTrigger />
    <el-radio-group v-if="!libraryOnly" v-model="tab" aria-label="详情分类">
      <el-radio-button value="timers">例行任务{{ bot.timers.length ? `（${bot.timers.length}）` : "" }}</el-radio-button>
      <el-radio-button value="library">资料库</el-radio-button>
    </el-radio-group>
    <template v-if="tab === 'timers'">
      <ul v-if="bot.timers.length" class="detailList">
        <li v-for="timer in bot.timers" :key="timer.id" class="detailItem">
          <component :is="timer.schedule.kind === 'interval' ? IconRadar : IconClock" class="itemIcon" :size="18" aria-hidden="true" />
          <div class="itemText">
            <strong>{{ timer.title }}</strong>
            <span>{{ describeTimer(timer) }}</span>
            <span v-if="timer.lastError" class="itemError">上次失败：{{ timer.lastError }}</span>
          </div>
        </li>
      </ul>
      <p v-else class="detailEmpty">还没有例行任务。</p>
    </template>
    <template v-else>
      <ul v-if="files.length" class="detailList">
        <li v-for="file in files" :key="file.key" class="detailItem fileItem" v-bind="fileDataset(file.resolved)" :title="file.resolved?.absolutePath">
          <button type="button" class="fileToggle" :aria-expanded="opened === file.key" @click="toggle(file)">
            <icon-file-text class="itemIcon" :size="18" aria-hidden="true" />
            <span class="itemText">
              <strong>{{ file.name }}</strong>
              <span>{{ libraryActionLabel[file.action] }} · {{ file.displayPath }}</span>
            </span>
          </button>
          <workspaceMedia
            v-if="opened === file.key && isMediaFile(file.path) && file.resolved"
            class="fileMedia"
            :path="file.resolved.path"
            :directory="file.resolved.directory"
            :fallbackDirectory="file.resolved.fallbackDirectory"
            :fallbackPath="file.resolved.fallbackPath"
            :absolutePath="file.resolved.absolutePath" />
          <p v-else-if="opened === file.key && previews[file.key]?.loading" class="detailEmpty" role="status">正在读取…</p>
          <p v-else-if="opened === file.key && previews[file.key]?.error" class="itemError" role="alert">{{ previews[file.key]?.error }}</p>
          <pre v-else-if="opened === file.key && previews[file.key]" class="filePreview">{{ previews[file.key]?.text }}</pre>
        </li>
      </ul>
      <p v-else-if="loading" class="detailEmpty" role="status" aria-busy="true">正在读取…</p>
      <p v-else-if="loadError" class="itemError" role="alert">{{ loadError }}</p>
      <p v-else class="detailEmpty">对话里还没有文件。</p>
    </template>
    <el-dropdown ref="fileMenu" trigger="contextmenu" virtualTriggering :virtualRef="fileAnchor" placement="bottom-start" :showArrow="false" @command="runFileCommand">
      <template #dropdown>
        <el-dropdown-menu v-if="menuFile" aria-label="文件操作">
          <el-dropdown-item command="copyPath" :icon="IconCopy">复制绝对路径</el-dropdown-item>
          <el-dropdown-item v-if="hostCapabilities.revealFile" command="revealFile" :icon="IconFolderOpen">在文件夹中打开</el-dropdown-item>
        </el-dropdown-menu>
      </template>
    </el-dropdown>
  </div>
</template>

<script setup lang="ts">
import axios from "axios";
import { computed, nextTick, reactive, ref, shallowRef, watch } from "vue";
import { ElMessage, type ElDropdown } from "element-plus";
import { IconClock, IconCopy, IconFileText, IconFolder, IconFolderOpen, IconRadar } from "@tabler/icons-vue";
import { useAgentScope } from "@/components/agent/scope";
import type { AgentConversation } from "@/components/agent/types";
import workspaceMedia from "@/components/workspaceMedia.vue";
import workspacePicker from "@/pages/home/workspacePicker.vue";
import { hostCapabilities } from "@/lib/host";
import { copyDialogFilePath, fileDataset, joinNativePath, readFileDataset, resolveDialogFile, revealDialogFile, workspaceDisplayName, type ResolvedDialogFile } from "@/lib/codaFiles";
import useWorkspaceFiles, { isMediaFile } from "@/lib/workspaceFiles";
import { libraryActionLabel, libraryOf, type LibraryFile } from "./botLibrary";
import { botRequest, describeTimer, errorMessage, updateBotWorkspace, type BotSummary } from "./botState";

// Coda 的详情内容：工作区绑定、例行任务（只读，编辑走卡牌菜单的「例行任务」）和资料库（该 Coda 对话里出现过的文件，点开看图片、播放音视频或看开头的文本）。
const { bot, libraryOnly = false } = defineProps<{ bot: BotSummary; libraryOnly?: boolean }>();
const scope = useAgentScope();
const pickerRef = ref<InstanceType<typeof workspacePicker>>();
const workspaceSaving = ref(false);
const fileMenu = ref<InstanceType<typeof ElDropdown>>();
const fileAnchor = shallowRef({ getBoundingClientRect: () => new DOMRect() });
const menuFile = shallowRef<ResolvedDialogFile>();
const tab = ref<"timers" | "library">(libraryOnly ? "library" : "timers");
const files = ref<LibraryFile[]>([]);
const loading = ref(false);
const loadError = ref("");
const opened = ref<string>();
type Preview = { loading?: boolean; text?: string; error?: string };
const previews = reactive<Record<string, Preview>>({});
// ACT: 媒体之外的文件只读开头 20KB 文本；其他二进制与超大文件显示无法预览，以后可按类型接入文档预览。
const previewBytes = 20 * 1024;
let generation = 0;

const activeWorkspacePath = computed(() => {
  if (bot.workspace) return bot.workspace;
  const home = scope.directory();
  return home ? joinNativePath(home, bot.storeId) : bot.storeId;
});

const workspaceFileTarget = computed<ResolvedDialogFile | undefined>(() => {
  const path = activeWorkspacePath.value;
  const home = scope.directory();
  if (!home) return undefined;
  return resolveDialogFile(path, { directory: home, workspace: bot.workspace, storeId: bot.storeId });
});

async function chooseWorkspace() {
  if (workspaceSaving.value) return;
  const chosen = await pickerRef.value?.chooseDirectory();
  if (!chosen) return;
  workspaceSaving.value = true;
  try {
    await updateBotWorkspace(bot.file, chosen);
    ElMessage.success(`已绑定工作区：${workspaceDisplayName(chosen)}`);
  } catch (err) {
    ElMessage.error(errorMessage(err, "绑定工作区失败"));
  } finally {
    workspaceSaving.value = false;
  }
}

async function clearWorkspace() {
  if (workspaceSaving.value) return;
  workspaceSaving.value = true;
  try {
    await updateBotWorkspace(bot.file, null);
    ElMessage.success("已恢复默认专属工作区");
  } catch (err) {
    ElMessage.error(errorMessage(err, "解绑工作区失败"));
  } finally {
    workspaceSaving.value = false;
  }
}

// 打开资料库时读取该 Coda 的会话，会话有新内容（列表轮询到 modified 变化）时跟着刷新；切换到别的 Coda 先清空。
watch(() => bot.file, () => {
  files.value = [];
  loadError.value = "";
  opened.value = undefined;
  for (const path of Object.keys(previews)) delete previews[path];
});
watch(() => [tab.value === "library" ? bot.file : undefined, bot.modified, bot.workspace] as const, async ([file]) => {
  if (!file) return;
  const current = ++generation;
  loading.value = !files.value.length;
  try {
    const session = await botRequest<AgentConversation>("get", "/api/agent/get", { directory: scope.directory(), sessionFile: file });
    if (current !== generation) return;
    files.value = libraryOf(session.messages, scope.directory(), bot.storeId, bot.workspace);
    loadError.value = "";
    // 文件被改动后旧预览作废，已展开的重新读取。
    for (const path of Object.keys(previews)) delete previews[path];
    const currentOpened = files.value.find(item => item.key === opened.value);
    if (currentOpened) void preview(currentOpened);
  } catch (error) {
    if (current === generation) loadError.value = errorMessage(error, "读取资料库失败");
  } finally {
    if (current === generation) loading.value = false;
  }
}, { immediate: true });

async function preview(file: LibraryFile) {
  if (isMediaFile(file.path) || !file.resolved) return;
  previews[file.key] = { loading: true };
  try {
    try {
      previews[file.key] = { text: await useWorkspaceFiles(file.resolved.directory).readText(file.resolved.path, previewBytes) };
    } catch (primaryErr) {
      if (
        axios.isAxiosError(primaryErr)
        && primaryErr.response?.status === 404
        && file.resolved.fallbackDirectory
        && file.resolved.fallbackPath
      ) {
        previews[file.key] = {
          text: await useWorkspaceFiles(file.resolved.fallbackDirectory).readText(file.resolved.fallbackPath, previewBytes),
        };
      } else {
        throw primaryErr;
      }
    }
  } catch (error) {
    previews[file.key] = { error: errorMessage(error, "无法预览此文件") };
  }
}

function toggle(file: LibraryFile) {
  opened.value = opened.value === file.key ? undefined : file.key;
  if (opened.value && !previews[file.key]) void preview(file);
}

async function onFileContextMenu(event: MouseEvent) {
  if (!(event.target instanceof Element)) return;
  const target = readFileDataset(event.target);
  if (!target) return;
  event.preventDefault();
  fileMenu.value?.handleClose();
  menuFile.value = target;
  const anchor = event.clientX || event.clientY ? new DOMRect(event.clientX, event.clientY, 0, 0) : event.target.getBoundingClientRect();
  fileAnchor.value = { getBoundingClientRect: () => anchor };
  await nextTick();
  fileMenu.value?.handleOpen();
}

async function runFileCommand(command: string) {
  const target = menuFile.value;
  if (!target) return;
  try {
    if (command === "copyPath") await copyDialogFilePath(target);
    else if (command === "revealFile") await revealDialogFile(target);
  } catch (err) {
    ElMessage.error(errorMessage(err, "文件操作失败"));
  }
}
</script>

<style scoped lang="scss">
.detailBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-height: 0;

  .workspaceCard {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .workspaceActions {
      display: flex;
      flex-shrink: 0;
      align-items: center;
      gap: 2px;

      .el-button { margin: 0; padding: 4px 6px; }
    }
  }

  .detailList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    margin: 0;
    padding: 0;
    overflow: auto;
    list-style: none;
  }

  .detailItem {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
  }

  .fileItem {
    flex-direction: column;
    align-items: stretch;
    padding: 0;
  }

  .fileToggle {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace8) var(--uiSpace12);
    border: none;
    border-radius: var(--uiRadiusMd);
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;

    &:focus-visible { outline: 2px solid var(--uiBrand); outline-offset: -2px; }
  }

  .itemIcon { flex-shrink: 0; color: var(--uiTextSecondary); }

  .itemText {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 2px;
    min-width: 0;

    strong { overflow: hidden; color: var(--uiTextPrimary); font-size: var(--uiFontBodySm); font-weight: 500; text-overflow: ellipsis; white-space: nowrap; }
    span { overflow: hidden; color: var(--uiTextSecondary); font-size: var(--uiFontLabel); text-overflow: ellipsis; white-space: nowrap; }
  }

  .itemError { margin: 0; color: var(--uiDangerText); font-size: var(--uiFontLabel); }
  .fileItem > .itemError, .fileItem > .detailEmpty, .fileItem > .fileMedia { padding: 0 var(--uiSpace12) var(--uiSpace8); }

  .filePreview {
    max-height: 240px;
    margin: 0;
    padding: var(--uiSpace8) var(--uiSpace12) var(--uiSpace12);
    overflow: auto;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontLabel);
    white-space: pre-wrap;
    word-break: break-all;
  }

  .detailEmpty {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
  }
}
</style>
