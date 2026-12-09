<template>
  <header class="agentMenu">
    <actionButton v-if="parentFile" class="backButton" iconOnly compactTouch aria-label="返回父 Agent" title="返回父 Agent" @click="emit('back')">
      <icon-arrow-left :size="16" aria-hidden="true" />
    </actionButton>
    <textInput
      v-if="editingName && !parentFile"
      ref="nameInput"
      v-model="nameDraft"
      class="conversationName"
      size="small"
      :maxlength="80"
      aria-label="对话名称"
      @keydown.enter="saveName"
      @keydown.esc.prevent="editingName = false"
      @blur="saveName" />
    <span v-else class="conversationName">
      <span class="conversationTitle" :class="{ readOnly: parentFile }" :title="name" :tabindex="sessionFile && !parentFile ? 0 : -1" @dblclick="editName" @keydown.enter.prevent="editName">{{ name }}</span>
    </span>
    <div class="menuActions">
      <popoverPanel v-if="subAgents?.length" v-model:visible="subAgentsVisible" trigger="click" placement="bottom-end" :width="340" :popperStyle="{ maxWidth: 'calc(100vw - 24px)' }" panelLabel="子 Agent">
        <template #reference>
          <actionButton class="menuAction subAgentTrigger" iconOnly compactTouch :aria-label="`子 Agent，共 ${subAgents.length} 个`" title="子 Agent">
            <icon-users-group :size="16" aria-hidden="true" />
            <span class="subAgentCount" aria-hidden="true">{{ subAgents.length }}</span>
          </actionButton>
        </template>
        <div class="subAgentMenu">
          <div class="subAgentHeader">子 Agent <span>{{ subAgents.length }}</span></div>
          <ul class="subAgentList" aria-label="子 Agent 列表">
            <li v-for="item in subAgents" :key="item.file" class="subAgentItem">
              <button
                class="subAgentSelect"
                :class="{ selected: item.file === sessionFile }"
                type="button"
                :aria-current="item.file === sessionFile ? 'true' : undefined"
                @click="selectSubAgent(item.file)">
                <span class="statusDot" :data-status="item.status" role="img" :aria-label="subAgentStatusLabels[item.status] ?? '状态待确认'" :title="subAgentStatusLabels[item.status] ?? '状态待确认'" />
                <span class="subAgentInfo">
                  <span class="subAgentNameRow">
                    <span class="subAgentName" :title="item.name">{{ item.name }}</span>
                    <span v-if="item.context === 'fork'" class="subAgentForkTag" :title="forkSourceTitle(item)">分叉</span>
                  </span>
                  <span v-if="item.context === 'fork' && item.forkedFrom" class="subAgentForkSource" :title="forkSourceTitle(item)">分叉自 {{ formatForkSource(item.forkedFrom) }}</span>
                  <span v-if="item.result || item.task" class="subAgentSummary">{{ item.result || item.task }}</span>
                </span>
                <icon-check v-if="item.file === sessionFile" class="selectedIcon" :size="15" aria-hidden="true" />
              </button>
            </li>
          </ul>
        </div>
      </popoverPanel>
      <actionButton
        v-if="canArchive && !parentFile && sessionFile"
        class="menuAction"
        iconOnly
        compactTouch
        :disabled="loading || (!currentArchived && currentBusy)"
        :aria-label="currentArchived ? '取消归档对话' : '归档对话'"
        :title="currentArchived ? '取消归档对话' : '归档对话'"
        @click="emit('archive', sessionFile, !currentArchived)">
        <component :is="currentArchived ? IconArchiveOff : IconArchive" :size="16" aria-hidden="true" />
      </actionButton>
      <actionButton v-if="!parentFile" class="menuAction" iconOnly compactTouch aria-label="新建对话" title="新建对话" @click="emit('newChat')"><icon-message-plus :size="16" aria-hidden="true" /></actionButton>
      <popoverPanel v-if="!parentFile" v-model:visible="historyVisible" trigger="click" placement="bottom-end" :width="292" panelLabel="历史对话" @show="emit('history')">
        <template #reference>
          <actionButton
            class="menuAction historyTrigger"
            iconOnly
            compactTouch
            :loading="loading"
            :aria-label="hasUnreadHistory ? '历史对话（有已完成未查看的对话）' : '历史对话'"
            :title="hasUnreadHistory ? '历史对话（有已完成未查看的对话）' : '历史对话'">
            <icon-history :size="16" aria-hidden="true" />
            <span v-if="hasUnreadHistory" class="historyUnreadDot" aria-hidden="true" />
          </actionButton>
        </template>
        <div class="historyList" role="group" aria-label="历史对话">
          <p v-if="!activeHistory.length" class="historyTips" role="status">
            {{ loading ? "正在加载对话…" : archivedHistory.length ? "暂无活跃对话，点击“新建对话”开始。" : "暂无历史对话，点击“新建对话”开始。" }}
          </p>
          <div
            v-for="item in activeHistory"
            :key="item.file"
            class="historyItem"
            :class="{ selected: item.file === sessionFile }">
            <button
              class="historySelect"
              type="button"
              :aria-current="item.file === sessionFile ? 'true' : undefined"
              :title="item.name"
              @click="selectConversation(item.file)">
              <icon-message-circle :size="16" />
              <span class="historyName">{{ item.name }}</span>
              <span
                v-if="isHistoryRunning(item.file)"
                class="historyStatusDot running"
                role="img"
                aria-label="进行中"
                title="进行中" />
              <span
                v-else-if="isHistoryUnread(item.file)"
                class="historyStatusDot unread"
                role="img"
                aria-label="已完成，尚未查看"
                title="已完成，尚未查看" />
              <icon-check v-else-if="item.file === sessionFile" :size="15" />
            </button>
            <actionButton class="historyAction" iconOnly compactTouch :aria-label="`重命名对话 ${item.name}`" title="重命名对话" @click.stop="renameHistory(item)">
              <icon-pencil :size="14" aria-hidden="true" />
            </actionButton>
            <actionButton
              v-if="canArchive"
              class="historyAction"
              iconOnly
              compactTouch
              :disabled="item.file === sessionFile && currentBusy"
              :aria-label="`归档对话 ${item.name}`"
              title="归档对话"
              @click.stop="archiveFromHistory(item.file, true)">
              <icon-archive :size="14" aria-hidden="true" />
            </actionButton>
            <actionButton v-if="history.length > 1" class="historyAction" iconOnly compactTouch :aria-label="`移除历史对话 ${item.name}`" title="移除历史对话" @click.stop="emit('remove', item.file)">
              <icon-trash :size="14" aria-hidden="true" />
            </actionButton>
          </div>
          <div v-if="canArchive && archivedHistory.length" class="archivedSection">
            <button
              type="button"
              class="archivedToggle"
              :aria-expanded="archivedExpanded"
              @click="archivedExpanded = !archivedExpanded">
              <component :is="archivedExpanded ? IconChevronDown : IconChevronRight" :size="14" aria-hidden="true" />
              <span>已归档</span>
              <span class="archivedCount">{{ archivedHistory.length }}</span>
            </button>
            <div v-if="archivedExpanded" class="archivedList">
              <div
                v-for="item in archivedHistory"
                :key="item.file"
                class="historyItem isArchived"
                :class="{ selected: item.file === sessionFile }">
                <button
                  class="historySelect"
                  type="button"
                  :aria-current="item.file === sessionFile ? 'true' : undefined"
                  :title="item.name"
                  @click="selectConversation(item.file)">
                  <icon-archive :size="15" />
                  <span class="historyName">{{ item.name }}</span>
                  <icon-check v-if="item.file === sessionFile" :size="15" />
                </button>
                <actionButton
                  class="historyAction"
                  iconOnly
                  compactTouch
                  :aria-label="`取消归档 ${item.name}`"
                  title="取消归档"
                  @click.stop="archiveFromHistory(item.file, false)">
                  <icon-archive-off :size="14" aria-hidden="true" />
                </actionButton>
                <actionButton v-if="history.length > 1" class="historyAction" iconOnly compactTouch :aria-label="`移除历史对话 ${item.name}`" title="移除历史对话" @click.stop="emit('remove', item.file)">
                  <icon-trash :size="14" aria-hidden="true" />
                </actionButton>
              </div>
            </div>
          </div>
        </div>
      </popoverPanel>
      <actionButton v-if="scope.kind === 'project'" class="menuAction" iconOnly compactTouch :loading="configLoading" aria-label="媒体生成控制" title="媒体生成控制" @click="openMediaConfig">
        <icon-adjustments-horizontal :size="16" aria-hidden="true" />
      </actionButton>
      <slot name="actions" />
      <actionButton v-if="scope.kind === 'project'" class="menuAction" iconOnly compactTouch aria-label="关闭对话" title="关闭" @click="emit('close')"><icon-x :size="16" aria-hidden="true" /></actionButton>
    </div>
  </header>
  <pluginConfigDialog v-if="mediaTool" v-model="configVisible" :plugin="mediaTool" :canManage="canManageTools" />
