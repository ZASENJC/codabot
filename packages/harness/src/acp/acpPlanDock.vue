<template>
  <div v-if="hasPlan || hasTasks" class="acpPlanDock" :class="{ isWide: Boolean(expanded) }" role="region" :aria-label="`${kernelName} 任务清单与后台活动`">
    <!-- 1. 原生任务清单（update_steps / ACP plan） -->
    <section v-if="hasPlan" class="acpPlanCard" :class="{ isCollapsed: !planOpen, allDone }" aria-label="任务清单">
      <button
        type="button"
        class="acpPlanHead"
        :aria-expanded="planOpen"
        @click="togglePlan">
        <icon-list-check class="acpPlanIcon" :class="{ done: allDone }" :size="15" aria-hidden="true" />
        <span class="acpPlanTitle">任务清单</span>
        <span class="acpPlanCount tabularNums">{{ completedCount }}/{{ totalCount }}</span>
        <span v-if="!planOpen && collapsedSummary" class="acpPlanSummary" :title="collapsedSummary">{{ collapsedSummary }}</span>
        <span class="acpPlanSpacer" />
        <component :is="planOpen ? IconChevronDown : IconChevronUp" class="acpPlanChevron" :size="14" aria-hidden="true" />
      </button>

      <div
        class="acpPlanTrack"
        role="progressbar"
        aria-label="任务清单进度"
        :aria-valuemin="0"
        :aria-valuemax="totalCount"
        :aria-valuenow="completedCount">
        <div
          class="acpPlanFill"
          :class="{ done: allDone }"
          :style="{ transform: `scaleX(${progressRatio})` }" />
      </div>

      <ul v-if="planOpen" class="acpPlanList">
        <li
          v-for="(item, index) in effectivePlan"
          :key="`${index}:${item.title}`"
          class="acpPlanRow"
          :data-status="item.status">
          <icon-circle-check-filled
            v-if="item.status === 'done' || item.status === 'completed'"
            class="stepIcon done"
            :size="15"
            aria-hidden="true" />
          <component
            :is="spinnerIcon"
            v-else-if="item.status === 'in_progress' && busy"
            class="stepIcon active"
            :size="15" />
          <icon-circle-dot
            v-else-if="item.status === 'in_progress'"
            class="stepIcon active"
            :size="15"
            aria-hidden="true" />
          <icon-alert-circle
            v-else-if="item.status === 'failed'"
            class="stepIcon failed"
            :size="15"
            aria-hidden="true" />
          <icon-circle-minus
            v-else-if="item.status === 'skipped'"
            class="stepIcon skipped"
            :size="15"
            aria-hidden="true" />
          <icon-circle
            v-else
            class="stepIcon pending"
            :size="15"
            aria-hidden="true" />
          <span class="stepTitle">{{ item.title }}</span>
          <span v-if="item.priority === 'high'" class="stepPriority">高</span>
        </li>
      </ul>
    </section>

    <!-- 2. 原生子代理与后台任务条（invoke_subagent / 异步命令 / schedule / workflow / swarm） -->
    <div v-if="hasTasks" class="acpTaskStrip" role="list" aria-label="子代理与后台任务">
      <button
        v-for="task in visibleTasks"
        :key="task.id"
        type="button"
        class="acpTaskChip"
        :class="{ running: task.state === 'running', failed: task.state === 'failed' }"
        role="listitem"
        :title="task.subtitle ? `${task.title} · ${task.subtitle}` : task.title"
        @click="selectedTaskId = task.id">
        <span v-if="task.state === 'running'" class="acpTaskPulse" aria-hidden="true" />
        <span v-else class="acpTaskDot" :data-state="task.state" aria-hidden="true" />
        <component :is="task.kind === 'subagent' ? IconUsersGroup : task.kind === 'schedule' ? IconClock : IconTerminal2" :size="13" class="acpTaskIcon" aria-hidden="true" />
        <span class="acpTaskName">{{ task.title }}</span>
        <span v-if="task.badge" class="acpTaskBadge">{{ task.badge }}</span>
      </button>
      <button
        v-if="overflowTaskCount > 0"
        type="button"
        class="acpTaskChip more"
        @click="selectedTaskId = tasks[0]?.id ?? null">
        <span>+{{ overflowTaskCount }} 项</span>
      </button>
    </div>

    <!-- 任务 / 子代理详情弹窗 -->
    <modalDialog
      :modelValue="Boolean(selectedTask)"
      width="min(700px, 92vw)"
      alignCenter
      destroyOnClose
      @update:modelValue="(open: boolean) => { if (!open) selectedTaskId = null; }">
      <template #header="{ titleId, titleClass }">
        <template v-if="selectedTask">
          <span v-if="selectedTask.state === 'running'" class="acpTaskPulse" aria-hidden="true" />
          <span v-else class="acpTaskDot" :data-state="selectedTask.state" aria-hidden="true" />
          <span class="acpModalKind">{{ taskKindLabel(selectedTask.kind) }}</span>
          <span :id="titleId" :class="[titleClass, 'acpModalTitle']">{{ selectedTask.title }}</span>
        </template>
      </template>

      <div v-if="selectedTask" class="acpTaskModalBody">
        <div v-if="tasks.length > 1" class="acpTaskSwitcher" role="tablist" aria-label="切换任务">
          <button
            v-for="item in tasks"
            :key="item.id"
            type="button"
            role="tab"
            class="acpTaskSwitchBtn"
            :class="{ active: item.id === selectedTask.id }"
            :aria-selected="item.id === selectedTask.id"
            @click="selectedTaskId = item.id">
            <span v-if="item.state === 'running'" class="acpTaskPulse compact" aria-hidden="true" />
            <span v-else class="acpTaskDot compact" :data-state="item.state" aria-hidden="true" />
            <span>{{ item.title }}</span>
          </button>
        </div>

        <div v-if="selectedTask.chips.length" class="acpMetaChips">
          <span v-for="(chip, idx) in selectedTask.chips" :key="idx" class="acpMetaChip">{{ chip }}</span>
        </div>

        <section v-if="selectedTask.command" class="acpDetailSection">
          <span class="acpDetailLabel">命令</span>
          <pre class="acpDetailCode">$ {{ selectedTask.command }}</pre>
        </section>

        <section v-if="selectedTask.prompt" class="acpDetailSection">
          <span class="acpDetailLabel">委派指令</span>
          <pre class="acpDetailPre">{{ selectedTask.prompt }}</pre>
        </section>

        <section v-if="selectedTask.output" class="acpDetailSection">
          <div class="acpDetailHead">
            <span class="acpDetailLabel">{{ selectedTask.kind === "subagent" ? "返回结果" : "输出" }}</span>
            <button type="button" class="acpCopyBtn" @click="copyOutput(selectedTask.output)">
              <icon-check v-if="copied" :size="13" aria-hidden="true" />
              <icon-copy v-else :size="13" aria-hidden="true" />
              <span>{{ copied ? "已复制" : "复制" }}</span>
            </button>
          </div>
          <div v-if="selectedTask.kind === 'subagent' && messageMarkdown" class="acpDetailProse">
            <component :is="messageMarkdown" :content="selectedTask.output" :streaming="false" :directory="directory" :remoteImages="false" />
          </div>
          <pre v-else class="acpDetailPre">{{ selectedTask.output }}</pre>
        </section>
        <p v-else-if="selectedTask.state === 'running'" class="acpDetailHint">正在执行中，完成后结果会显示在这里。</p>
      </div>

      <template #footer>
        <actionButton variant="ink" size="small" @click="selectedTaskId = null">关闭</actionButton>
      </template>
    </modalDialog>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import {
  IconAlertCircle,
  IconCheck,
  IconChevronDown,
  IconChevronUp,
  IconCircle,
  IconCircleCheckFilled,
  IconCircleDot,
  IconCircleMinus,
  IconClock,
  IconCopy,
  IconListCheck,
  IconTerminal2,
  IconUsersGroup,
} from "@tabler/icons-vue";
import type { AcpMessage, AcpPlanEntry, AcpToolCall } from "@coda/contracts/harnessAcp";
import { useHost } from "../host";
import { planEntriesFromTool, subagentInfoFromTool, terminalCommand, toolState } from "../rows/toolMeta";

