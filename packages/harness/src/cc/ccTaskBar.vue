<template>
  <div ref="dockRef" class="ccTaskDock" role="region" aria-label="子代理与后台任务">
    <!-- 展开的任务清单浮层：2 项及以上时向上浮出，点击任一项打开详情弹窗 -->
    <div v-if="trayOpen" class="ccTaskTray" role="region" aria-label="子代理与后台任务列表">
      <div class="ccTaskTrayHead">
        <span class="ccTaskTrayTitle">子代理与后台任务</span>
        <span class="ccTaskTrayMeta tabularNums">{{ trayMetaText }}</span>
        <span class="ccTaskSpacer" />
        <button v-if="!ended" type="button" class="ccTaskHeadBtn" @click="onOpenTerminal">去终端</button>
        <button type="button" class="ccTaskIconBtn" aria-label="收起列表" title="收起" @click="trayOpen = false">
          <icon-x :size="14" aria-hidden="true" />
        </button>
      </div>
      <div class="ccTaskTrayList" role="list">
        <button
          v-if="unmatchedFooterText"
          type="button"
          class="ccTaskRow"
          role="listitem"
          @click="onOpenTerminal">
          <span class="ccTaskPulse" aria-hidden="true" />
          <icon-terminal-2 class="ccTaskKindIcon" :size="14" aria-hidden="true" />
          <span class="ccTaskTag">后台</span>
          <span class="ccTaskRowTitle">{{ unmatchedFooterText }}（较早启动，在终端中运行）</span>
          <span class="ccTaskRowMeta">去终端</span>
          <icon-chevron-right class="ccTaskChevron" :size="14" aria-hidden="true" />
        </button>
        <button
          v-for="item in displayTasks"
          :key="item.key"
          type="button"
          class="ccTaskRow"
          role="listitem"
          @click="openDetail(item)">
          <span v-if="item.status === 'running'" class="ccTaskPulse" aria-hidden="true" />
          <span v-else class="ccTaskDot" :data-status="item.status" aria-hidden="true" />
          <component :is="item.kind === 'subagent' ? IconUsersGroup : IconTerminal2" class="ccTaskKindIcon" :size="14" aria-hidden="true" />
          <span class="ccTaskTag">{{ item.kind === "subagent" ? "子代理" : "后台" }}</span>
          <span class="ccTaskRowTitle" :title="item.summary || item.title">{{ item.title }}</span>
          <span class="ccTaskRowMeta tabularNums">{{ rowMeta(item) }}</span>
          <icon-chevron-right class="ccTaskChevron" :size="14" aria-hidden="true" />
        </button>
      </div>
    </div>

    <!-- 固定在输入框上方的单行状态条 -->
    <button
      type="button"
      class="ccTaskBar"
      :class="{ isOpen: trayOpen }"
      :aria-expanded="directOpenItem ? Boolean(selectedTask) : trayOpen"
      :aria-label="barAriaLabel"
      @click="onBarClick">
      <span v-if="hasRunning" class="ccTaskPulse" aria-hidden="true" />
      <span v-else class="ccTaskDot" :data-status="barTone" aria-hidden="true" />
      <span class="ccTaskSummary tabularNums">{{ barSummary }}</span>
      <span v-if="barPreview" class="ccTaskPreview">{{ barPreview }}</span>
      <component
        :is="directOpenItem || (!displayTasks.length && unmatchedFooterText) ? IconChevronRight : IconChevronUp"
        class="ccTaskBarChevron"
        :class="{ rotated: !directOpenItem && displayTasks.length > 0 && trayOpen }"
        :size="14"
        aria-hidden="true" />
    </button>

    <!-- 详情弹窗：点击单条任务或子代理后打开，支持在弹窗内切换任务、加载完整输出与展开子代理记录 -->
    <modalDialog
      :modelValue="Boolean(selectedTask)"
      width="min(760px, 92vw)"
      alignCenter
      destroyOnClose
      @update:modelValue="onModalToggle">
      <template #header="{ titleId, titleClass }">
        <template v-if="selectedTask">
          <span v-if="selectedTask.status === 'running'" class="ccTaskPulse" aria-hidden="true" />
          <span v-else class="ccTaskDot" :data-status="selectedTask.status" aria-hidden="true" />
          <span class="ccTaskTag">{{ selectedTask.kind === "subagent" ? "子代理" : "后台任务" }}</span>
          <span :id="titleId" :class="[titleClass, 'ccTaskModalTitle']" :title="selectedTask.title">{{ selectedTask.title }}</span>
          <span class="ccTaskStatusTag" :data-status="selectedTask.status">{{ statusLabel(selectedTask) }}</span>
        </template>
      </template>

      <div v-if="selectedTask" class="ccTaskModalBody">
        <!-- 多项时可在弹窗顶部直接切换，不必关了再开 -->
        <div v-if="displayTasks.length > 1" class="ccTaskSwitcher" role="tablist" aria-label="切换子代理或后台任务">
          <button
            v-for="item in displayTasks"
            :key="item.key"
            type="button"
            role="tab"
            class="ccTaskSwitchPill"
            :class="{ isActive: item.key === selectedTask.key }"
            :aria-selected="item.key === selectedTask.key"
            :title="item.summary || item.title"
            @click="selectTask(item)">
            <span v-if="item.status === 'running'" class="ccTaskPulse compact" aria-hidden="true" />
            <span v-else class="ccTaskDot compact" :data-status="item.status" aria-hidden="true" />
            <span class="ccTaskSwitchName">{{ item.title }}</span>
          </button>
        </div>

        <!-- 元信息与用量 -->
        <div v-if="detailChips.length" class="ccTaskMetrics tabularNums">
          <span v-for="(chip, index) in detailChips" :key="index" class="ccTaskMetricChip">{{ chip }}</span>
        </div>

        <!-- 通知摘要（与标题不同时显示） -->
        <p v-if="selectedTask.summary && selectedTask.summary !== selectedTask.title" class="ccTaskSummaryLine">
          {{ selectedTask.summary }}
        </p>

        <!-- 后台命令 -->
        <section v-if="selectedTask.command" class="ccTaskSection">
          <div class="ccTaskSectionHead">
            <span class="ccTaskSectionLabel">命令</span>
          </div>
          <div class="ccTaskTerminalBox">
            <div class="ccTaskCommandLine"><span class="ccTaskPrompt" aria-hidden="true">$</span>{{ selectedTask.command }}</div>
          </div>
        </section>

        <!-- 子代理委派指令（默认折叠，点开查看） -->
        <section v-if="selectedTask.prompt" class="ccTaskSection">
          <button
            type="button"
            class="ccTaskCollapseRow"
            :aria-expanded="promptOpen"
            @click="promptOpen = !promptOpen">
            <icon-chevron-right class="ccTaskCollapseChevron" :class="{ open: promptOpen }" :size="14" aria-hidden="true" />
            <span>委派指令</span>
          </button>
          <pre v-if="promptOpen" class="ccTaskPromptPre" tabindex="0">{{ selectedTask.prompt }}</pre>
        </section>

        <!-- 输出结果 -->
        <section v-if="displayResult" class="ccTaskSection">
          <div class="ccTaskSectionHead">
            <span class="ccTaskSectionLabel">{{ selectedTask.kind === "subagent" ? "返回结果" : "任务输出" }}</span>
            <span class="ccTaskSpacer" />
            <button
              v-if="canLoadFullResult"
              type="button"
              class="ccTaskHeadBtn"
              :disabled="loadingFull"
              @click="loadFullResult">
              <component :is="spinnerIcon" v-if="loadingFull" :size="12" />
              <span>{{ loadingFull ? "加载中…" : "加载完整输出" }}</span>
            </button>
            <button type="button" class="ccTaskHeadBtn" @click="copyText(displayResult)">
              <icon-check v-if="copied" :size="13" aria-hidden="true" />
              <icon-copy v-else :size="13" aria-hidden="true" />
              <span>{{ copied ? "已复制" : "复制" }}</span>
            </button>
          </div>
          <div v-if="selectedTask.kind === 'subagent'" class="ccTaskResultProse" tabindex="0">
            <component
              :is="messageMarkdown"
              v-if="messageMarkdown"
              :content="displayResult"
              :streaming="false"
              :directory="directory"
              :remoteImages="false" />
            <pre v-else class="ccTaskPlainPre">{{ displayResult }}</pre>
          </div>
          <pre v-else class="ccTaskTerminalPre" tabindex="0">{{ displayResult }}</pre>
          <p v-if="selectedTask.truncated && !fullResultText && ended" class="ccTaskHint">
            输出较长已截断；续接会话后可读取完整输出。
          </p>
        </section>

        <!-- 运行中尚无结果且无子代理记录时的状态说明 -->
        <p v-else-if="selectedTask.status === 'running' && !selectedTask.agentId" class="ccTaskHint">
          正在远端后台执行，完成后结果会直接更新在这里。
        </p>

        <!-- 远端输出文件路径 -->
        <div v-if="selectedTask.outputFile" class="ccTaskFileRow">
          <span class="ccTaskFileLabel">输出文件</span>
          <code class="ccTaskFilePath" :title="selectedTask.outputFile">{{ selectedTask.outputFile }}</code>
        </div>

        <!-- 子代理完整对话记录：尚无返回结果时直接展示，已有返回结果时折叠按需展开 -->
        <section v-if="selectedTask.kind === 'subagent' && selectedTask.agentId" class="ccTaskSection">
          <button
            v-if="displayResult"
            type="button"
            class="ccTaskCollapseRow"
            :aria-expanded="transcriptOpen"
            @click="transcriptOpen = !transcriptOpen">
            <icon-chevron-right class="ccTaskCollapseChevron" :class="{ open: transcriptOpen }" :size="14" aria-hidden="true" />
            <span>子代理执行过程</span>
          </button>
          <div v-if="!displayResult || transcriptOpen" class="ccTaskSubagentBox">
            <ccSubagent
              :key="selectedTask.agentId"
              :agentId="selectedTask.agentId"
              :store="store"
              :directory="directory" />
          </div>
        </section>
      </div>

      <template #footer>
        <actionButton v-if="!ended" variant="secondary" size="small" @click="openInTerminal">去终端</actionButton>
        <actionButton variant="ink" size="small" @click="closeDetail">关闭</actionButton>
      </template>
    </modalDialog>
  </div>