</template>

<script setup lang="ts">
import axios from "axios";
import { computed, nextTick, ref, shallowRef, watch } from "vue";
import { toast } from "@/components/ui/toast";
import { confirmDialog } from "@/components/ui/confirmDialog";
import type { AgentHistory } from "./types";
import type { AgentSubAgent } from "@coda/contracts/agent/types";
import actionButton from "@/components/ui/actionButton.vue";
import popoverPanel from "@/components/ui/popoverPanel.vue";
import textInput from "@/components/ui/textInput.vue";
import pluginConfigDialog from "@/components/settings/panels/pluginMarket/pluginConfigDialog.vue";
import type { Plugin } from "@/components/settings/panels/pluginMarket/types";
import { useAgentScope } from "./scope";
import {
  IconMessagePlus, IconHistory,
  IconX, IconPencil, IconTrash,
  IconMessageCircle, IconCheck, IconAdjustmentsHorizontal,
  IconArrowLeft, IconUsersGroup,
  IconArchive, IconArchiveOff, IconChevronDown, IconChevronRight,
} from "@tabler/icons-vue";

const props = defineProps<{
  name: string;
  history: AgentHistory[];
  sessionFile?: string;
  loading: boolean;
  subAgents?: AgentSubAgent[];
  parentFile?: string;
  currentArchived?: boolean;
  currentBusy?: boolean;
  runningFiles?: string[];
  unreadFiles?: string[];
}>();
const emit = defineEmits<{ newChat: []; history: []; select: [file: string]; rename: [file: string, name: string]; archive: [file: string, archived: boolean]; remove: [file: string]; close: []; openSubAgent: [file: string]; back: [] }>();
// bot 常驻整页、不直接生成媒体，不提供关闭与媒体生成控制。
const scope = useAgentScope();
const canArchive = computed(() => scope.kind === "project" && scope.surface === "harness");
const historyVisible = ref(false);
const archivedExpanded = ref(false);
const activeHistory = computed(() => (canArchive.value ? props.history.filter(item => !item.archived) : props.history));
const archivedHistory = computed(() => (canArchive.value ? props.history.filter(item => item.archived) : []));
const hasUnreadHistory = computed(() => Boolean(props.unreadFiles?.some(file => file !== props.sessionFile)));
function isHistoryRunning(file: string): boolean {
  return Boolean(props.runningFiles?.includes(file));
}
function isHistoryUnread(file: string): boolean {
  return file !== props.sessionFile && !isHistoryRunning(file) && Boolean(props.unreadFiles?.includes(file));
}
const subAgentsVisible = ref(false);
const editingName = ref(false);
const nameDraft = ref("");
const nameInput = ref<InstanceType<typeof textInput>>();
const configVisible = ref(false);
const configLoading = ref(false);
const canManageTools = ref(false);
const mediaTool = shallowRef<Plugin>();
const subAgentStatusLabels: Record<string, string> = {
  pending: "准备中", running: "执行中", completed: "已完成", error: "失败",
  limited: "达到限制", cancelled: "已取消", inputRequired: "等待补充", unknown: "状态待确认",
};

