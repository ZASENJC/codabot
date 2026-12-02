<template>
  <div class="detailBody" @contextmenu="onFileContextMenu">
    <div v-if="!bot.members && !libraryOnly && !membersOnly" class="workspaceCard" v-bind="fileDataset(workspaceFileTarget)" :title="activeWorkspacePath">
      <icon-folder class="itemIcon" :size="18" aria-hidden="true" />
      <div class="itemText">
        <strong>{{ bot.workspace ? workspaceDisplayName(bot.workspace) : "默认专属工作区" }}</strong>
        <span>{{ activeWorkspacePath }}</span>
      </div>
      <div v-if="hostCapabilities.agentTools" class="workspaceActions">
        <actionButton compactTouch :loading="workspaceSaving" @click="chooseWorkspace">{{ bot.workspace ? "更换" : "绑定" }}</actionButton>
        <actionButton v-if="bot.workspace" compactTouch :disabled="workspaceSaving" @click="clearWorkspace">解绑</actionButton>
      </div>
    </div>
    <workspacePicker v-if="!bot.members && !libraryOnly && !membersOnly && hostCapabilities.agentTools" ref="pickerRef" hideTrigger />
    <segmentedRadio v-if="!libraryOnly && !membersOnly" v-model="tab" :options="tabOptions" aria-label="详情分类" />
    <template v-if="tab === 'members' && bot.members">
      <ul v-if="groupMembers.length" class="detailList">
        <li v-for="member in groupMembers" :key="member.file" class="detailItem memberItem">
          <botAvatar :file="member.file" :mood="botMood(member)" :animate="isBotRunning(member)" :size="24" />
          <div class="itemText">
            <strong>{{ member.name }}</strong>
            <span v-if="isBotRunning(member)">{{ liveBotActivityLabel(member.file) ?? "正在回复" }}</span>
          </div>
          <span v-if="isBotRunning(member)" class="memberRunningDot" aria-hidden="true" />
        </li>
      </ul>
      <div v-if="canEditMembers" class="memberAddSection">
        <template v-if="addingMembers">
          <span class="addHint">选择要加入的 Coda（还可加 {{ remainingMemberSlots }} 位）</span>
          <ul v-if="candidateBots.length" class="detailList candidateList" role="group" aria-label="可添加的 Coda">
            <li v-for="candidate in candidateBots" :key="candidate.file">
              <button
                type="button"
                class="candidateButton"
                :class="{ selected: pickedToAdd.includes(candidate.file) }"
                :aria-pressed="pickedToAdd.includes(candidate.file)"
                :disabled="addingSaving || (!pickedToAdd.includes(candidate.file) && pickedToAdd.length >= remainingMemberSlots)"
                @click="toggleCandidate(candidate.file)">
                <botAvatar :file="candidate.file" :size="24" />
                <span class="candidateName">{{ candidate.name }}</span>
                <icon-check v-if="pickedToAdd.includes(candidate.file)" class="candidateCheck" :size="14" aria-hidden="true" />
              </button>
            </li>
          </ul>
          <p v-else class="detailEmpty">没有可添加的其他 Coda。</p>
          <div class="addActions">
            <actionButton variant="ink" size="medium" compactTouch :loading="addingSaving" :disabled="!pickedToAdd.length" @click="submitAddMembers">
              添加{{ pickedToAdd.length ? `（${pickedToAdd.length}）` : "" }}
            </actionButton>
            <actionButton variant="secondary" size="medium" compactTouch :disabled="addingSaving" @click="cancelAddMembers">取消</actionButton>
          </div>
        </template>
        <actionButton v-else-if="remainingMemberSlots > 0 && candidateBots.length" class="addTriggerButton" variant="secondary" size="medium" compactTouch @click="addingMembers = true">
          <icon-plus :size="16" aria-hidden="true" />
          <span>新增成员</span>
        </actionButton>
        <p v-else-if="remainingMemberSlots <= 0" class="detailEmpty">已达 {{ maxMembers }} 位成员上限。</p>
        <p v-else class="detailEmpty">其他 Coda 都已在群里。</p>
      </div>
    </template>
    <template v-else-if="tab === 'timers'">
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
    <dropdownMenu ref="fileMenu" trigger="contextmenu" virtualTriggering :virtualRef="fileAnchor" placement="bottom-start" menuLabel="文件操作" @command="runFileCommand">
      <template #dropdown>
        <template v-if="menuFile">
          <dropdownItem command="copyPath" :icon="IconCopy">复制绝对路径</dropdownItem>
          <dropdownItem v-if="hostCapabilities.revealFile" command="revealFile" :icon="IconFolderOpen">在文件夹中打开</dropdownItem>
        </template>
      </template>
    </dropdownMenu>
  </div>