</template>

<script setup lang="ts">
// 输入框上方的固定子代理与后台任务状态条：
// 1. 始终固定在输入浮岛上方，不随中栏消息滚走，也不把 `<task-notification>` 正文塞进对话流；
// 2. 单项点击直接打开详情弹窗；多项点击向上展开紧凑清单，点选任一项打开详情弹窗（含子代理完整记录与按需全文加载）。
import { computed, onBeforeUnmount, reactive, ref, watch } from "vue";
import {
  IconCheck,
  IconChevronRight,
  IconChevronUp,
  IconCopy,
  IconTerminal2,
  IconUsersGroup,
  IconX,
} from "@tabler/icons-vue";
import { useHost } from "../host";
import { formatSeconds } from "../rows/toolMeta";
import type { CcTaskItem } from "./ccMessages";
import type { CcStore } from "./ccSession";
import ccSubagent from "./ccSubagent.vue";

const props = defineProps<{
  tasks: readonly CcTaskItem[];
  /** 终端页脚探测到的运行中后台任务 / 子代理片段（如 `1 shell`）。 */
  liveBackground: readonly string[];
  ended: boolean;
  store: CcStore;
  directory?: string;
}>();

const emit = defineEmits<{
  openTerminal: [];
}>();

const {
  remote,
  toast,
  components: { modalDialog, actionButton, spinnerIcon, messageMarkdown },
} = useHost();