watch(() => [props.sessionFile, props.parentFile], () => {
  editingName.value = false;
  historyVisible.value = false;
  subAgentsVisible.value = false;
});

async function openMediaConfig() {
  if (configLoading.value) return;
  configLoading.value = true;
  try {
    const { data } = await axios.get<{ code: number; data: { tools: (Plugin & { loadError?: string })[]; canManage: boolean }; message?: string }>("/api/tools/get", {
      headers: { "Cache-Control": "no-cache", "x-coda-workspace": "1" },
    });
    if (data.code !== 200) throw new Error(data.message || "读取工具配置失败");
    const tool = data.data.tools.find(tool => tool.name === "mediaGeneration");
    if (!tool) throw new Error("请先安装媒体生成工具");
    if (tool.loadError) throw new Error(tool.loadError);
    mediaTool.value = { ...tool, key: `tool:${tool.name}`, type: "tool" };
    canManageTools.value = data.data.canManage;
    configVisible.value = true;
  } catch (error) {
    toast.error(axios.isAxiosError(error) ? error.response?.data?.message || "读取工具配置失败" : error instanceof Error ? error.message : "读取工具配置失败");
  } finally { configLoading.value = false; }
}

function selectConversation(file: string) {
  historyVisible.value = false;
  emit("select", file);
}

