<template>
  <div ref="dockRef" class="ccTaskDock" :class="{ isWide: Boolean(composerExpanded) }" role="region" aria-label="子代理与后台任务">
    <!-- 展开的任务清单浮层：点击底部摘要条或「全部」时向上浮出，按上方剩余空间自适应高度与位置，点击任一项打开详情弹窗 -->
    <div v-if="trayOpen" class="ccTaskTray" :style="trayStyle" role="region" aria-label="子代理与后台任务列表">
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
          <span class="ccTaskTag">{{ taskBadge(item) }}</span>
          <span class="ccTaskRowTitle" :title="item.summary || item.title">{{ item.title }}</span>
          <span class="ccTaskRowMeta tabularNums" :title="rowMeta(item)">{{ rowMeta(item) }}</span>
          <icon-chevron-right class="ccTaskChevron" :size="14" aria-hidden="true" />
        </button>
      </div>
    </div>

    <!-- 运行中实时状态槽（对齐 agy CLI 底部子代理面板）：有活跃项且未手动收起时直接就地呈现每一项的实时动作与耗时 -->
    <div v-if="showInlineLive" class="ccTaskLiveCard" :style="liveCardStyle" role="list" aria-label="运行中的子代理与后台任务">
      <div v-if="showInlineHeader" class="ccTaskLiveHead">
        <span class="ccTaskLiveHeadTitle tabularNums">{{ barSummary }}</span>
        <span class="ccTaskSpacer" />
        <button
          v-if="hasHiddenItems"
          type="button"
          class="ccTaskHeadBtn tabularNums"
          @click="trayOpen = true">
          全部 {{ displayTasks.length }}
        </button>
        <button
          type="button"
          class="ccTaskIconBtn"
          aria-label="折叠为单行"
          title="折叠为单行"
          @click="liveCollapsed = true">
          <icon-chevron-down :size="14" aria-hidden="true" />
        </button>
      </div>

      <button
        v-for="item in inlineActiveTasks"
        :key="item.key"
        type="button"
        class="ccTaskLiveRow"
        role="listitem"
        @click="openDetail(item)">
        <span v-if="item.status === 'running'" class="ccTaskPulse" aria-hidden="true" />
        <span v-else class="ccTaskDot" :data-status="item.status" aria-hidden="true" />
        <span class="ccTaskTag live">{{ taskBadge(item) }}</span>
        <span class="ccTaskLiveTitle" :title="item.summary || item.title">{{ item.title }}</span>
        <span class="ccTaskLiveMeta tabularNums">
          <span v-if="item.activity" class="ccTaskLiveActivity" :title="item.activity">{{ item.activity }}</span>
          <span v-if="item.activity && item.elapsed" class="ccTaskLiveSep" aria-hidden="true">·</span>
          <span v-if="item.elapsed" class="ccTaskLiveElapsed">{{ item.elapsed }}</span>
          <span v-if="!item.activity && !item.elapsed" class="ccTaskLiveElapsed">{{ statusLabel(item) }}</span>
        </span>
        <icon-chevron-right class="ccTaskChevron" :size="13" aria-hidden="true" />
      </button>

      <button
        v-if="overflowActiveCount > 0"
        type="button"
        class="ccTaskLiveMore"
        @click="trayOpen = true">
        <span>还有 {{ overflowActiveCount }} 项运行中</span>
        <icon-chevron-right class="ccTaskChevron" :size="13" aria-hidden="true" />
      </button>

      <button
        v-else-if="unmatchedFooterText"
        type="button"
        class="ccTaskLiveMore"
        @click="onOpenTerminal">
        <span>{{ unmatchedFooterText }}（较早启动，点击前往终端）</span>
        <icon-chevron-right class="ccTaskChevron" :size="13" aria-hidden="true" />
      </button>
    </div>

    <!-- 紧凑单行摘要条：全部完成、已手动折叠或清单浮层展开时显示 -->
    <button
      v-else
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

    <!-- 详情弹窗：点击单条任务或子代理后打开，支持在弹窗内切换任务、加载完整输出与实时追踪子代理记录 -->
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
            :title="item.activity ? `${item.title} · ${item.activity}${item.elapsed ? ` (${item.elapsed})` : ''}` : item.summary || item.title"
            @click="selectTask(item)">
            <span v-if="item.status === 'running'" class="ccTaskPulse compact" aria-hidden="true" />
            <span v-else class="ccTaskDot compact" :data-status="item.status" aria-hidden="true" />
            <span class="ccTaskSwitchName">{{ item.title }}</span>
          </button>
        </div>

        <!-- 实时活动条（子代理运行 / 等待中且屏幕状态槽有实时动作或耗时） -->
        <div
          v-if="(selectedTask.status === 'running' || selectedTask.status === 'waiting') && (selectedTask.activity || selectedTask.elapsed)"
          class="ccTaskLiveBanner tabularNums"
          role="status">
          <span v-if="selectedTask.status === 'running'" class="ccTaskPulse compact" aria-hidden="true" />
          <span v-else class="ccTaskDot compact" data-status="waiting" aria-hidden="true" />
          <span class="ccTaskLiveBannerText">{{ selectedTask.activity || statusLabel(selectedTask) }}</span>
          <span class="ccTaskSpacer" />
          <span v-if="selectedTask.elapsed" class="ccTaskLiveBannerTime">已运行 {{ selectedTask.elapsed }}</span>
        </div>

        <!-- 元信息与用量 -->
        <div v-if="detailChips.length" class="ccTaskMetrics tabularNums">
          <span v-for="(chip, index) in detailChips" :key="index" class="ccTaskMetricChip" :title="chip.title">{{ chip.label }}</span>
        </div>

        <!-- 通知摘要（与标题不同且与返回结果首行不完全重复时显示） -->
        <p v-if="selectedTask.summary && selectedTask.summary !== selectedTask.title && !displayResult.startsWith(selectedTask.summary)" class="ccTaskSummaryLine">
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
              :remoteImages="false"
              :localFiles="false" />
            <pre v-else class="ccTaskPlainPre">{{ displayResult }}</pre>
          </div>
          <pre v-else class="ccTaskTerminalPre" tabindex="0">{{ displayResult }}</pre>
          <p v-if="selectedTask.truncated && !fullResultText && ended" class="ccTaskHint">
            输出较长已截断；续接会话后可读取完整输出。
          </p>
        </section>

        <!-- 运行中尚无结果且无子代理记录时的状态说明 -->
        <p v-else-if="(selectedTask.status === 'running' || selectedTask.status === 'waiting') && !selectedTask.agentId" class="ccTaskHint">
          {{ selectedTask.liveOnly ? "该任务较早启动，尚未载入本页启动记录；向上载入更早的消息或前往终端可查看完整上下文。" : "正在远端后台执行，完成后结果会直接更新在这里。" }}
        </p>

        <!-- 远端输出文件路径 -->
        <div v-if="selectedTask.outputFile" class="ccTaskFileRow">
          <span class="ccTaskFileLabel">输出文件</span>
          <code class="ccTaskFilePath" :title="selectedTask.outputFile">{{ selectedTask.outputFile }}</code>
        </div>

        <!-- 子代理完整对话记录：尚无返回结果时直接展示，已有返回结果时折叠按需展开；运行中自动同步最新步骤 -->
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
              :directory="directory"
              :running="selectedTask.status === 'running' || selectedTask.status === 'waiting'" />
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
// 输入框上方的固定子代理与后台任务状态槽：
// 1. 有运行中 / 等待中的子代理或后台任务时，就地展示简洁的实时状态槽（类型、角色、当前动作与耗时，对齐 agy CLI），点击任一项直达详情弹窗；
// 2. 全部结束或手动折叠时收敛为紧凑单行摘要条，不挤占阅读区；点击展开清单浮层或详情弹窗（含子代理实时同步的完整执行过程与按需全文加载）。
import { computed, nextTick, onBeforeUnmount, reactive, ref, watch } from "vue";
import {
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconChevronUp,
  IconCopy,
  IconTerminal2,
  IconUsersGroup,
  IconX,
} from "@tabler/icons-vue";
import type { HarnessConvLiveTask } from "@coda/contracts/harnessRemote";
import { useHost } from "../host";
import { formatSeconds } from "../rows/toolMeta";
import { mergeLiveTasks, type CcTaskItem } from "./ccMessages";
import { computeTaskDockLayout } from "./ccTaskLayout";
import { modelLabel, sessionAdapter, type CcStore } from "./ccSession";
import ccSubagent from "./ccSubagent.vue";

