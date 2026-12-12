<template>
  <modalDialog v-model="visible" class="workDialog goalDetailDialog" width="460px" alignCenter destroyOnClose>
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
          <span class="metricLabel">本段主会话生成尝试</span>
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
            <span class="resumeDesc">每次继续重新计算本段预算，最多 {{ goal.maxGoalRequests }} 次主会话生成尝试</span>
          </div>
          <numberInput
            v-model="resumeRounds"
            :min="1"
            :max="30"
            :step="1"
            :precision="0"
            size="small"
            :disabled="actionsDisabled || resumeDisabled"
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
          @click="onCancel">
          <icon-ban :size="16" aria-hidden="true" />
          <span>终止目标</span>
        </actionButton>
      </div>
      <actionButton variant="secondary" size="medium" compactTouch @click="visible = false">关闭</actionButton>
      <actionButton
        v-if="isRunning"
        variant="secondary"
        size="medium"
        compactTouch
        @click="onStop">
        <icon-player-stop-filled :size="14" aria-hidden="true" />
        <span>停止</span>
      </actionButton>
      <actionButton
        v-else-if="isPaused"
        variant="ink"
        size="medium"
        compactTouch
        :disabled="actionsDisabled || resumeDisabled"
        @click="onResume">
        <icon-player-play :size="16" aria-hidden="true" />
        <span>继续推进</span>
      </actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import {
  IconAlertOctagon,
  IconAlertTriangle,
  IconBan,
  IconCircleCheck,
  IconPlayerPlay,
  IconPlayerStopFilled,
  IconTarget,
} from "@tabler/icons-vue";
import type { SessionGoalSnapshot } from "@/components/agent/types";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import numberInput from "@/components/ui/numberInput.vue";
import {
  clampGoalRounds,
  goalPauseDescriptions,
  goalStatusLabel,
  goalSummaryHeading,
  isGoalTerminal,
} from "./goalDisplay";

const visible = defineModel<boolean>({ required: true });

const props = defineProps<{
  goal: SessionGoalSnapshot;
  cancelling?: boolean;
  actionsDisabled?: boolean;
  resumeDisabled?: boolean;
}>();

const emit = defineEmits<{
  stop: [];
  resume: [maxGoalRounds: number];
  cancel: [];
}>();

const resumeRounds = ref(clampGoalRounds(props.goal.maxGoalRounds));

watch(visible, open => {
  if (open) resumeRounds.value = clampGoalRounds(props.goal.maxGoalRounds);
});

watch(() => props.goal.maxGoalRounds, value => {
  if (!visible.value) resumeRounds.value = clampGoalRounds(value);
});

const isRunning = computed(() => Boolean(props.goal.running));
const isPaused = computed(() => !isRunning.value && !isGoalTerminal(props.goal));
const statusLabel = computed(() => goalStatusLabel(props.goal));
const summaryHeading = computed(() => goalSummaryHeading(props.goal));

const pauseDescription = computed(() => {
  if (isPaused.value && props.resumeDisabled) return "请先核实中断的操作再继续。终止目标后仍需核实这些操作。";
  if (!isPaused.value || !props.goal.pauseReason) return "";
  return goalPauseDescriptions[props.goal.pauseReason];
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

function onStop() {
  visible.value = false;
  emit("stop");
}

function onResume() {
  const rounds = clampGoalRounds(resumeRounds.value);
  visible.value = false;
  emit("resume", rounds);
}

function onCancel() {
  visible.value = false;
  emit("cancel");
}
</script>

<style scoped lang="scss">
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
</style>
