<template>
  <div v-if="plan" ref="card" class="botTodoCard" role="region" :aria-label="titleText">
    <button
      type="button"
      class="todoHeader"
      :aria-expanded="expanded"
      :aria-controls="expanded ? listId : undefined"
      @click="toggleExpanded">
      <icon-list-check
        class="todoIcon"
        :class="{ done: allDone }"
        :size="16"
        aria-hidden="true" />
      <span class="todoTitle">{{ titleText }}</span>
      <span class="todoCount">{{ countText }}</span>
      <component
        :is="expanded ? IconChevronUp : IconChevronDown"
        class="todoChevron"
        :size="14"
        aria-hidden="true" />
    </button>
    <div
      class="todoProgressTrack"
      role="progressbar"
      :aria-label="`${titleText}进度`"
      :aria-valuemin="0"
      :aria-valuemax="totalCount"
      :aria-valuenow="completedCount">
      <div
        class="todoProgressBar"
        :class="{ done: allDone }"
        :style="{ transform: `scaleX(${progressRatio})` }" />
    </div>
    <ul v-if="expanded" :id="listId" class="todoList">
      <li
        v-for="item in plan.items"
        :key="item.id"
        class="todoItem"
        :data-todo-status="item.status">
        <icon-circle-check-filled
          v-if="item.status === 'completed'"
          class="itemIcon completed"
          :size="16"
          aria-hidden="true" />
        <spinnerIcon v-else-if="item.status === 'inProgress' && live" class="itemIcon inProgress spinning" :size="16" />
        <icon-circle-dot
          v-else-if="item.status === 'inProgress'"
          class="itemIcon inProgress"
          :size="16"
          aria-hidden="true" />
        <icon-circle-x
          v-else-if="item.status === 'cancelled'"
          class="itemIcon cancelled"
          :size="16"
          aria-hidden="true" />
        <icon-circle
          v-else
          class="itemIcon pending"
          :size="16"
          aria-hidden="true" />
        <span class="srOnly">{{ statusLabel(item.status) }}：</span>
        <span class="itemContent">{{ item.content }}</span>
      </li>
    </ul>
  </div>
</template>

<script setup lang="ts">
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import { computed, ref, useId, watch } from "vue";
import {
  IconChevronDown,
  IconChevronUp,
  IconCircle,
  IconCircleCheckFilled,
  IconCircleDot,
  IconCircleX,
  IconListCheck,
} from "@tabler/icons-vue";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import { readToolTodoPlan, type TodoPlanPayload, type TodoPlanStatus } from "@coda/bot";
import { playGlowBloom } from "@/components/ui/glowBloom";

const props = defineProps<{
  tool: AgentToolCall;
  todoPlan?: TodoPlanPayload;
  messageStreaming?: boolean;
  directory?: string;
  toolSessionId?: string;
}>();
defineEmits<{ copy: [content: string] }>();

const listId = useId();
const userExpanded = ref<boolean>();

const plan = computed(() => props.todoPlan ?? readToolTodoPlan(props.tool));
const live = computed(() => Boolean(props.messageStreaming || props.tool.status === "running"));
const titleText = computed(() => plan.value?.title || "任务规划");
const activeItems = computed(() => (plan.value?.items ?? []).filter(item => item.status !== "cancelled"));
const totalCount = computed(() => activeItems.value.length || (plan.value?.items.length ?? 0));
const completedCount = computed(() => activeItems.value.filter(item => item.status === "completed").length);
const allDone = computed(() => {
  const items = plan.value?.items ?? [];
  return items.length > 0
    && completedCount.value >= totalCount.value
    && !items.some(item => item.status === "pending" || item.status === "inProgress");
});
const progressRatio = computed(() =>
  totalCount.value > 0 ? Math.min(1, Math.max(0, completedCount.value / totalCount.value)) : 0,
);
const countText = computed(() => `${completedCount.value}/${totalCount.value}`);
const expanded = computed(() => {
  if (userExpanded.value !== undefined) return userExpanded.value;
  return live.value || !allDone.value || (plan.value?.items.length ?? 0) <= 8;
});