const dockRef = ref<HTMLElement>();
const trayOpen = ref(false);
const selectedTaskKey = ref<string | null>(null);
const selectedTaskId = ref<string | undefined>(undefined);
const promptOpen = ref(false);
const transcriptOpen = ref(false);
const loadingFullKey = ref("");
const copied = ref(false);
let copiedTimer: ReturnType<typeof setTimeout> | undefined;
// 已按偏移取回的完整结果（仅本次会话内存中缓存，不落盘）
const fullResults = reactive<Record<string, string>>({});

/** 终端已结束时不再把未收到完成通知的旧任务标为运行中；运行中的排在前面，同类按最近更新倒序。 */
const displayTasks = computed<CcTaskItem[]>(() => {
  const mapped = props.tasks.map(item => (props.ended && item.status === "running" ? { ...item, status: "stopped" as const } : item));
  return mapped
    .map((item, order) => ({ item, order }))
    .sort((a, b) => {
      const aRun = a.item.status === "running" ? 1 : 0;
      const bRun = b.item.status === "running" ? 1 : 0;
      if (aRun !== bRun) return bRun - aRun;
      if (b.item.updatedAt !== a.item.updatedAt) return b.item.updatedAt - a.item.updatedAt;
      return b.order - a.order;
    })
    .map(entry => entry.item);
});