const props = defineProps<{
  plan: readonly AcpPlanEntry[];
  messages: readonly AcpMessage[];
  busy: boolean;
  /** 回合进行中（不含回合结束后的后台运行）。 */
  running: boolean;
  /** 当前内核的显示名。 */
  kernelName: string;
  expanded?: boolean;
  directory?: string;
}>();

const {
  remote,
  components: { spinnerIcon, actionButton, modalDialog, messageMarkdown },
} = useHost();

type AcpTrackedTaskKind = "subagent" | "background" | "schedule" | "workflow";
type AcpTrackedTask = {
  id: string;
  kind: AcpTrackedTaskKind;
  state: "running" | "pending" | "completed" | "failed";
  title: string;
  subtitle?: string;
  badge?: string;
  chips: string[];
  command?: string;
  prompt?: string;
  output?: string;
};

const userPlanOpen = ref<boolean | null>(null);
const selectedTaskId = ref<string | null>(null);
const copied = ref(false);
let copyTimer: ReturnType<typeof setTimeout> | undefined;

const effectivePlan = computed<readonly AcpPlanEntry[]>(() => {
  if (props.plan.length > 0) return props.plan;
  // 兜底从消息流里的最新 `update_steps` / `TodoWrite` / `update_plan` 工具调用还原清单，避免快照或事件顺序差异导致遗漏。
  for (let m = props.messages.length - 1; m >= 0; m -= 1) {
    const msg = props.messages[m];
    if (!msg || msg.role !== "assistant") continue;
    const parts = msg.parts ?? [];
    for (let p = parts.length - 1; p >= 0; p -= 1) {
      const part = parts[p];
      if (part?.type !== "tool") continue;
      const entries = planEntriesFromTool(part.tool);
      if (entries.length > 0) return entries;
    }
  }
  return [];
});

