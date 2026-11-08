<template>
  <div class="detailBody">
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
        <li v-for="file in files" :key="file.path" class="detailItem fileItem">
          <button type="button" class="fileToggle" :aria-expanded="opened === file.path" @click="toggle(file)">
            <icon-file-text class="itemIcon" :size="18" aria-hidden="true" />
            <span class="itemText">
              <strong>{{ file.name }}</strong>
              <span>{{ libraryActionLabel[file.action] }} · {{ file.path }}</span>
            </span>
          </button>
          <workspaceMedia v-if="opened === file.path && isMediaFile(file.path)" class="fileMedia" :path="file.path" :directory="scope.directory()!" />
          <p v-else-if="opened === file.path && previews[file.path]?.loading" class="detailEmpty" role="status">正在读取…</p>
          <p v-else-if="opened === file.path && previews[file.path]?.error" class="itemError" role="alert">{{ previews[file.path]?.error }}</p>
          <pre v-else-if="opened === file.path && previews[file.path]" class="filePreview">{{ previews[file.path]?.text }}</pre>
        </li>
      </ul>
      <p v-else-if="loading" class="detailEmpty" role="status" aria-busy="true">正在读取…</p>
      <p v-else-if="loadError" class="itemError" role="alert">{{ loadError }}</p>
      <p v-else class="detailEmpty">对话里还没有文件。</p>
    </template>
  </div>
</template>

<script setup lang="ts">
import { reactive, ref, watch } from "vue";
import { IconClock, IconFileText, IconRadar } from "@tabler/icons-vue";
import { useAgentScope } from "@/components/agent/scope";
import type { AgentConversation } from "@/components/agent/types";
import workspaceMedia from "@/components/workspaceMedia.vue";
import useWorkspaceFiles, { isMediaFile } from "@/lib/workspaceFiles";
import { libraryActionLabel, libraryOf, type LibraryFile } from "./botLibrary";
import { botRequest, describeTimer, errorMessage, type BotSummary } from "./botState";

// Coda 的详情内容：例行任务（只读，编辑走卡牌菜单的「例行任务」）和资料库（该 Coda 对话里出现过的文件，点开看图片、播放音视频或看开头的文本）。
const { bot, libraryOnly = false } = defineProps<{ bot: BotSummary; libraryOnly?: boolean }>();
const scope = useAgentScope();
const workspaceFiles = useWorkspaceFiles(() => scope.directory());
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

// 打开资料库时读取该 Coda 的会话，会话有新内容（列表轮询到 modified 变化）时跟着刷新；切换到别的 Coda 先清空。
watch(() => bot.file, () => {
  files.value = [];
  loadError.value = "";
  opened.value = undefined;
  for (const path of Object.keys(previews)) delete previews[path];
});
watch(() => [tab.value === "library" ? bot.file : undefined, bot.modified] as const, async ([file]) => {
  if (!file) return;
  const current = ++generation;
  loading.value = !files.value.length;
  try {
    const session = await botRequest<AgentConversation>("get", "/api/agent/get", { directory: scope.directory(), sessionFile: file });
    if (current !== generation) return;
    files.value = libraryOf(session.messages, scope.directory(), bot.storeId);
    loadError.value = "";
    // 文件被改动后旧预览作废，已展开的重新读取。
    for (const path of Object.keys(previews)) delete previews[path];
    if (opened.value) void preview(opened.value);
  } catch (error) {
    if (current === generation) loadError.value = errorMessage(error, "读取资料库失败");
  } finally {
    if (current === generation) loading.value = false;
  }
}, { immediate: true });

async function preview(path: string) {
  if (isMediaFile(path)) return;
  previews[path] = { loading: true };
  try {
    previews[path] = { text: await workspaceFiles.readText(path, previewBytes) };
  } catch (error) {
    previews[path] = { error: errorMessage(error, "无法预览此文件") };
  }
}

function toggle(file: LibraryFile) {
  opened.value = opened.value === file.path ? undefined : file.path;
  if (opened.value && !previews[file.path]) void preview(file.path);
}
</script>

<style scoped lang="scss">
.detailBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-height: 0;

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
    span { overflow: hidden; color: var(--uiTextSecondary); font-size: var(--uiFontLabel); text-overflow: ellipsis; }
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