function archiveFromHistory(file: string, archived: boolean) {
  if (archived && file === props.sessionFile) historyVisible.value = false;
  emit("archive", file, archived);
}

function selectSubAgent(file: string) {
  subAgentsVisible.value = false;
  emit("openSubAgent", file);
}

function formatForkSource(from: NonNullable<AgentSubAgent["forkedFrom"]>): string {
  return from.leafId ? `节点 ${from.leafId.slice(0, 8)}` : from.file;
}

function forkSourceTitle(item: AgentSubAgent): string {
  if (!item.forkedFrom) return "分叉自当前对话上下文";
  return item.forkedFrom.leafId
    ? `来源文件 ${item.forkedFrom.file} · 节点 ${item.forkedFrom.leafId}`
    : `来源文件 ${item.forkedFrom.file}`;
}

async function editName() {
  if (!props.sessionFile || props.parentFile) return;
  nameDraft.value = props.name;
  editingName.value = true;
  await nextTick();
  nameInput.value?.select();
}

function saveName(event: Event) {
  if (!editingName.value || (event instanceof KeyboardEvent && event.isComposing)) return;
  const value = nameDraft.value.trim();
  if (value && props.sessionFile && !props.parentFile) emit("rename", props.sessionFile, value);
  editingName.value = false;
}

async function renameHistory(item: AgentHistory) {
  const result = await confirmDialog.prompt("请输入对话名称", "重命名对话", {
    inputValue: item.name,
    confirmButtonText: "保存",
    cancelButtonText: "取消",
    inputValidator: value => !!value?.trim() && value.trim().length <= 80 || "请输入 1–80 个字符的对话名称",
  }).catch(() => null);
  if (result) emit("rename", item.file, result.value.trim());
}
</script>

<style lang="scss" scoped>
.agentMenu {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
  height: 44px;
  min-width: 0;
  padding: 0 12px;
  box-sizing: border-box;

  .backButton.actionButton {
    width: 28px;
    height: 28px;
  }

  .conversationName {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--uiTextPrimary);
    font-size: 14px;
    font-weight: 500;

    .conversationTitle {
      cursor: text;
      user-select: text;
      &.readOnly { cursor: default; }
    }
  }

  .menuActions {
    display: flex;
    flex-shrink: 0;
    gap: 2px;

    .subAgentTrigger {
      position: relative;
      margin-right: 4px;

      .subAgentCount {
        box-sizing: border-box;
        position: absolute;
        top: -2px;
        right: -4px;
        min-width: 15px;
        height: 15px;
        padding: 0 4px;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrandFill);
        color: var(--uiTextOnBrand);
        font-size: var(--uiFontCaption);
        font-weight: 600;
        line-height: 15px;
        font-variant-numeric: tabular-nums;
      }
    }

    .menuAction {
      width: 28px;
      height: 28px;
    }

    .historyTrigger {
      position: relative;

      .historyUnreadDot {
        position: absolute;
        top: 4px;
        right: 4px;
        width: 5px;
        height: 5px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrand);
        pointer-events: none;
      }
    }
  }
}