const props = defineProps<{
  tasks: readonly CcTaskItem[];
  /** 终端屏幕状态槽里实时解析出的子代理 / 后台任务（`agy` 的当前动作与耗时）。 */
  liveTasks: readonly HarnessConvLiveTask[];
  /** 终端页脚探测到的运行中后台任务 / 子代理片段（如 `1 shell`、`2 subagent(s)`）。 */
  liveBackground: readonly string[];
  ended: boolean;
  store: CcStore;
  directory?: string;
  /** 下方输入浮岛是否处于展开态（同步宽度对齐，收起 440px / 展开 660px）。 */
  composerExpanded?: boolean;
}>();

const emit = defineEmits<{
  openTerminal: [];
}>();

const {
  remote,
  toast,
  components: { modalDialog, actionButton, spinnerIcon, messageMarkdown },
} = useHost();

const inlineActiveMax = 3;
const dockRef = ref<HTMLElement>();
const trayOpen = ref(false);
const liveCollapsed = ref(false);
const autoCompact = ref(false);
const liveMaxHeight = ref<number | null>(null);
const trayStyle = ref<Record<string, string>>({});
let layoutObserver: ResizeObserver | undefined;
const selectedTaskKey = ref<string | null>(null);
const selectedTaskId = ref<string | undefined>(undefined);
const selectedTaskTitle = ref<string | undefined>(undefined);
const selectedTaskKind = ref<CcTaskItem["kind"] | undefined>(undefined);
const promptOpen = ref(false);
const transcriptOpen = ref(false);
const loadingFullKey = ref("");
const copied = ref(false);
let copiedTimer: ReturnType<typeof setTimeout> | undefined;
// 已按偏移取回的完整结果（仅本次会话内存中缓存，不落盘）
const fullResults = reactive<Record<string, string>>({});

