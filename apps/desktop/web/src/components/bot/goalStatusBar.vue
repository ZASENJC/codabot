<template>
  <div class="goalStatusBar" :data-status="displayStatus" role="region" aria-label="会话目标状态">
    <button
      type="button"
      class="goalBarMain"
      :class="{ compactPreview: isPaused }"
      :aria-expanded="detailOpen"
      :aria-label="`查看会话目标详情：${statusLabel}`"
      @click="openDetail">
      <thinkingOrb v-if="isRunning" class="goalOrb" />
      <span v-else class="goalStatusDot" :data-tone="statusTone" aria-hidden="true" />
      <span class="goalStatusLabel">{{ statusLabel }}</span>
      <span v-if="objectivePreview" class="goalObjectivePreview">{{ objectivePreview }}</span>
      <icon-chevron-right class="goalDetailChevron" :size="14" aria-hidden="true" />
    </button>

    <div class="goalBarActions">
      <actionButton
        v-if="isRunning"
        class="goalActionButton"
        variant="secondary"
        compactTouch
        aria-label="停止推进会话目标"
        @click="emit('stop')">
        <icon-player-stop-filled :size="12" aria-hidden="true" />
        <span>停止</span>
      </actionButton>
      <template v-else-if="isPaused">
        <actionButton
          class="goalActionButton"
          variant="ink"
          compactTouch
          :disabled="actionsDisabled || resumeDisabled"
          aria-label="继续推进会话目标"
          @click="emit('resume', goal.maxGoalRounds)">
          <icon-player-play :size="14" aria-hidden="true" />
          <span>继续</span>
        </actionButton>
        <actionButton
          class="goalActionButton"
          variant="danger"
          compactTouch
          :loading="cancelling"
          :disabled="actionsDisabled"
          aria-label="终止会话目标"
          @click="emit('cancel')">
          <icon-ban :size="14" aria-hidden="true" />
          <span>终止</span>
        </actionButton>
      </template>
      <actionButton
        v-else
        class="goalActionButton"
        iconOnly
        compactTouch
        aria-label="关闭目标状态条"
        title="关闭"
        @click="emit('dismiss')">
        <icon-x :size="14" aria-hidden="true" />
      </actionButton>
    </div>

    <goalDetailDialog
      v-model="detailOpen"
      :goal="goal"
      :cancelling="cancelling"
      :actionsDisabled="actionsDisabled"
      :resumeDisabled="resumeDisabled"
      @stop="emit('stop')"
      @resume="emit('resume', $event)"
      @cancel="emit('cancel')" />
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import {
  IconBan,
  IconChevronRight,
  IconPlayerPlay,
  IconPlayerStopFilled,
  IconX,
} from "@tabler/icons-vue";
import type { SessionGoalSnapshot } from "@/components/agent/types";
import actionButton from "@/components/ui/actionButton.vue";
import thinkingOrb from "@/components/ui/thinkingOrb.vue";
import { goalStatusLabel, isGoalTerminal } from "./goalDisplay";
import goalDetailDialog from "./goalDetailDialog.vue";

const props = defineProps<{
  goal: SessionGoalSnapshot;
  busy?: boolean;
  cancelling?: boolean;
  disabled?: boolean;
  resumeDisabled?: boolean;
}>();

const emit = defineEmits<{
  stop: [];
  resume: [maxGoalRounds: number];
  cancel: [];
  dismiss: [];
}>();

const detailOpen = ref(false);
const isRunning = computed(() => Boolean(props.goal.running));
const isPaused = computed(() => !isRunning.value && !isGoalTerminal(props.goal));
const actionsDisabled = computed(() => Boolean(props.disabled || props.busy || props.cancelling));
const displayStatus = computed(() => (isRunning.value ? "running" : props.goal.status));

const statusTone = computed<"warning" | "success" | "danger" | "neutral">(() => {
  if (props.goal.status === "completed") return "success";
  if (props.goal.status === "blocked") return "danger";
  if (props.goal.status === "cancelled") return "neutral";
  return "warning";
});

const statusLabel = computed(() => goalStatusLabel(props.goal));
const objectivePreview = computed(() => props.goal.objective.replace(/\s+/g, " ").trim());

function openDetail() {
  detailOpen.value = true;
}
</script>

<style scoped lang="scss">
.goalStatusBar {
  position: relative;
  z-index: 2;
  display: flex;
  flex-shrink: 0;
  align-items: center;
  gap: var(--uiSpace8);
  box-sizing: border-box;
  width: calc(100% - var(--uiSpace12) * 2);
  min-height: 36px;
  margin: 0 var(--uiSpace12) var(--uiSpace6);
  padding: var(--uiSpace4) var(--uiSpace6) var(--uiSpace4) var(--uiSpace8);
  overflow: hidden;
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  box-shadow: none;
  container-type: inline-size;
  container-name: goalStatusBar;

  .goalBarMain {
    display: flex;
    flex: 1;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;
    height: var(--uiControlDense);
    margin: 0;
    padding: 0 var(--uiSpace6);
    overflow: hidden;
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

    .goalOrb {
      flex-shrink: 0;
    }

    .goalStatusDot {
      flex-shrink: 0;
      width: 8px;
      height: 8px;
      margin-inline: 3px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiTextTertiary);

      &[data-tone="warning"] {
        background: var(--uiWarningIcon);
      }

      &[data-tone="success"] {
        background: var(--uiSuccessIcon);
      }

      &[data-tone="danger"] {
        background: var(--uiDangerIcon);
      }

      &[data-tone="neutral"] {
        background: var(--uiTextTertiary);
      }
    }

    .goalStatusLabel {
      flex: 0 1 auto;
      min-width: 0;
      overflow: hidden;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      font-weight: 500;
      line-height: var(--uiLineBodySm);
      font-variant-numeric: tabular-nums;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .goalObjectivePreview {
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

    .goalDetailChevron {
      flex-shrink: 0;
      color: var(--uiTextTertiary);
    }
  }

  .goalBarActions {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace4);

    .goalActionButton {
      white-space: nowrap;
    }
  }
}

@container goalStatusBar (max-width: 440px) {
  .goalStatusBar {
    .goalBarMain.compactPreview {
      .goalObjectivePreview {
        display: none;
      }
    }
  }
}

@container goalStatusBar (max-width: 360px) {
  .goalStatusBar {
    .goalBarMain {
      gap: var(--uiSpace6);
      padding: 0 var(--uiSpace4);

      .goalObjectivePreview {
        display: none;
      }
    }

    .goalBarActions {
      .goalActionButton:not(.iconOnly) {
        gap: var(--uiSpace4);
        padding: 0 var(--uiSpace8);
      }
    }
  }
}

@media (prefers-reduced-motion: reduce) {
  .goalStatusBar .goalBarMain {
    transition: none;
  }
}
</style>
