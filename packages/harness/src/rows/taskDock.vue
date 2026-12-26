<template>
  <div v-if="plan?.length || tasks.length || extra" class="taskDock" :class="{ isWide: Boolean(expanded) }" role="region" aria-label="任务清单、子代理与后台任务">
    <!-- 任务清单：每一步一段进度，点开看全部步骤 -->
    <popoverPanel v-if="plan?.length" v-model:visible="planOpen" placement="top-start" :width="340" panelLabel="任务清单">
      <template #reference>
        <button type="button" class="dockPill planPill" :class="{ quiet: planDone, open: planOpen }" :aria-label="planLabel" :title="planLabel">
          <icon-check v-if="planDone" class="pillDone" :size="14" aria-hidden="true" />
          <span v-else class="planTrack" aria-hidden="true">
            <template v-if="planSteps.length <= 12">
              <i v-for="(item, index) in planSteps" :key="index" :data-status="stepTone(item)" />
            </template>
            <i v-else class="planFill" :style="{ '--ratio': planDoneCount / planSteps.length }" />
          </span>
          <span class="pillCount">{{ planDoneCount }}/{{ planSteps.length }}</span>
          <span v-if="planCurrent" class="pillName">{{ planCurrent.title }}</span>
        </button>
      </template>
      <ol class="planList">
        <li v-for="(item, index) in plan" :key="index" class="planItem" :data-status="stepTone(item)">
          <component :is="stepIcons[stepTone(item)]" class="planIcon" :size="15" aria-hidden="true" />
          <span class="planTitle">{{ item.title }}</span>
        </li>
      </ol>
    </popoverPanel>

    <!-- 进行中的子代理与后台任务直接露出，其余收进末尾一枚 -->
    <button
      v-for="item in shown"
      :key="item.key"
      type="button"
      class="dockPill"
      :aria-label="taskHint(item)"
      :title="taskHint(item)"
      @click="open(item)">
      <span class="taskMark" :data-status="item.status" aria-hidden="true"><component :is="item.icon" :size="14" /></span>
      <span class="pillName">{{ item.title }}</span>
      <span v-if="item.elapsed" class="pillCount">{{ item.elapsed }}</span>
    </button>
    <button v-if="extra" type="button" class="dockPill" :title="`${extra}，较早启动，在终端里查看`" :aria-label="`${extra}，去终端查看`" @click="emit('openTerminal')">
      <span class="taskMark" data-status="running" aria-hidden="true"><icon-terminal-2 :size="14" /></span>
      <span class="pillName">{{ extra }}</span>
    </button>
    <popoverPanel v-if="rest.length" v-model:visible="listOpen" class="restSlot" placement="top-end" :width="360" panelLabel="子代理与后台任务">
      <template #reference>
        <button type="button" class="dockPill quiet" :class="{ open: listOpen }" :aria-label="`全部子代理与后台任务，共 ${tasks.length} 项`" :title="restHint">
          <span v-for="group in restGroups" :key="group.key" class="restGroup" :class="{ failed: group.failed }">
            <component :is="group.icon" :size="14" aria-hidden="true" />{{ group.count }}
          </span>
        </button>
      </template>
      <ul class="taskList">
        <li v-for="item in tasks" :key="item.key">
          <button type="button" class="taskItem" :title="taskHint(item)" @click="open(item)">
            <span class="taskMark" :data-status="item.status" aria-hidden="true"><component :is="item.icon" :size="14" /></span>
            <span class="taskName">{{ item.title }}</span>
            <span v-if="item.note" class="taskNote">{{ item.note }}</span>
            <span v-if="item.elapsed" class="taskTime">{{ item.elapsed }}</span>
          </button>
        </li>
      </ul>
    </popoverPanel>

    <modalDialog
      :modelValue="Boolean(selected)"
      width="min(720px, 92vw)"
      dialogClass="workDialog"
      alignCenter
      destroyOnClose
      @update:modelValue="(value: boolean) => { if (!value) picked = undefined; }">
      <template #header="{ titleId, titleClass }">
        <template v-if="selected">
          <span class="taskMark" :data-status="selected.status" aria-hidden="true"><component :is="selected.icon" :size="16" /></span>
          <span :id="titleId" :class="titleClass" :title="taskHint(selected)">{{ selected.title }}</span>
          <slot name="actions" />
        </template>
      </template>
      <div v-if="selected" class="taskDetail">
        <div v-if="tasks.length > 1" class="taskSwitch" role="tablist" aria-label="切换任务">
          <button
            v-for="item in tasks"
            :key="item.key"
            type="button"
            role="tab"
            class="dockPill"
            :class="{ open: item.key === selected.key }"
            :aria-selected="item.key === selected.key"
            :title="taskHint(item)"
            @click="picked = item">
            <span class="taskMark" :data-status="item.status" aria-hidden="true"><component :is="item.icon" :size="14" /></span>
            <span class="pillName">{{ item.title }}</span>
          </button>
        </div>
        <slot name="detail" :task="selected" />
      </div>
    </modalDialog>
  </div>
