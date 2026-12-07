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
          :disabled="actionsDisabled"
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

    <modalDialog v-model="detailOpen" class="workDialog goalDetailDialog" width="460px" alignCenter destroyOnClose>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" :data-tone="badgeTone">
          <component :is="badgeIcon" aria-hidden="true" />
        </span>
        <span :id="titleId" :class="titleClass">{{ statusLabel }}</span>
      </template>

      <div class="goalDetailBody">
        <section class="detailSection">
          <div class="detailLabel">会话目标</div>
          <div class="detailObjective">{{ goal.objective }}</div>
        </section>

        <section class="detailMetrics" aria-label="本段推进用量">
          <div class="metricItem">
            <span class="metricLabel">本段轮次</span>
            <span class="metricValue">{{ goal.segmentRounds }} / {{ goal.maxGoalRounds }}</span>
          </div>
          <div class="metricItem">
            <span class="metricLabel">本段请求</span>
            <span class="metricValue">{{ goal.segmentRequests }} / {{ goal.maxGoalRequests }}</span>
          </div>
          <div class="metricItem">
            <span class="metricLabel">累计续跑</span>
            <span class="metricValue">{{ goal.totalRounds }} 轮</span>
          </div>
        </section>

        <section v-if="pauseDescription || goal.summary" class="detailSection">
          <div class="detailLabel">{{ summaryHeading }}</div>
          <p v-if="pauseDescription" class="detailHint">{{ pauseDescription }}</p>
          <div v-if="goal.summary" class="detailSummary">{{ goal.summary }}</div>
        </section>

        <section v-if="isPaused" class="detailResumeSection">
          <div class="resumeRow">
            <div class="resumeText">
              <span class="resumeTitle">继续本段最多轮数</span>
              <span class="resumeDesc">每次继续重新计算本段预算，最多 {{ goal.maxGoalRequests }} 次模型请求</span>
            </div>
            <numberInput
              v-model="resumeRounds"
              :min="1"
              :max="30"
              :step="1"
              :precision="0"
              size="small"
              :disabled="actionsDisabled"
              aria-label="继续本段最多续跑轮数" />
          </div>
        </section>
      </div>

      <template #footer>
        <div v-if="isPaused" class="workDialogFooterStart">
          <actionButton
            variant="danger"
            size="medium"
            compactTouch
            :loading="cancelling"
            :disabled="actionsDisabled"
            @click="onCancelFromDetail">
            <icon-ban :size="16" aria-hidden="true" />
            <span>终止目标</span>
          </actionButton>
        </div>
        <actionButton variant="secondary" size="medium" compactTouch @click="detailOpen = false">关闭</actionButton>
        <actionButton
          v-if="isRunning"
          variant="secondary"
          size="medium"
          compactTouch
          @click="onStopFromDetail">
          <icon-player-stop-filled :size="14" aria-hidden="true" />
          <span>停止</span>
        </actionButton>
        <actionButton
          v-else-if="isPaused"
          variant="ink"
          size="medium"
          compactTouch
          :disabled="actionsDisabled"
          @click="onResumeFromDetail">
          <icon-player-play :size="16" aria-hidden="true" />
          <span>继续推进</span>
        </actionButton>
      </template>
    </modalDialog>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import {
  IconAlertOctagon,
  IconAlertTriangle,
  IconBan,
  IconChevronRight,
  IconCircleCheck,
  IconPlayerPlay,
  IconPlayerStopFilled,
  IconTarget,
  IconX,
} from "@tabler/icons-vue";
import type { GoalPauseReason, SessionGoalSnapshot } from "@/components/agent/types";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import numberInput from "@/components/ui/numberInput.vue";
import thinkingOrb from "@/components/ui/thinkingOrb.vue";

const props = defineProps<{
  goal: SessionGoalSnapshot;
  busy?: boolean;
  cancelling?: boolean;
  disabled?: boolean;
}>();

const emit = defineEmits<{
  stop: [];
  resume: [maxGoalRounds: number];
  cancel: [];
  dismiss: [];
}>();

const detailOpen = ref(false);
const resumeRounds = ref(clampGoalRounds(props.goal.maxGoalRounds));

function clampGoalRounds(value: number | undefined): number {
  const numeric = Number(value);
  if (!Number.isFinite(numeric)) return 8;
  return Math.min(30, Math.max(1, Math.round(numeric)));
}

watch(() => props.goal.maxGoalRounds, value => {
  if (!detailOpen.value) resumeRounds.value = clampGoalRounds(value);
});

const isRunning = computed(() => Boolean(props.goal.running));
const isTerminal = computed(() =>
  props.goal.status === "completed" || props.goal.status === "blocked" || props.goal.status === "cancelled",
);
const isPaused = computed(() => !isRunning.value && !isTerminal.value);
const actionsDisabled = computed(() => Boolean(props.disabled || props.busy || props.cancelling));

const displayStatus = computed(() => (isRunning.value ? "running" : props.goal.status));