const hasPlan = computed(() => effectivePlan.value.length > 0);
const activePlanItems = computed(() => effectivePlan.value.filter(item => item.status !== "skipped"));
const totalCount = computed(() => activePlanItems.value.length || effectivePlan.value.length);
const completedCount = computed(() =>
  activePlanItems.value.filter(item => item.status === "done" || item.status === "completed").length,
);
const allDone = computed(() =>
  effectivePlan.value.length > 0
  && completedCount.value >= totalCount.value
  && !effectivePlan.value.some(item => item.status === "pending" || item.status === "in_progress"),
);
const progressRatio = computed(() =>
  totalCount.value > 0 ? Math.min(1, Math.max(0, completedCount.value / totalCount.value)) : 0,
);
const inProgressStep = computed(() => effectivePlan.value.find(item => item.status === "in_progress"));
const collapsedSummary = computed(() => {
  if (inProgressStep.value) return inProgressStep.value.title;
  if (allDone.value) return "全部完成";
  const next = effectivePlan.value.find(item => item.status === "pending");
  return next?.title ?? "";
});
const planOpen = computed(() => {
  if (userPlanOpen.value !== null) return userPlanOpen.value;
  return props.busy || !allDone.value || effectivePlan.value.length <= 8;
});

watch(
  () => effectivePlan.value.length,
  (len, prev) => {
    if (len === 0) userPlanOpen.value = null;
    else if (prev === 0) userPlanOpen.value = null;
  },
);

function togglePlan() {
  userPlanOpen.value = !planOpen.value;
}