</template>

<script setup lang="ts">
// 输入框上方的一行：任务清单、进行中的子代理与后台任务各占一枚胶囊，其余收成带数量的一枚；点开看清单或详情弹窗。
// 本机外部内核与远程 TUI 共用，详情内容由使用方放进 `detail` 插槽。
import { computed, ref, shallowRef, watch, type Component } from "vue";
import { IconAlertCircle, IconCheck, IconCircle, IconCircleCheckFilled, IconCircleDot, IconCircleMinus, IconTerminal2 } from "@tabler/icons-vue";
import type { AcpPlanEntry } from "@coda/contracts/harnessAcp";
import { useHost } from "../host";

export type DockTask = {
  key: string;
  icon: Component;
  title: string;
  status: "running" | "waiting" | "done" | "error" | "stopped";
  /** 运行中的当前动作，或子代理类型。 */
  note?: string;
  elapsed?: string;
};

const props = defineProps<{
  tasks: readonly DockTask[];
  plan?: readonly AcpPlanEntry[];
  /** 终端页脚报告、但会话里没有对应记录的后台任务。 */
  extra?: string;
  /** 下方输入浮岛是否展开（440px ↔ 660px 同步宽度）。 */
  expanded?: boolean;
}>();
const emit = defineEmits<{ openTerminal: [] }>();
const { components: { modalDialog, popoverPanel } } = useHost();

const shownMax = 2;
const planOpen = ref(false);
const listOpen = ref(false);
const picked = shallowRef<DockTask>();

type StepTone = "done" | "active" | "failed" | "skipped" | "pending";
const stepIcons: Record<StepTone, Component> = { done: IconCircleCheckFilled, active: IconCircleDot, failed: IconAlertCircle, skipped: IconCircleMinus, pending: IconCircle };
function stepTone({ status }: AcpPlanEntry): StepTone {
  if (status === "done" || status === "completed") return "done";
  if (status === "in_progress") return "active";
  return status === "failed" || status === "skipped" ? status : "pending";
}

const planSteps = computed(() => {
  const steps = props.plan ?? [];
  const kept = steps.filter(item => item.status !== "skipped");
  return kept.length ? kept : steps;
});
const planDoneCount = computed(() => planSteps.value.filter(item => stepTone(item) === "done").length);
const planDone = computed(() => planDoneCount.value === planSteps.value.length);
const planCurrent = computed(() => planSteps.value.find(item => stepTone(item) === "active") ?? planSteps.value.find(item => stepTone(item) === "pending"));
const planLabel = computed(() => [`任务清单 ${planDoneCount.value}/${planSteps.value.length}`, planCurrent.value?.title].filter(Boolean).join(" · "));

const active = computed(() => props.tasks.filter(item => item.status === "running" || item.status === "waiting"));
const shown = computed(() => active.value.slice(0, shownMax));
const rest = computed(() => props.tasks.filter(item => !shown.value.includes(item)));
const restGroups = computed(() => {
  const groups = new Map<Component, { key: string; icon: Component; count: number; failed: boolean }>();
  for (const item of rest.value) {
    const group = groups.get(item.icon) ?? { key: item.key, icon: item.icon, count: 0, failed: false };
    group.count += 1;
    if (item.status === "error") group.failed = true;
    groups.set(item.icon, group);
  }
  return [...groups.values()];
});
const restHint = computed(() => rest.value.slice(0, 6).map(taskHint).join("\n"));
// 刚启动的子代理先从终端屏幕读到，启动记录落盘后会换 `key`，按名称接上（屏幕上可能截成「…」结尾）；这一项不在了就关掉弹窗。
const selected = computed(() => {
  const target = picked.value;
  if (!target) return undefined;
  const start = target.title.replace(/(?:…|\.{3})$/, "");
  return props.tasks.find(item => item.key === target.key)
    ?? props.tasks.find(item => item.icon === target.icon && (item.title === target.title || (start !== "" && start !== target.title && item.title.startsWith(start))));
});
watch(selected, item => { if (!item) picked.value = undefined; });

const statusWords: Record<DockTask["status"], string> = { running: "运行中", waiting: "等待中", done: "已完成", error: "失败", stopped: "已停止" };
function taskHint(item: DockTask): string {
  return [item.title, statusWords[item.status], item.note, item.elapsed].filter(Boolean).join(" · ");
}