</template>

<script setup lang="ts">
import axios from "axios";
import { computed, nextTick, reactive, ref, shallowRef, watch } from "vue";
import { IconCheck, IconClock, IconCopy, IconFileText, IconFolder, IconFolderOpen, IconPlus, IconRadar } from "@tabler/icons-vue";
import { toast } from "@/components/ui/toast";
import { useAgentScope } from "@/components/agent/scope";
import actionButton from "@/components/ui/actionButton.vue";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import segmentedRadio, { type SegmentedRadioOption } from "@/components/ui/segmentedRadio.vue";
import type { AgentConversation } from "@/components/agent/types";
import workspaceMedia from "@/components/workspaceMedia.vue";
import workspacePicker from "@/components/workspacePicker.vue";
import { hostCapabilities } from "@/lib/host";
import { mobileConnection } from "@/lib/mobile";
import { isRemoteConnection } from "@/lib/platform";
import { copyDialogFilePath, fileDataset, joinNativePath, readFileDataset, resolveDialogFile, revealDialogFile, workspaceDisplayName, type ResolvedDialogFile } from "@/lib/codaFiles";
import useWorkspaceFiles, { isMediaFile } from "@/lib/workspaceFiles";
import botAvatar from "./botAvatar.vue";
import { libraryActionLabel, libraryOf, type LibraryFile } from "./botLibrary";
import { addGroupMembers, botMood, botRequest, bots, byCreation, describeTimer, errorMessage, findBot, isBotRunning, liveBotActivityLabel, maxMembers, updateBotWorkspace, type BotSummary } from "./botState";

// Coda 的详情内容：群聊成员管理、工作区绑定、例行任务（只读，编辑走卡牌菜单的「例行任务」）和资料库（该 Coda 对话里出现过的文件，点开看图片、播放音视频或看开头的文本）。
const { bot, libraryOnly = false, membersOnly = false } = defineProps<{ bot: BotSummary; libraryOnly?: boolean; membersOnly?: boolean }>();
const scope = useAgentScope();
const pickerRef = ref<InstanceType<typeof workspacePicker>>();
const workspaceSaving = ref(false);
type DropdownMenuHandle = { handleOpen: () => void; handleClose: () => void };
const fileMenu = ref<DropdownMenuHandle>();
const fileAnchor = shallowRef({ getBoundingClientRect: () => new DOMRect() });
const menuFile = shallowRef<ResolvedDialogFile>();
const tab = ref<"members" | "timers" | "library">(
  membersOnly ? "members" : libraryOnly ? "library" : bot.members ? "members" : "timers",
);
const addingMembers = ref(false);
const pickedToAdd = ref<string[]>([]);
const addingSaving = ref(false);
const canEditMembers = computed(() =>
  (mobileConnection.value.mode === "local" || mobileConnection.value.kind === "relay")
  && (!isRemoteConnection || mobileConnection.value.kind === "relay"),
);
const groupMembers = computed(() =>
  (bot.members ?? []).flatMap(file => {
    const matched = findBot(file);
    return matched && !matched.members ? [matched] : [];
  }),
);
const tabOptions = computed<SegmentedRadioOption<"members" | "timers" | "library">[]>(() => [
  ...(bot.members ? [{ value: "members" as const, label: `成员（${groupMembers.value.length}）` }] : []),
  { value: "timers", label: `例行任务${bot.timers.length ? `（${bot.timers.length}）` : ""}` },
  { value: "library", label: "资料库" },
]);
const remainingMemberSlots = computed(() => Math.max(0, maxMembers - groupMembers.value.length));
const candidateBots = computed(() => {
  const memberSet = new Set(bot.members ?? []);
  return bots.value.filter(item => !item.members && !memberSet.has(item.file)).sort(byCreation);
});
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
    toast.success(`已绑定工作区：${workspaceDisplayName(chosen)}`);
  } catch (err) {
    toast.error(errorMessage(err, "绑定工作区失败"));
  } finally {
    workspaceSaving.value = false;
  }
}