function readArgString(args: unknown, keys: readonly string[]): string {
  if (!args || typeof args !== "object") return "";
  const rec = args as Record<string, unknown>;
  for (const key of keys) {
    const val = rec[key];
    if (typeof val === "string" && val.trim()) return val.trim();
  }
  return "";
}

function toolLeaf(name: string): string {
  const idx = name.lastIndexOf("__");
  return idx >= 0 ? name.slice(idx + 2) : name;
}

// `movedOn`：这次工具调用之后模型已接着说话，或回合已经结束。
function extractTrackedTask(tool: AcpToolCall, movedOn: boolean): AcpTrackedTask | null {
  const leaf = toolLeaf(tool.name);
  const state = toolState(tool.status);
  const sub = subagentInfoFromTool(tool);
  if (sub) {
    const chips: string[] = [];
    if (sub.typeName) chips.push(`类型：${sub.typeName}`);
    if (sub.model && sub.model !== "inherit") chips.push(`模型：${sub.model}`);
    if (sub.workspace && sub.workspace !== "inherit") chips.push(`工作区：${sub.workspace}`);
    return {
      id: tool.toolCallId,
      kind: "subagent",
      state,
      title: sub.role,
      subtitle: sub.typeName,
      badge: state === "running" ? "子代理" : undefined,
      chips,
      prompt: sub.prompt,
      output: tool.output,
    };
  }
  if (leaf === "run_workflow") {
    const desc = readArgString(tool.args, ["Description"]) || "工作流";
    return {
      id: tool.toolCallId,
      kind: "workflow",
      state,
      title: desc,
      badge: state === "running" ? "工作流" : undefined,
      chips: [],
      output: tool.output,
    };
  }
  if (leaf === "schedule") {
    const cron = readArgString(tool.args, ["CronExpression"]);
    const secs = tool.args && typeof tool.args === "object" ? (tool.args as Record<string, unknown>).DurationSeconds : undefined;
    const prompt = readArgString(tool.args, ["Prompt"]);
    const title = cron ? `定时 ${cron}` : typeof secs === "number" ? `${secs}s 定时器` : "定时任务";
    return {
      id: tool.toolCallId,
      kind: "schedule",
      state,
      title,
      badge: "定时",
      chips: cron ? [`Cron：${cron}`] : [],
      prompt,
      output: tool.output,
    };
  }
  // 只收后台与守护命令，前台命令看消息流即可。`agy` 用 `IsDaemon` 参数标守护命令，转入后台时在输出里写明；
  // `codex` 的命令条目没有后台标记，`agy` 也可能只保持「执行中」：命令没结束而模型已往下走，就是已转入后台。
  const isExec = leaf === "run_command" || tool.kind === "execute";
  if (isExec) {
    if (movedOn) movedOnIds.add(tool.toolCallId);
    const isDaemon = Boolean(tool.args) && typeof tool.args === "object" && (tool.args as Record<string, unknown>).IsDaemon === true;
    const isBackground = isDaemon
      || Boolean(tool.output?.includes("Tool is running as a background task"))
      || (state === "running" && movedOnIds.has(tool.toolCallId));
    if (!isBackground || state === "pending") return null;
    const cmd = terminalCommand(tool);
    const summary = readArgString(tool.args, ["toolSummary"]) || cmd || "后台命令";
    return {
      id: tool.toolCallId,
      kind: "background",
      state,
      title: summary,
      badge: isDaemon ? "常驻" : "后台",
      chips: isDaemon ? ["守护进程"] : [],
      command: cmd || undefined,
      output: tool.output,
    };
  }
  return null;
}