const statusTone = computed<"warning" | "success" | "danger" | "neutral">(() => {
  if (props.goal.status === "completed") return "success";
  if (props.goal.status === "blocked") return "danger";
  if (props.goal.status === "cancelled") return "neutral";
  return "warning";
});

const badgeTone = computed<"brand" | "warning" | "success" | "danger" | undefined>(() => {
  if (isRunning.value) return "brand";
  if (props.goal.status === "completed") return "success";
  if (props.goal.status === "blocked") return "danger";
  if (props.goal.status === "cancelled") return undefined;
  return "warning";
});

const badgeIcon = computed(() => {
  if (isRunning.value) return IconTarget;
  if (props.goal.status === "completed") return IconCircleCheck;
  if (props.goal.status === "blocked") return IconAlertOctagon;
  if (props.goal.status === "cancelled") return IconBan;
  return IconAlertTriangle;
});

const pauseShortLabels: Record<GoalPauseReason, string> = {
  maxRoundsReached: "目标已暂停 · 已达轮数上限",
  requestBudgetReached: "目标已暂停 · 已达请求上限",
  noProgress: "目标已暂停 · 连续空转",
  turnError: "目标已暂停 · 本轮出错",
  ownerDenied: "目标已暂停 · 已拒绝授权",
  userStopped: "目标已暂停 · 已手动停止",
  pageDetached: "目标已暂停 · 页面已离开",
  interrupted: "上次运行已中断",
};

const pauseDescriptions: Record<GoalPauseReason, string> = {
  maxRoundsReached: "本段续跑已达到设定的轮数上限，如需继续推进可点击「继续」开启下一段。",
  requestBudgetReached: "本段续跑已达到模型请求次数上限，如需继续推进可点击「继续」开启下一段。",
  noProgress: "连续 3 轮未执行有效变更，已自动熔断暂停以避免空转消耗。",
  turnError: "本轮执行遇到错误，已暂停推进，不会自动重试。",
  ownerDenied: "本轮授权请求已被拒绝，当前轮收尾后已暂停。",
  userStopped: "已按你的操作停止推进，可随时继续或终止该目标。",
  pageDetached: "页面已断开，当前目标已暂停。",
  interrupted: "上次运行在应用关闭或重启时中断，不会自动续跑；可手动继续或终止。",
};

const statusLabel = computed(() => {
  if (isRunning.value) {
    return props.goal.segmentRounds > 0
      ? `目标推进中 · 第 ${props.goal.segmentRounds}/${props.goal.maxGoalRounds} 轮`
      : "目标推进中";
  }
  if (props.goal.status === "completed") return "目标已完成";
  if (props.goal.status === "blocked") return "目标受阻";
  if (props.goal.status === "cancelled") return "目标已终止";
  if (props.goal.pauseReason) return pauseShortLabels[props.goal.pauseReason];
  return "目标已暂停";
});

const pauseDescription = computed(() => {
  if (!isPaused.value || !props.goal.pauseReason) return "";
  return pauseDescriptions[props.goal.pauseReason];
});

const summaryHeading = computed(() => {
  if (props.goal.status === "completed") return "完成说明";
  if (props.goal.status === "blocked") return "受阻说明";
  if (props.goal.status === "cancelled") return "终止说明";
  return "暂停说明";
});

const objectivePreview = computed(() => props.goal.objective.replace(/\s+/g, " ").trim());

function openDetail() {
  resumeRounds.value = clampGoalRounds(props.goal.maxGoalRounds);
  detailOpen.value = true;
}

function onStopFromDetail() {
  detailOpen.value = false;
  emit("stop");
}

function onResumeFromDetail() {
  const rounds = clampGoalRounds(resumeRounds.value);
  detailOpen.value = false;
  emit("resume", rounds);
}

function onCancelFromDetail() {
  detailOpen.value = false;
  emit("cancel");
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

.goalDetailBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);

  .detailSection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);

    .detailLabel {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      font-weight: 500;
      line-height: var(--uiLineLabel);
    }

    .detailObjective,
    .detailSummary {
      max-height: 180px;
      overflow-y: auto;
      padding: var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      white-space: pre-wrap;
      overflow-wrap: anywhere;
    }

    .detailHint {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
    }
  }

  .detailMetrics {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--uiSpace8);

    .metricItem {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
      padding: var(--uiSpace10) var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);

      .metricLabel {
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
      }

      .metricValue {
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        font-weight: 600;
        line-height: var(--uiLineBodySm);
        font-variant-numeric: tabular-nums;
      }
    }
  }

  .detailResumeSection {
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .resumeRow {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace12);

      .resumeText {
        display: flex;
        flex: 1;
        flex-direction: column;
        gap: var(--uiSpace2);
        min-width: 0;

        .resumeTitle {
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBodySm);
          font-weight: 500;
          line-height: var(--uiLineBodySm);
        }

        .resumeDesc {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);
          font-variant-numeric: tabular-nums;
        }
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