// §9.4 G3 绽放：已显示的规划里任务全部完成时，从清单图标放射一次淡蓝光。
// 打开历史或卡片随数据一起出现时不播：侦听在渲染前触发，那时卡片还没挂载。
const card = ref<HTMLElement>();
watch(allDone, (done, wasDone) => {
  if (!done || wasDone || !card.value) return;
  playGlowBloom(card.value, card.value.querySelector(".todoIcon"));
});

function toggleExpanded() {
  userExpanded.value = !expanded.value;
}

function statusLabel(status: TodoPlanStatus): string {
  return {
    completed: "已完成",
    inProgress: "进行中",
    pending: "待处理",
    cancelled: "已取消",
  }[status];
}
</script>

<style scoped lang="scss">
.botTodoCard {
  display: flex;
  flex-direction: column;
  align-self: flex-start;
  gap: var(--uiSpace8);
  box-sizing: border-box;
  width: min(100%, 480px);
  min-width: 0;
  margin-bottom: var(--uiSpace8);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .todoHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-height: 28px;
    margin: calc(var(--uiSpace4) * -1) calc(var(--uiSpace6) * -1);
    padding: var(--uiSpace4) var(--uiSpace6);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    text-align: start;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    // 窄布局：不分屏时看视口，分屏时看分区宽度（codaPane 容器查询）；触屏照旧。
    @media (max-width: 640px) {
      :where(:root:not(.moduleSplit)) & { min-height: 44px; }
    }

    @media (hover: none) and (pointer: coarse) {
      min-height: 44px;
    }

    @container codaPane (max-width: 640px) {
      min-height: 44px;
    }

    &:hover {
      background: var(--uiFillDefault);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiBrandContainer);
      color: var(--uiTextPrimary);

      .todoCount,
      .todoChevron {
        color: var(--uiTextSecondary);
      }
    }

    .todoIcon {
      flex-shrink: 0;
      color: var(--uiBrand);

      &.done {
        color: var(--uiSuccessIcon);
      }
    }

    .todoTitle {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      font-size: var(--uiFontBodySm);
      font-weight: 500;
      line-height: var(--uiLineBodySm);
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .todoCount {
      flex-shrink: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      font-variant-numeric: tabular-nums;
      line-height: var(--uiLineLabel);
    }

    .todoChevron {
      flex-shrink: 0;
      color: var(--uiTextSecondary);
    }
  }

  .todoProgressTrack {
    height: 4px;
    overflow: hidden;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);

    .todoProgressBar {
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

  .todoList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    margin: 0;
    padding: 0;
    list-style: none;

    .todoItem {
      display: flex;
      align-items: flex-start;
      gap: var(--uiSpace8);
      min-width: 0;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);

      .itemIcon {
        flex-shrink: 0;
        margin-top: 2px;

        &.completed { color: var(--uiSuccessIcon); }
        &.inProgress { color: var(--uiBrand); }
        &.pending { color: var(--uiTextTertiary); }
        &.cancelled { color: var(--uiTextDisabled); }
        &.spinning { animation: todoSpin 1s linear infinite; }
      }

      .itemContent {
        min-width: 0;
        color: var(--uiTextSecondary);
        overflow-wrap: anywhere;
      }

      &[data-todo-status="inProgress"] .itemContent {
        color: var(--uiTextPrimary);
        font-weight: 500;
      }

      &[data-todo-status="cancelled"] .itemContent {
        color: var(--uiTextTertiary);
        text-decoration: line-through;
      }
    }
  }

  .srOnly {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip: rect(0, 0, 0, 0);
    white-space: nowrap;
    border: 0;
  }
}

@keyframes todoSpin {
  from { transform: rotate(0deg); }
  to { transform: rotate(360deg); }
}

@media (prefers-reduced-motion: reduce) {
  .botTodoCard {
    .todoProgressTrack .todoProgressBar { transition: none; }
    .todoList .todoItem .itemIcon.spinning { animation: none; }
  }
}
</style>