const adapter = computed(() => sessionAdapter(props.store.activeSession.value));
const displayTasks = computed<CcTaskItem[]>(() => mergeLiveTasks(props.tasks, props.liveTasks, props.ended));
const activeTasks = computed(() => displayTasks.value.filter(item => item.status === "running" || item.status === "waiting"));
const runningTasks = computed(() => displayTasks.value.filter(item => item.status === "running"));

// 活跃任务全部结束后自动清除手动折叠状态，下次启动新子代理时直接就地展示
watch(() => activeTasks.value.length, count => {
  if (count === 0) liveCollapsed.value = false;
});

/** 终端页脚报告的运行中任务总数（如 `1 shell` + `2 local agents` → 3、`2 subagent(s)` → 2）。 */
const footerCount = computed(() => {
  if (props.ended) return 0;
  return props.liveBackground.reduce((sum, seg) => {
    const n = Number.parseInt(seg, 10);
    return sum + (Number.isFinite(n) && n > 0 ? n : 1);
  }, 0);
});

/** 页脚探测到比当前已跟踪到的更多的运行中后台任务（例如启动记录已翻出本页且未显示在屏幕槽里）。 */
const unmatchedFooterText = computed(() => {
  if (props.ended || !props.liveBackground.length) return "";
  if (activeTasks.value.length >= footerCount.value) return "";
  return props.liveBackground.join(" · ");
});

const hasRunning = computed(() => runningTasks.value.length > 0 || Boolean(unmatchedFooterText.value));
const showInlineLive = computed(() => !trayOpen.value && !liveCollapsed.value && !autoCompact.value && activeTasks.value.length > 0);
const liveCardStyle = computed<Record<string, string> | undefined>(() =>
  liveMaxHeight.value !== null ? { maxHeight: `${liveMaxHeight.value}px` } : undefined,
);
const inlineActiveTasks = computed(() => activeTasks.value.slice(0, inlineActiveMax));
const overflowActiveCount = computed(() => Math.max(0, activeTasks.value.length - inlineActiveMax));
const hasHiddenItems = computed(() => displayTasks.value.length > inlineActiveTasks.value.length);
const showInlineHeader = computed(() => activeTasks.value.length > 1 || hasHiddenItems.value || Boolean(unmatchedFooterText.value));