async function clearWorkspace() {
  if (workspaceSaving.value) return;
  workspaceSaving.value = true;
  try {
    await updateBotWorkspace(bot.file, null);
    toast.success("已恢复默认专属工作区");
  } catch (err) {
    toast.error(errorMessage(err, "解绑工作区失败"));
  } finally {
    workspaceSaving.value = false;
  }
}

function toggleCandidate(file: string) {
  if (addingSaving.value) return;
  if (pickedToAdd.value.includes(file)) {
    pickedToAdd.value = pickedToAdd.value.filter(item => item !== file);
    return;
  }
  if (pickedToAdd.value.length >= remainingMemberSlots.value) return;
  pickedToAdd.value = [...pickedToAdd.value, file];
}

function cancelAddMembers() {
  if (addingSaving.value) return;
  addingMembers.value = false;
  pickedToAdd.value = [];
}

async function submitAddMembers() {
  if (!pickedToAdd.value.length || addingSaving.value) return;
  addingSaving.value = true;
  try {
    const count = pickedToAdd.value.length;
    await addGroupMembers(bot.file, pickedToAdd.value);
    addingMembers.value = false;
    pickedToAdd.value = [];
    toast.success(`已新增 ${count} 位群聊成员`);
  } catch (err) {
    toast.error(errorMessage(err, "新增群聊成员失败"));
  } finally {
    addingSaving.value = false;
  }
}

watch(candidateBots, list => {
  if (!pickedToAdd.value.length) return;
  const valid = new Set(list.map(item => item.file));
  pickedToAdd.value = pickedToAdd.value.filter(file => valid.has(file)).slice(0, remainingMemberSlots.value);
});

// 打开资料库时读取该 Coda 的会话，会话有新内容（列表轮询到 modified 变化）时跟着刷新；切换到别的 Coda 先清空。
watch(() => [bot.file, Boolean(bot.members)] as const, ([, isGroup], previous) => {
  addingMembers.value = false;
  pickedToAdd.value = [];
  if (!libraryOnly && !membersOnly) {
    if (!isGroup && tab.value === "members") tab.value = "timers";
    else if (isGroup && previous && !previous[1]) tab.value = "members";
  }
  if (previous && previous[0] === bot.file) return;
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

async function runFileCommand(command: unknown) {
  const target = menuFile.value;
  if (!target) return;
  try {
    if (command === "copyPath") await copyDialogFilePath(target);
    else if (command === "revealFile") await revealDialogFile(target);
  } catch (err) {
    toast.error(errorMessage(err, "文件操作失败"));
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

      .actionButton { padding: 0 6px; }

      @media (max-width: 640px), (pointer: coarse) {
        gap: var(--uiSpace8);
      }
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

    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover { background: var(--uiFillDefault); }
    &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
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

  .memberItem {
    .memberRunningDot {
      flex-shrink: 0;
      width: 7px;
      height: 7px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrand);
    }
  }

  .memberAddSection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);

    .addHint {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }

    .addTriggerButton {
      align-self: flex-start;
    }

    .candidateList {
      max-height: 220px;

      li { list-style: none; }
    }

    .candidateButton {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      width: 100%;
      min-height: 36px;
      padding: var(--uiSpace6) var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      text-align: start;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      @media (max-width: 640px), (hover: none) and (pointer: coarse) {
        min-height: 44px;
      }

      &.selected {
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
      }

      &:hover:not(:disabled) {
        background: var(--uiFillDefault);
      }

      &.selected:hover:not(:disabled) {
        background: var(--uiBrandTintStrong);
        color: var(--uiTextPrimary);
      }

      &:focus-visible,
      &.selected:focus-visible {
        outline: none;
        background: var(--uiBrandTintStrong);
        color: var(--uiTextPrimary);
      }

      &:disabled {
        opacity: 0.4;
        cursor: not-allowed;
      }

      .candidateName {
        flex: 1;
        min-width: 0;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .candidateCheck {
        flex-shrink: 0;
        color: currentColor;
      }
    }

    .addActions {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
    }
  }
}
</style>