const runningTasks = computed(() => displayTasks.value.filter(item => item.status === "running"));

/** 终端页脚报告的运行中任务总数（如 `1 shell` + `2 local agents` → 3）。 */
const footerCount = computed(() => {
  if (props.ended) return 0;
  return props.liveBackground.reduce((sum, seg) => {
    const n = Number.parseInt(seg, 10);
    return sum + (Number.isFinite(n) && n > 0 ? n : 1);
  }, 0);
});

/** 页脚探测到比当前页已跟踪到的更多的运行中后台任务（例如启动记录已翻出本页）。 */
const unmatchedFooterText = computed(() => {
  if (props.ended || !props.liveBackground.length) return "";
  if (runningTasks.value.length >= footerCount.value) return "";
  return props.liveBackground.join(" · ");
});

const hasRunning = computed(() => runningTasks.value.length > 0 || Boolean(unmatchedFooterText.value));

const barTone = computed<"completed" | "failed" | "stopped">(() => {
  if (displayTasks.value.some(item => item.status === "failed")) return "failed";
  if (displayTasks.value.some(item => item.status === "completed")) return "completed";
  return "stopped";
});

const directOpenItem = computed<CcTaskItem | null>(() =>
  displayTasks.value.length === 1 && !unmatchedFooterText.value ? displayTasks.value[0]! : null,
);

const barSummary = computed(() => {
  const running = runningTasks.value;
  if (running.length) {
    const runningAgents = running.filter(item => item.kind === "subagent").length;
    const runningBg = running.length - runningAgents;
    const parts: string[] = [];
    if (runningAgents) parts.push(`${runningAgents} 个子代理`);
    if (runningBg) parts.push(`${runningBg} 个后台任务`);
    const base = `${parts.join("、")}运行中`;
    return displayTasks.value.length > running.length ? `${base} · 共 ${displayTasks.value.length} 项` : base;
  }
  if (unmatchedFooterText.value) {
    return displayTasks.value.length
      ? `后台运行中（${unmatchedFooterText.value}）· 共 ${displayTasks.value.length} 条记录`
      : `后台运行中 · ${unmatchedFooterText.value}`;
  }
  const agents = displayTasks.value.filter(item => item.kind === "subagent").length;
  const bg = displayTasks.value.length - agents;
  const parts: string[] = [];
  if (agents) parts.push(`子代理 ${agents}`);
  if (bg) parts.push(`后台任务 ${bg}`);
  return parts.join(" · ");
});