.subAgentMenu {
  .subAgentHeader {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 2px 8px 10px;
    color: var(--uiTextPrimary);
    font-size: 13px;
    font-weight: 500;

    span { color: var(--uiTextSecondary); font-weight: 400; }
  }

  .subAgentList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    max-height: 360px;
    padding: 0;
    margin: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    list-style: none;

    .subAgentItem {
      min-width: 0;

      .subAgentSelect {
        display: flex;
        align-items: flex-start;
        gap: var(--uiSpace10);
        width: 100%;
        padding: var(--uiSpace8) var(--uiMenuItemPaddingX);
        border: 0;
        border-radius: var(--uiRadiusMd);
        background: transparent;
        color: var(--uiTextPrimary);
        font: inherit;
        text-align: left;
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        &.selected { background: var(--uiFillSubtle); }
        &:hover, &:focus-visible { outline: none; background: var(--uiFillDefault); }

        .statusDot {
          flex-shrink: 0;
          width: 7px;
          height: 7px;
          margin-top: 6px;
          border-radius: 50%;
          background: var(--uiTextTertiary);

          &[data-status="running"] { background: var(--uiBrand); }
          &[data-status="completed"] { background: var(--uiSuccessIcon); }
          &[data-status="error"] { background: var(--uiDangerIcon); }
          &[data-status="limited"], &[data-status="inputRequired"], &[data-status="unknown"] { background: var(--uiWarningIcon); }
        }

        .subAgentInfo {
          display: flex;
          flex: 1;
          min-width: 0;
          flex-direction: column;
          gap: 4px;

          .subAgentNameRow {
            display: flex;
            align-items: center;
            gap: var(--uiSpace6);
            min-width: 0;

            .subAgentName {
              min-width: 0;
              overflow: hidden;
              text-overflow: ellipsis;
              white-space: nowrap;
              font-size: 13px;
              line-height: 20px;
            }

            .subAgentForkTag {
              flex-shrink: 0;
              padding: 0 var(--uiSpace6);
              border: 1px solid var(--uiBorderSubtle);
              border-radius: var(--uiRadiusSm);
              background: var(--uiFillSubtle);
              color: var(--uiTextSecondary);
              font-size: var(--uiFontCaption);
              line-height: var(--uiLineCaption);
              font-weight: 500;
              white-space: nowrap;
            }
          }

          .subAgentForkSource {
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;
            color: var(--uiTextTertiary);
            font-size: var(--uiFontCaption);
            line-height: var(--uiLineCaption);
          }

          .subAgentSummary {
            display: -webkit-box;
            -webkit-box-orient: vertical;
            -webkit-line-clamp: 2;
            overflow: hidden;
            overflow-wrap: anywhere;
            color: var(--uiTextSecondary);
            font-size: 12px;
            line-height: 18px;
          }
        }

        .selectedIcon { flex-shrink: 0; margin-top: 2px; color: var(--uiAccent); }
      }
    }
  }
}

.historyList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  max-height: 320px;
  overflow-y: auto;

  .historyTips {
    margin: var(--uiSpace12) var(--uiSpace8);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: 1.7;
    text-align: center;
  }

  .historyItem {
    display: flex;
    align-items: center;
    width: 100%;
    border-radius: var(--uiRadiusMd);
    color: var(--uiTextPrimary);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    &.selected {
      color: var(--uiTextPrimary);
      background: var(--uiFillSubtle);
      font-weight: 600;
    }

    &:hover,
    &:focus-within {
      background: var(--uiFillDefault);
    }

    .historySelect {
      display: flex;
      flex: 1;
      min-width: 0;
      align-items: center;
      gap: var(--uiSpace8);
      padding: var(--uiSpace8) var(--uiMenuItemPaddingX);
      border: 0;
      border-radius: inherit;
      color: inherit;
      background: transparent;
      font: inherit;
      text-align: left;
      cursor: pointer;

      &:focus-visible {
        outline: none;
      }

      .historyName {
        flex: 1;
        min-width: 0;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .historyStatusDot {
        flex-shrink: 0;
        width: 6px;
        height: 6px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrand);

        &.running {
          animation: historyRunningPulse var(--uiDurationPulse) var(--uiEaseInOut) infinite;
        }
      }
    }

    svg {
      flex-shrink: 0;
    }

    .historyAction {
      flex-shrink: 0;
      width: 24px;
      height: 24px;
      margin: 0;
      padding: 0;

      &:last-child {
        margin-right: 6px;
      }
    }

    &.isArchived {
      color: var(--uiTextSecondary);
    }
  }

  .archivedSection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    margin-top: var(--uiSpace4);
    padding-top: var(--uiSpace6);
    border-top: 1px solid var(--uiBorderSubtle);

    .archivedToggle {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      width: 100%;
      height: 30px;
      padding: 0 var(--uiMenuItemPaddingX);
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: transparent;
      color: var(--uiTextTertiary);
      font-family: inherit;
      font-size: var(--uiFontLabel);
      font-weight: 500;
      text-align: left;
      cursor: pointer;
      -webkit-user-select: none;
      user-select: none;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover,
      &:focus-visible {
        outline: none;
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
      }

      .archivedCount {
        margin-left: auto;
        font-variant-numeric: tabular-nums;
      }
    }

    .archivedList {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
    }
  }
}

@keyframes historyRunningPulse {
  0%, 100% { opacity: 1; transform: scale(1); }
  50% { opacity: 0.4; transform: scale(0.8); }
}

@media (prefers-reduced-motion: reduce) {
  .historyList .historyItem .historySelect .historyStatusDot.running {
    animation: none;
  }
}
</style>