function open(item: DockTask) {
  listOpen.value = false;
  picked.value = item;
}

watch(detailClosed, () => { picked.value = undefined; });
defineExpose({ close: () => { picked.value = undefined; } });
</script>

<script lang="ts">
const detailClosed = ref(0);

/** 收起打开着的任务详情弹窗：弹窗里点到的内容要在右栏看时用。 */
export function closeTaskDetail() {
  detailClosed.value += 1;
}
</script>

<style lang="scss" scoped>
.taskDock {
  position: relative;
  z-index: 4;
  display: flex;
  flex-shrink: 0;
  align-items: center;
  gap: var(--uiSpace6);
  box-sizing: border-box;
  width: calc(100% - 48px);
  max-width: 440px;
  min-width: 0;
  margin: var(--uiSpace6) auto 0;
  transition: max-width 220ms cubic-bezier(0.22, 1, 0.36, 1);

  &.isWide { max-width: 660px; }

  // 宿主浮层的触发外壳要跟着收缩，长标题才能省略。
  > :deep(.popoverTrigger) {
    display: flex;
    min-width: 0;

    &.restSlot { flex-shrink: 0; }
  }
}

.dockPill {
  display: inline-flex;
  flex: 0 1 auto;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;
  max-width: 100%;
  height: 28px;
  padding: 0 var(--uiSpace10) 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  cursor: pointer;
  user-select: none;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover,
  &.open { background: var(--uiFillDefault); }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  &.quiet { color: var(--uiTextSecondary); }

  .pillName {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pillCount {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    font-variant-numeric: tabular-nums;
  }

  .pillDone { color: var(--uiSuccessIcon); }

  .restGroup {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    font-variant-numeric: tabular-nums;

    > svg { color: var(--uiTextTertiary); }
    &.failed > svg { color: var(--uiDangerIcon); }
  }
}

.planTrack {
  display: inline-flex;
  flex-shrink: 0;
  gap: 2px;

  > i {
    width: 8px;
    height: 4px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillStrong);

    &[data-status="done"] { background: var(--uiTextTertiary); }

    &[data-status="active"] {
      background: var(--uiBrand);
      animation: dockPulse var(--uiDurationPulse) var(--uiEaseInOut) infinite;
    }

    &[data-status="failed"] { background: var(--uiDangerIcon); }
  }

  > .planFill {
    width: 72px;
    background: linear-gradient(90deg, var(--uiTextTertiary) calc(var(--ratio) * 100%), var(--uiFillStrong) 0);
  }
}

.planList,
.taskList {
  max-height: min(44vh, 320px);
  margin: 0;
  padding: 0;
  overflow-y: auto;
  overscroll-behavior: contain;
  list-style: none;
}

.planItem {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace8);
  padding: var(--uiSpace4) var(--uiSpace6);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  .planIcon {
    flex-shrink: 0;
    margin-top: 2px;
    color: var(--uiTextTertiary);
  }

  .planTitle {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  &[data-status="done"] .planTitle { color: var(--uiTextTertiary); }

  &[data-status="active"] {
    color: var(--uiTextPrimary);
    font-weight: 500;

    .planIcon { color: var(--uiBrand); }
  }

  &[data-status="failed"] .planIcon { color: var(--uiDangerIcon); }

  &[data-status="skipped"] .planTitle {
    color: var(--uiTextTertiary);
    text-decoration: line-through;
  }
}

.taskItem {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;
  min-width: 0;
  height: 32px;
  padding: 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  text-align: left;
  cursor: pointer;

  &:hover { background: var(--uiFillSubtle); }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  .taskName,
  .taskNote {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .taskNote {
    flex: 1 100 auto;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .taskTime {
    flex-shrink: 0;
    margin-left: auto;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    font-variant-numeric: tabular-nums;
  }
}

.taskMark {
  display: grid;
  flex-shrink: 0;
  place-items: center;
  color: var(--uiTextTertiary);

  &[data-status="running"] {
    color: var(--uiBrand);
    animation: dockPulse var(--uiDurationPulse) var(--uiEaseInOut) infinite;
  }

  &[data-status="waiting"] { color: var(--uiWarningIcon); }
  &[data-status="error"] { color: var(--uiDangerIcon); }
}

.taskDetail {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-width: 0;
}

.taskSwitch {
  display: flex;
  gap: var(--uiSpace6);
  overflow-x: auto;
  scrollbar-width: none;

  .dockPill {
    flex-shrink: 0;
    max-width: 200px;
  }
}

@keyframes dockPulse {
  50% { opacity: 0.55; }
}

@media (prefers-reduced-motion: reduce) {
  .taskDock { transition: none; }
  .planTrack > i,
  .taskMark { animation: none !important; }
}
</style>