const barPreview = computed(() => {
  const lead = runningTasks.value[0] ?? displayTasks.value[0];
  return lead?.title ?? "";
});

const barAriaLabel = computed(() => [barSummary.value, barPreview.value].filter(Boolean).join("："));

const trayMetaText = computed(() => {
  const total = displayTasks.value.length;
  if (runningTasks.value.length) return `运行中 ${runningTasks.value.length} / 共 ${total}`;
  return `共 ${total} 项`;
});

const selectedTask = computed<CcTaskItem | null>(() => {
  if (!selectedTaskKey.value) return null;
  return (
    displayTasks.value.find(item => item.key === selectedTaskKey.value) ??
    (selectedTaskId.value ? displayTasks.value.find(item => item.taskId === selectedTaskId.value) : undefined) ??
    null
  );
});

const fullResultKey = computed(() => {
  const item = selectedTask.value;
  if (!item?.fullEntry) return "";
  return `${props.store.activeSessionId.value}:${item.fullEntry.offset}:${item.fullEntry.index}`;
});

const fullResultText = computed(() => (fullResultKey.value ? fullResults[fullResultKey.value] : undefined));
const loadingFull = computed(() => Boolean(fullResultKey.value && loadingFullKey.value === fullResultKey.value));
const displayResult = computed(() => fullResultText.value ?? selectedTask.value?.result ?? "");
const canLoadFullResult = computed(() =>
  Boolean(selectedTask.value?.truncated && !fullResultText.value && !props.ended && selectedTask.value?.fullEntry),
);

const detailChips = computed(() => {
  const item = selectedTask.value;
  if (!item) return [];
  const chips: string[] = [];
  if (item.subagentType) chips.push(item.subagentType);
  if (item.model) chips.push(item.model);
  if (item.usage?.tokens) chips.push(`${formatTokens(item.usage.tokens)} tokens`);
  if (item.usage?.toolUses) chips.push(`${item.usage.toolUses} 次工具`);
  if (item.usage?.durationMs) chips.push(formatSeconds(item.usage.durationMs));
  const id = item.agentId || item.taskId;
  if (id) chips.push(`#${id.slice(0, 8)}`);
  return chips;
});

function formatTokens(value: number): string {
  return value >= 1000 ? `${(value / 1000).toFixed(value >= 100_000 ? 0 : 1)}k` : String(value);
}

function statusLabel(item: CcTaskItem): string {
  if (item.status === "running") return "运行中";
  if (item.status === "completed") return "已完成";
  if (item.status === "failed") return "失败";
  return props.ended ? "已结束" : "已停止";
}

function rowMeta(item: CcTaskItem): string {
  if (item.status === "running") return "运行中";
  const parts: string[] = [];
  if (item.usage?.toolUses) parts.push(`${item.usage.toolUses} 步`);
  if (item.usage?.durationMs) parts.push(formatSeconds(item.usage.durationMs));
  if (parts.length) return item.status === "failed" ? `失败 · ${parts.join(" · ")}` : parts.join(" · ");
  return statusLabel(item);
}

function onBarClick() {
  if (directOpenItem.value) {
    openDetail(directOpenItem.value);
    return;
  }
  if (!displayTasks.value.length && unmatchedFooterText.value) {
    onOpenTerminal();
    return;
  }
  trayOpen.value = !trayOpen.value;
}

function selectTask(item: CcTaskItem) {
  selectedTaskKey.value = item.key;
  selectedTaskId.value = item.taskId;
  promptOpen.value = false;
  transcriptOpen.value = false;
  copied.value = false;
}

function openDetail(item: CcTaskItem) {
  trayOpen.value = false;
  selectTask(item);
}

function closeDetail() {
  selectedTaskKey.value = null;
  selectedTaskId.value = undefined;
}