const barTone = computed<"waiting" | "completed" | "failed" | "stopped">(() => {
  if (displayTasks.value.some(item => item.status === "waiting")) return "waiting";
  if (displayTasks.value.some(item => item.status === "failed")) return "failed";
  if (displayTasks.value.some(item => item.status === "completed")) return "completed";
  return "stopped";
});

const directOpenItem = computed<CcTaskItem | null>(() =>
  displayTasks.value.length === 1 && !unmatchedFooterText.value && !liveCollapsed.value ? displayTasks.value[0]! : null,
);

const barSummary = computed(() => {
  const active = activeTasks.value;
  if (active.length) {
    const activeAgents = active.filter(item => item.kind === "subagent").length;
    const activeBg = active.length - activeAgents;
    const parts: string[] = [];
    if (activeAgents) parts.push(`${activeAgents} 个子代理`);
    if (activeBg) parts.push(`${activeBg} 个后台任务`);
    const verb = runningTasks.value.length ? "运行中" : "等待中";
    const base = `${parts.join("、")}${verb}`;
    return displayTasks.value.length > active.length ? `${base} · 共 ${displayTasks.value.length} 项` : base;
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
  const lead = activeTasks.value[0] ?? displayTasks.value[0];
  if (!lead) return "";
  if (lead.status === "running" && lead.activity) {
    return `${lead.title} · ${lead.activity}${lead.elapsed ? ` (${lead.elapsed})` : ""}`;
  }
  return lead.title;
});

const barAriaLabel = computed(() => [barSummary.value, barPreview.value].filter(Boolean).join("："));

const trayMetaText = computed(() => {
  const total = displayTasks.value.length;
  if (activeTasks.value.length) return `活跃 ${activeTasks.value.length} / 共 ${total}`;
  return `共 ${total} 项`;
});

const selectedTask = computed<CcTaskItem | null>(() => {
  if (!selectedTaskKey.value) return null;
  return (
    displayTasks.value.find(item => item.key === selectedTaskKey.value) ??
    (selectedTaskId.value ? displayTasks.value.find(item => item.taskId === selectedTaskId.value || item.agentId === selectedTaskId.value) : undefined) ??
    (selectedTaskTitle.value ? displayTasks.value.find(item => item.title === selectedTaskTitle.value && item.kind === selectedTaskKind.value) : undefined) ??
    null
  );
});

const selectedSubagentState = computed(() => {
  const id = selectedTask.value?.agentId;
  return id ? props.store.subagentOf(id) : undefined;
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

const detailChips = computed<Array<{ label: string; title?: string }>>(() => {
  const item = selectedTask.value;
  if (!item) return [];
  const chips: Array<{ label: string; title?: string }> = [];
  const sub = selectedSubagentState.value;
  if (item.subagentType) chips.push({ label: item.subagentType });
  const rawModel = item.model || sub?.meta?.model;
  if (rawModel) {
    const label = modelLabel(rawModel, adapter.value) || rawModel;
    chips.push({ label, title: rawModel });
  }
  if (sub?.meta?.effort) chips.push({ label: sub.meta.effort });
  if (item.workspace) {
    const shortWs = item.workspace.includes("/") ? item.workspace.split("/").filter(Boolean).at(-1) ?? item.workspace : item.workspace;
    chips.push({ label: `工作区 ${shortWs}`, title: item.workspace });
  }
  const tokens = item.usage?.tokens ?? sub?.meta?.contextTokens;
  if (tokens) chips.push({ label: `${formatTokens(tokens)} tokens` });
  const subTools = sub?.entries.filter(entry => entry.kind === "toolUse").length ?? 0;
  const toolUses = item.usage?.toolUses ?? (subTools > 0 ? subTools : undefined);
  if (toolUses) chips.push({ label: `${toolUses} 次工具` });
  if (item.usage?.durationMs) chips.push({ label: formatSeconds(item.usage.durationMs) });
  else if (item.elapsed) chips.push({ label: item.elapsed });
  if ((item.replies ?? 0) > 1) chips.push({ label: `${item.replies} 次回复` });
  const id = item.agentId || item.taskId;
  if (id) chips.push({ label: `#${id.slice(0, 8)}`, title: id });
  return chips;
});

function taskBadge(item: CcTaskItem): string {
  if (item.kind === "subagent") return item.subagentType || "子代理";
  return "后台";
}

function formatTokens(value: number): string {
  return value >= 1000 ? `${(value / 1000).toFixed(value >= 100_000 ? 0 : 1)}k` : String(value);
}

function statusLabel(item: CcTaskItem): string {
  if (item.status === "running") return "运行中";
  if (item.status === "waiting") return "等待中";
  if (item.status === "completed") return "已完成";
  if (item.status === "failed") return "失败";
  return props.ended ? "已结束" : "已停止";
}

function rowMeta(item: CcTaskItem): string {
  if (item.status === "running" || item.status === "waiting") {
    const liveParts = [item.activity, item.elapsed].filter(Boolean);
    return liveParts.length ? liveParts.join(" · ") : statusLabel(item);
  }
  const parts: string[] = [];
  if (item.usage?.toolUses) parts.push(`${item.usage.toolUses} 步`);
  if (item.usage?.durationMs) parts.push(formatSeconds(item.usage.durationMs));
  if (parts.length) return item.status === "failed" ? `失败 · ${parts.join(" · ")}` : parts.join(" · ");
  return statusLabel(item);
}

function onBarClick() {
  if (liveCollapsed.value && !autoCompact.value && activeTasks.value.length > 0 && !trayOpen.value) {
    liveCollapsed.value = false;
    return;
  }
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
  selectedTaskId.value = item.agentId || item.taskId;
  selectedTaskTitle.value = item.title;
  selectedTaskKind.value = item.kind;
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
  selectedTaskTitle.value = undefined;
  selectedTaskKind.value = undefined;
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

function updateDockLayout() {
  const dock = dockRef.value;
  const container = dock?.parentElement;
  if (!dock || !container) return;
  const containerRect = container.getBoundingClientRect();
  if (containerRect.height <= 0) return;
  const dockRect = dock.getBoundingClientRect();
  const layout = computeTaskDockLayout({
    containerTop: containerRect.top,
    containerBottom: containerRect.bottom,
    containerHeight: containerRect.height,
    dockTop: dockRect.top,
    dockBottom: dockRect.bottom,
    hasActiveTasks: activeTasks.value.length > 0,
    trayOpen: trayOpen.value,
    liveCollapsed: liveCollapsed.value,
    wasAutoCompact: autoCompact.value,
  });
  autoCompact.value = layout.autoCompact;
  liveMaxHeight.value = layout.liveMaxHeight;
  if (trayOpen.value) {
    trayStyle.value = {
      bottom: layout.trayBottom,
      maxHeight: `${layout.trayMaxHeight}px`,
    };
  }
}

watch(
  dockRef,
  (dock, _prev, onCleanup) => {
    layoutObserver?.disconnect();
    if (!dock) return;
    const container = dock.parentElement;
    const observedHeights = new WeakMap<Element, number>();
    if (typeof ResizeObserver !== "undefined") {
      layoutObserver = new ResizeObserver(entries => {
        // 任务栏布局只依赖纵向高度，过滤纯水平缩放触发的 ResizeObserver，避免逐帧 getBoundingClientRect 回流。
        let heightChanged = false;
        for (const entry of entries) {
          const nextHeight = entry.borderBoxSize?.[0]?.blockSize ?? entry.contentRect.height;
          const prevHeight = observedHeights.get(entry.target);
          observedHeights.set(entry.target, nextHeight);
          if (prevHeight === undefined || Math.abs(nextHeight - prevHeight) >= 0.5) {
            heightChanged = true;
          }
        }
        if (heightChanged) updateDockLayout();
      });
      layoutObserver.observe(dock);
      if (container) {
        layoutObserver.observe(container);
        const scrollEl = container.querySelector<HTMLElement>(":scope > .ccScroll");
        const progressEl = container.querySelector<HTMLElement>(":scope > .harnessProgressDock");
        const composerEl = container.querySelector<HTMLElement>(":scope > .ccComposer");
        if (scrollEl) layoutObserver.observe(scrollEl);
        if (progressEl) layoutObserver.observe(progressEl);
        if (composerEl) layoutObserver.observe(composerEl);
      }
    }
    if (typeof window !== "undefined") {
      window.addEventListener("resize", updateDockLayout);
    }
    updateDockLayout();
    onCleanup(() => {
      layoutObserver?.disconnect();
      if (typeof window !== "undefined") {
        window.removeEventListener("resize", updateDockLayout);
      }
    });
  },
  { immediate: true },
);

watch(
  () => [props.composerExpanded, activeTasks.value.length, liveCollapsed.value] as const,
  () => {
    void nextTick(updateDockLayout);
  },
);

watch(trayOpen, open => {
  if (open) {
    updateDockLayout();
    void nextTick(updateDockLayout);
  }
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
  liveCollapsed.value = false;
  autoCompact.value = false;
  closeDetail();
  for (const key of Object.keys(fullResults)) delete fullResults[key];
});

onBeforeUnmount(() => {
  clearTimeout(copiedTimer);
  layoutObserver?.disconnect();
  if (typeof window !== "undefined") {
    window.removeEventListener("resize", updateDockLayout);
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
  box-sizing: border-box;
  width: calc(100% - 48px);
  max-width: 440px;
  margin: var(--uiSpace6) auto 0;
  transition: max-width 220ms cubic-bezier(0.22, 1, 0.36, 1);

  &.isWide {
    max-width: 660px;
    transition: max-width 250ms cubic-bezier(0.22, 1, 0.36, 1);
  }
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
  -webkit-user-select: none;
  user-select: none;

  &:hover,
  &.isOpen {
    background: var(--uiFillDefault);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}

// 运行中实时状态槽（零描边零阴影，以 fillSubtle 与 bgSurface 中栏底板拉开一层明度）
.ccTaskLiveCard {
  display: flex;
  flex-direction: column;
  gap: 2px;
  box-sizing: border-box;
  overflow-y: auto;
  overscroll-behavior: contain;
  padding: var(--uiSpace4) var(--uiSpace6);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  -webkit-user-select: none;
  user-select: none;
}

.ccTaskLiveHead {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  min-height: 24px;
  padding: 0 var(--uiSpace4) 0 var(--uiSpace6);
}

.ccTaskLiveHeadTitle {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  font-weight: 500;
  line-height: var(--uiLineCaption);
}

.ccTaskLiveRow,
.ccTaskLiveMore {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;
  min-height: 30px;
  padding: 0 var(--uiSpace6);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  text-align: left;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillDefault);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}

.ccTaskLiveMore {
  justify-content: space-between;
  min-height: 26px;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
}

.ccTaskLiveTitle {
  flex: 1 1 0;
  min-width: 0;
  overflow: hidden;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  font-weight: 500;
  line-height: var(--uiLineBodySm);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ccTaskLiveMeta {
  display: inline-flex;
  flex: 0 1 auto;
  align-items: center;
  gap: var(--uiSpace4);
  min-width: 0;
  max-width: 44%;
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
}

.ccTaskLiveActivity {
  min-width: 0;
  overflow: hidden;
  color: var(--uiTextSecondary);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ccTaskLiveSep {
  flex-shrink: 0;
  color: var(--uiTextTertiary);
}

.ccTaskLiveElapsed {
  flex-shrink: 0;
  color: var(--uiTextTertiary);
  white-space: nowrap;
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
  box-sizing: border-box;
  max-height: min(46cqh, 316px);
  overflow: hidden;
  padding: var(--uiSpace8);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowFloat);
}

.ccTaskTrayHead {
  display: flex;
  flex-shrink: 0;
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
  flex: 1 1 auto;
  min-height: 0;
  flex-direction: column;
  gap: 2px;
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

  &.live {
    background: var(--uiFillDefault);
  }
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
  max-width: 42%;
  overflow: hidden;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  text-overflow: ellipsis;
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

  &[data-status="waiting"] { background: var(--uiWarningIcon); }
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

  &[data-status="waiting"] {
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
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

.ccTaskLiveBanner {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  padding: var(--uiSpace8) var(--uiSpace10);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.ccTaskLiveBannerText {
  min-width: 0;
  overflow: hidden;
  color: var(--uiTextPrimary);
  font-weight: 500;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ccTaskLiveBannerTime {
  flex-shrink: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  white-space: nowrap;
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
  .ccTaskDock,
  .ccTaskBar,
  .ccTaskBarChevron,
  .ccTaskRow,
  .ccTaskLiveRow,
  .ccTaskLiveMore,
  .ccTaskCollapseChevron,
  .ccTaskSwitchPill,
  .ccTaskHeadBtn,
  .ccTaskIconBtn { transition: none; }
}
</style>