// 已判定转入后台的命令：之后再发新消息、新回合还没出正文时仍算后台。
const movedOnIds = new Set<string>();
const tasks = computed<AcpTrackedTask[]>(() => {
  const list: AcpTrackedTask[] = [];
  let movedOn = !props.running;
  for (let m = props.messages.length - 1; m >= 0; m -= 1) {
    const msg = props.messages[m];
    if (msg?.role !== "assistant") continue;
    const parts = msg.parts ?? [];
    for (let p = parts.length - 1; p >= 0; p -= 1) {
      const part = parts[p];
      if (part?.type === "text") movedOn = true;
      if (part?.type !== "tool") continue;
      const item = extractTrackedTask(part.tool, movedOn);
      if (item) list.push(item);
    }
  }
  list.reverse();
  // 运行中排前，最新在后
  const running = list.filter(t => t.state === "running" || t.state === "pending");
  const done = list.filter(t => t.state !== "running" && t.state !== "pending");
  return [...running, ...done];
});

const hasTasks = computed(() => tasks.value.length > 0);
const maxVisibleChips = 4;
const visibleTasks = computed(() => tasks.value.slice(0, maxVisibleChips));
const overflowTaskCount = computed(() => Math.max(0, tasks.value.length - maxVisibleChips));
const selectedTask = computed(() => tasks.value.find(t => t.id === selectedTaskId.value) ?? null);

function taskKindLabel(kind: AcpTrackedTaskKind): string {
  if (kind === "subagent") return "子代理";
  if (kind === "schedule") return "定时任务";
  if (kind === "workflow") return "工作流";
  return "后台任务";
}

async function copyOutput(text: string) {
  try {
    if (remote.writeClipboard) await remote.writeClipboard(text);
    else await navigator.clipboard.writeText(text);
    copied.value = true;
    clearTimeout(copyTimer);
    copyTimer = setTimeout(() => { copied.value = false; }, 1600);
  } catch { /* 忽略剪贴板异常 */ }
}
</script>

<style scoped lang="scss">
.acpPlanDock {
  position: relative;
  z-index: 3;
  flex-shrink: 0;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  width: min(calc(100% - 32px), 440px);
  max-width: 100%;
  margin: 0 auto var(--uiSpace6);
  box-sizing: border-box;
  transition: width 260ms var(--uiEaseStandard);

  &.isWide {
    width: min(calc(100% - 32px), 660px);
  }
}

.acpPlanCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  padding: var(--uiSpace10) var(--uiSpace12);
  border: 1px solid var(--uiBorderSubtle);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowCard);
  color: var(--uiTextPrimary);

  &.isCollapsed {
    gap: var(--uiSpace4);
    padding: var(--uiSpace6) var(--uiSpace10);
  }
}

.acpPlanHead {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: inherit;
  font: inherit;
  text-align: start;
  cursor: pointer;

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  .acpPlanIcon {
    flex-shrink: 0;
    color: var(--uiBrand);

    &.done {
      color: var(--uiSuccessIcon);
    }
  }

  .acpPlanTitle {
    flex-shrink: 0;
    font-size: var(--uiFontLabel);
    font-weight: 600;
    line-height: var(--uiLineLabel);
  }

  .acpPlanCount {
    flex-shrink: 0;
    padding: 0 var(--uiSpace6);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    line-height: 18px;
  }

  .acpPlanSummary {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .acpPlanSpacer {
    flex: 1;
    min-width: 0;
  }

  .acpPlanChevron {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
  }
}

.acpPlanTrack {
  height: 3px;
  overflow: hidden;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);

  .acpPlanFill {
    width: 100%;
    height: 100%;
    border-radius: var(--uiRadiusFull);
    background: var(--uiAccent);
    transform-origin: 0 50%;
    transition: transform var(--uiDurationBase) var(--uiEaseStandard);

    &.done {
      background: var(--uiSuccessIcon);
    }
  }
}

.acpPlanList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  max-height: 176px;
  margin: 0;
  padding: var(--uiSpace2) 0 0;
  overflow-y: auto;
  overscroll-behavior: contain;
  list-style: none;
}