function onModalToggle(open: boolean) {
  if (!open) closeDetail();
}

function onOpenTerminal() {
  trayOpen.value = false;
  emit("openTerminal");
}

function openInTerminal() {
  closeDetail();
  emit("openTerminal");
}

async function loadFullResult() {
  const item = selectedTask.value;
  const key = fullResultKey.value;
  if (!item?.fullEntry || !key || loadingFullKey.value === key) return;
  loadingFullKey.value = key;
  try {
    const entry = await props.store.loadConversationItem(item.fullEntry.offset, item.fullEntry.index);
    if (!entry) {
      toast.warning("终端已结束，无法读取完整输出");
      return;
    }
    if (entry.kind === "taskNotification" && entry.result) fullResults[key] = entry.result;
    else if (entry.kind === "toolResult" && entry.text) fullResults[key] = entry.text;
    else toast.info("当前已是完整内容");
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "读取完整输出失败");
  } finally {
    if (loadingFullKey.value === key) loadingFullKey.value = "";
  }
}

async function copyText(content: string) {
  if (!content) return;
  try {
    if (remote.writeClipboard) await remote.writeClipboard(content);
    else await navigator.clipboard.writeText(content);
    copied.value = true;
    clearTimeout(copiedTimer);
    copiedTimer = setTimeout(() => { copied.value = false; }, 1600);
  } catch {
    toast.error("复制失败");
  }
}

// 列表浮层打开时，点外部或按 Esc 收起
function onOutsidePointerDown(event: PointerEvent) {
  const target = event.target as HTMLElement | null;
  if (!target || dockRef.value?.contains(target)) return;
  trayOpen.value = false;
}

function onKeydown(event: KeyboardEvent) {
  if (event.key !== "Escape" || !trayOpen.value || selectedTask.value) return;
  event.stopPropagation();
  trayOpen.value = false;
}

watch(trayOpen, open => {
  if (typeof window === "undefined") return;
  if (open) {
    window.addEventListener("pointerdown", onOutsidePointerDown, true);
    window.addEventListener("keydown", onKeydown, true);
  } else {
    window.removeEventListener("pointerdown", onOutsidePointerDown, true);
    window.removeEventListener("keydown", onKeydown, true);
  }
});

// 切换会话时收起浮层与弹窗，清空全文缓存
watch(() => props.store.activeSessionId.value, () => {
  trayOpen.value = false;
  closeDetail();
  for (const key of Object.keys(fullResults)) delete fullResults[key];
});

onBeforeUnmount(() => {
  clearTimeout(copiedTimer);
  if (typeof window !== "undefined") {
    window.removeEventListener("pointerdown", onOutsidePointerDown, true);
    window.removeEventListener("keydown", onKeydown, true);
  }
});
</script>

<style lang="scss" scoped>
.ccTaskDock {
  position: relative;
  z-index: 4;
  flex-shrink: 0;
  width: calc(100% - 48px);
  max-width: 660px;
  margin: var(--uiSpace6) auto 0;
}

.ccTaskBar {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;
  min-height: 34px;
  padding: 0 var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font: inherit;
  text-align: left;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover,
  &.isOpen {
    background: var(--uiFillDefault);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}

.ccTaskSummary {
  flex-shrink: 0;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontLabel);
  font-weight: 500;
  line-height: var(--uiLineLabel);
  white-space: nowrap;
}

.ccTaskPreview {
  flex: 1 1 0;
  min-width: 0;
  overflow: hidden;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  text-overflow: ellipsis;
  white-space: nowrap;

  &::before {
    content: "·";
    margin-right: var(--uiSpace6);
    color: var(--uiTextTertiary);
  }
}

.ccTaskBarChevron {
  flex-shrink: 0;
  margin-left: auto;
  color: var(--uiTextTertiary);
  transition: transform var(--uiDurationFast) var(--uiEaseStandard);

  &.rotated {
    transform: rotate(180deg);
  }
}

// 向上浮出的任务清单（Float 层级：背景 bgElevated + uiShadowFloat，无描边）
.ccTaskTray {
  position: absolute;
  right: 0;
  bottom: calc(100% + var(--uiSpace6));
  left: 0;
  display: flex;
  flex-direction: column;
  padding: var(--uiSpace8);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowFloat);
}

.ccTaskTrayHead {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  padding: 2px var(--uiSpace6) var(--uiSpace6);
}

.ccTaskTrayTitle {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  font-weight: 600;
  line-height: var(--uiLineBodySm);
}

.ccTaskTrayMeta {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
}

.ccTaskTrayList {
  display: flex;
  flex-direction: column;
  gap: 2px;
  max-height: min(40vh, 260px);
  overflow-y: auto;
  overscroll-behavior: contain;
}

.ccTaskRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;
  min-height: 32px;
  padding: 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  text-align: left;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillSubtle);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}

.ccTaskKindIcon {
  flex-shrink: 0;
  color: var(--uiTextTertiary);
}

.ccTaskTag {
  flex-shrink: 0;
  padding: 1px var(--uiSpace6);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  white-space: nowrap;
}

.ccTaskRowTitle {
  flex: 1 1 0;
  min-width: 0;
  overflow: hidden;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ccTaskRowMeta {
  flex-shrink: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  white-space: nowrap;
}

.ccTaskChevron {
  flex-shrink: 0;
  color: var(--uiTextTertiary);
}

// 状态指示：运行中用品牌色 6px 光点，已完成/失败/已停止用语义圆点
.ccTaskPulse {
  display: inline-grid;
  flex-shrink: 0;
  place-items: center;
  width: 12px;
  height: 12px;

  &.compact {
    width: 10px;
    height: 10px;
  }

  &::before {
    content: "";
    width: 6px;
    height: 6px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrand);
    animation: ccTaskPulse var(--uiDurationPulse) var(--uiEaseInOut) infinite;
  }
}

.ccTaskDot {
  flex-shrink: 0;
  width: 7px;
  height: 7px;
  margin-inline: 2px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiTextTertiary);

  &.compact {
    width: 6px;
    height: 6px;
    margin-inline: 1px;
  }

  &[data-status="completed"] { background: var(--uiSuccessIcon); }
  &[data-status="failed"] { background: var(--uiDangerIcon); }
  &[data-status="stopped"] { background: var(--uiTextTertiary); }
}

.ccTaskSpacer {
  flex: 1;
}

.ccTaskHeadBtn,
.ccTaskIconBtn {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  gap: var(--uiSpace4);
  height: 24px;
  padding: 0 var(--uiSpace6);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;
  transition:
    background-color var(--uiDurationFast) var(--uiEaseStandard),
    color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(:disabled) {
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }

  &:disabled {
    opacity: 0.5;
    cursor: default;
  }
}

.ccTaskIconBtn {
  width: 24px;
  justify-content: center;
  padding: 0;
}

// 弹窗内容
.ccTaskModalTitle {
  flex: 1 1 0;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ccTaskStatusTag {
  flex-shrink: 0;
  padding: 1px var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  font-weight: 500;
  line-height: var(--uiLineCaption);

  &[data-status="running"] {
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
  }

  &[data-status="completed"] {
    background: var(--uiSuccessTint);
    color: var(--uiSuccessText);
  }

  &[data-status="failed"] {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
  }
}

.ccTaskModalBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  max-height: min(68vh, 620px);
  overflow-y: auto;
  overscroll-behavior: contain;
}

.ccTaskSwitcher {
  display: flex;
  flex-wrap: nowrap;
  gap: var(--uiSpace4);
  overflow-x: auto;
  padding-bottom: 2px;
}