.acpPlanRow {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace6);
  min-width: 0;
  font-size: var(--uiFontLabel);
  line-height: 1.45;

  .stepIcon {
    flex-shrink: 0;
    margin-top: 2px;

    &.done { color: var(--uiSuccessIcon); }
    &.active { color: var(--uiBrand); }
    &.pending { color: var(--uiTextTertiary); }
    &.skipped { color: var(--uiTextDisabled); }
    &.failed { color: var(--uiDangerIcon); }
  }

  .stepTitle {
    flex: 1;
    min-width: 0;
    color: var(--uiTextSecondary);
    overflow-wrap: anywhere;
  }

  .stepPriority {
    flex-shrink: 0;
    padding: 0 var(--uiSpace4);
    border-radius: var(--uiRadiusSm);
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
    font-size: 11px;
    font-weight: 500;
    line-height: 16px;
  }

  &[data-status="in_progress"] .stepTitle {
    color: var(--uiTextPrimary);
    font-weight: 500;
  }

  &[data-status="skipped"] .stepTitle {
    color: var(--uiTextTertiary);
    text-decoration: line-through;
  }

  &[data-status="failed"] .stepTitle {
    color: var(--uiDangerText);
  }
}

.acpTaskStrip {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace4);
  align-items: center;
}

.acpTaskChip {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  max-width: 100%;
  height: 26px;
  padding: 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover { background: var(--uiFillDefault); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); }

  &.failed {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
  }

  &.more {
    color: var(--uiTextSecondary);
  }

  .acpTaskIcon {
    flex-shrink: 0;
    color: var(--uiTextSecondary);
  }

  .acpTaskName {
    max-width: 180px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .acpTaskBadge {
    flex-shrink: 0;
    padding: 0 4px;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);
    font-size: 11px;
  }
}

.acpTaskPulse {
  flex-shrink: 0;
  width: 6px;
  height: 6px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiBrand);
  animation: acpTaskPulse 1.4s var(--uiEaseStandard) infinite;

  &.compact { width: 5px; height: 5px; }
}

.acpTaskDot {
  flex-shrink: 0;
  width: 6px;
  height: 6px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiTextTertiary);

  &.compact { width: 5px; height: 5px; }
  &[data-state="completed"] { background: var(--uiSuccessIcon); }
  &[data-state="failed"] { background: var(--uiDangerIcon); }
  &[data-state="pending"] { background: var(--uiWarningIcon); }
}

.acpModalKind {
  padding: 1px var(--uiSpace6);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  font-weight: 500;
}

.acpModalTitle {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.acpTaskModalBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);
  max-height: 68vh;
  overflow-y: auto;
}

.acpTaskSwitcher {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace4);
}

.acpTaskSwitchBtn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 26px;
  padding: 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;

  &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
  &.active { background: var(--uiFillStrong); color: var(--uiTextPrimary); font-weight: 500; }
}

.acpMetaChips {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace6);
}

.acpMetaChip {
  padding: 2px var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

.acpDetailSection {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
}

.acpDetailHead {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
}

.acpDetailLabel {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-weight: 500;
}

.acpCopyBtn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 24px;
  padding: 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;

  &:hover { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
}

.acpDetailCode {
  margin: 0;
  padding: var(--uiSpace8) var(--uiSpace10);
  border-radius: var(--uiRadiusSm);
  background: var(--uiTerminalBg);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontMonoSize);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.acpDetailPre {
  margin: 0;
  max-height: 300px;
  padding: var(--uiSpace10) var(--uiSpace12);
  overflow: auto;
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
  line-height: 1.5;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.acpDetailProse {
  max-height: 360px;
  padding: var(--uiSpace10) var(--uiSpace12);
  overflow: auto;
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.acpDetailHint {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
}

.tabularNums { font-variant-numeric: tabular-nums; }

@keyframes acpTaskPulse {
  0%, 100% { opacity: 1; transform: scale(1); }
  50% { opacity: 0.45; transform: scale(0.82); }
}

@media (prefers-reduced-motion: reduce) {
  .acpPlanDock,
  .acpPlanTrack .acpPlanFill { transition: none; }
  .acpTaskPulse { animation: none; }
}
</style>