.ccTaskSwitchPill {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  gap: var(--uiSpace6);
  max-width: 220px;
  height: 28px;
  padding: 0 var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontLabel);
  cursor: pointer;
  transition:
    background-color var(--uiDurationFast) var(--uiEaseStandard),
    color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }

  &.isActive {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
    font-weight: 500;
  }
}

.ccTaskSwitchName {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ccTaskMetrics {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace6);
}

.ccTaskMetricChip {
  padding: 2px var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
}

.ccTaskSummaryLine {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  overflow-wrap: anywhere;
}

.ccTaskSection {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  min-width: 0;
}

.ccTaskSectionHead {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
}

.ccTaskSectionLabel {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 500;
  line-height: var(--uiLineLabel);
}

.ccTaskTerminalBox {
  border-radius: var(--uiRadiusMd);
  background: var(--uiTerminalBg);
  padding: var(--uiSpace10) var(--uiSpace12);
}

.ccTaskCommandLine {
  color: var(--uiTextPrimary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontMonoSize);
  line-height: var(--uiLineMono);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.ccTaskPrompt {
  margin-right: var(--uiSpace8);
  color: var(--uiTextTertiary);
  user-select: none;
}

.ccTaskCollapseRow {
  display: inline-flex;
  align-items: center;
  align-self: flex-start;
  gap: var(--uiSpace4);
  height: 28px;
  padding: 0 var(--uiSpace8) 0 var(--uiSpace4);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontLabel);
  font-weight: 500;
  cursor: pointer;

  &:hover {
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }
}

.ccTaskCollapseChevron {
  flex-shrink: 0;
  color: var(--uiTextTertiary);
  transition: transform var(--uiDurationFast) var(--uiEaseStandard);

  &.open {
    transform: rotate(90deg);
  }
}

.ccTaskPromptPre,
.ccTaskPlainPre {
  margin: 0;
  max-height: 220px;
  overflow: auto;
  overscroll-behavior: contain;
  padding: var(--uiSpace10) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  white-space: pre-wrap;
  overflow-wrap: anywhere;

  &:focus-visible {
    outline: none;
    background: var(--uiFillDefault);
  }
}

.ccTaskResultProse {
  max-height: min(44vh, 380px);
  overflow: auto;
  overscroll-behavior: contain;
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  overflow-wrap: anywhere;

  &:focus-visible {
    outline: none;
    background: var(--uiFillDefault);
  }
}

.ccTaskTerminalPre {
  margin: 0;
  max-height: min(44vh, 380px);
  overflow: auto;
  overscroll-behavior: contain;
  padding: var(--uiSpace10) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiTerminalBg);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontMonoSize);
  line-height: var(--uiLineMono);
  font-variant-numeric: tabular-nums slashed-zero;
  white-space: pre-wrap;
  overflow-wrap: anywhere;

  &:focus-visible {
    outline: none;
    background: var(--uiFillDefault);
  }
}

.ccTaskHint {
  margin: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.ccTaskFileRow {
  display: flex;
  align-items: baseline;
  gap: var(--uiSpace8);
  min-width: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}

.ccTaskFileLabel {
  flex-shrink: 0;
}

.ccTaskFilePath {
  min-width: 0;
  overflow: hidden;
  font-family: var(--uiFontMono);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ccTaskSubagentBox {
  max-height: min(46vh, 420px);
  overflow: auto;
  overscroll-behavior: contain;
  padding-right: var(--uiSpace4);
}

@keyframes ccTaskPulse {
  0%, 100% { transform: scale(1); opacity: 0.92; }
  50% { transform: scale(1.16); opacity: 1; }
}

@media (prefers-reduced-motion: reduce) {
  .ccTaskPulse::before { animation: none; }
  .ccTaskBar,
  .ccTaskBarChevron,
  .ccTaskRow,
  .ccTaskCollapseChevron,
  .ccTaskSwitchPill,
  .ccTaskHeadBtn,
  .ccTaskIconBtn { transition: none; }
}
</style>
