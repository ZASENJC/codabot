<template>
  <div
    class="progressBar"
    :class="[type, status, { indeterminate }]"
    :style="rootStyle"
    role="progressbar"
    aria-valuemin="0"
    aria-valuemax="100"
    :aria-valuenow="indeterminate ? undefined : Math.round(clampedPercentage)">
    <svg
      v-if="type === 'circle'"
      class="circleSvg"
      :width="circleSize"
      :height="circleSize"
      :viewBox="`0 0 ${circleSize} ${circleSize}`"
      aria-hidden="true">
      <circle
        class="circleTrack"
        :cx="circleCenter"
        :cy="circleCenter"
        :r="circleRadius"
        fill="none"
        :stroke-width="circleStroke" />
      <circle
        class="circleValue"
        :cx="circleCenter"
        :cy="circleCenter"
        :r="circleRadius"
        fill="none"
        :stroke-width="circleStroke"
        :stroke-dasharray="circleCircumference"
        :stroke-dashoffset="circleDashOffset"
        :stroke-opacity="clampedPercentage > 0 ? 1 : 0"
        stroke-linecap="round" />
    </svg>
    <template v-else>
      <div class="progressTrack" :style="trackStyle">
        <div class="progressFill" :style="fillStyle" />
      </div>
      <span v-if="showText && !indeterminate" class="progressText">{{ Math.round(clampedPercentage) }}%</span>
    </template>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";

const props = withDefaults(defineProps<{
  percentage?: number;
  type?: "line" | "circle";
  status?: "success" | "exception";
  indeterminate?: boolean;
  showText?: boolean;
  strokeWidth?: number;
  width?: number;
  color?: string;
}>(), {
  percentage: 0,
  type: "line",
  indeterminate: false,
  showText: true,
});

const clampedPercentage = computed(() => {
  const value = Number.isFinite(props.percentage) ? props.percentage : 0;
  return Math.min(100, Math.max(0, value));
});

const rootStyle = computed(() => (props.color ? { "--progressColor": props.color } : undefined));
const trackStyle = computed(() => (props.strokeWidth ? { height: `${props.strokeWidth}px` } : undefined));
const fillStyle = computed(() => (props.indeterminate ? undefined : { width: `${clampedPercentage.value}%` }));

const circleSize = computed(() => props.width ?? 16);
const circleStroke = computed(() => props.strokeWidth ?? 2);
const circleCenter = computed(() => circleSize.value / 2);
const circleRadius = computed(() => Math.max(0, (circleSize.value - circleStroke.value) / 2));
const circleCircumference = computed(() => 2 * Math.PI * circleRadius.value);
const circleDashOffset = computed(() => circleCircumference.value * (1 - clampedPercentage.value / 100));
</script>

<style scoped lang="scss">
// 设计规范 §11.4（D69）：4px 全圆角，--uiAccent 填充 + fillStrong 空槽，无缝、无末端点；
// 数值推进走 Gentle；不定进度为 32% 宽的墨色段在槽内从左向右滑过（1.6s 一次）。
.progressBar {
  --progressColor: var(--uiAccent);
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;

  &.success {
    --progressColor: var(--uiSuccessIcon);

    .progressText {
      color: var(--uiSuccessText);
    }
  }

  &.exception {
    --progressColor: var(--uiDangerIcon);

    .progressText {
      color: var(--uiDangerText);
    }
  }

  &.circle {
    display: inline-flex;
    justify-content: center;
    width: auto;
    line-height: 1;
  }

  .progressTrack {
    position: relative;
    flex: 1;
    min-width: 0;
    height: 4px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillStrong);
    overflow: hidden;
  }

  .progressFill {
    height: 100%;
    border-radius: inherit;
    background: var(--progressColor);
    transition: width var(--uiDurationSpringGentle) var(--uiSpringGentle), background-color var(--uiDurationFast) var(--uiEaseStandard);
  }

  &.indeterminate .progressFill {
    position: absolute;
    top: 0;
    left: 0;
    width: 32%;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);
    animation: progressIndeterminate var(--uiDurationPulse) var(--uiEaseInOut) infinite;
  }

  .progressText {
    flex-shrink: 0;
    min-width: 36px;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    font-variant-numeric: tabular-nums;
    text-align: right;
    -webkit-user-select: none;
    user-select: none;
  }

  .circleSvg {
    display: block;
    transform: rotate(-90deg);
  }

  .circleTrack {
    stroke: var(--uiFillStrong);
  }

  .circleValue {
    stroke: var(--progressColor);
    transition: stroke-dashoffset var(--uiDurationSpringGentle) var(--uiSpringGentle), stroke var(--uiDurationFast) var(--uiEaseStandard), stroke-opacity var(--uiDurationFast) var(--uiEaseStandard);
  }

  @media (prefers-reduced-motion: reduce) {
    .progressFill,
    .circleValue {
      transition: none;
    }

    &.indeterminate .progressFill {
      left: 34%;
      animation: none;
    }
  }
}

@keyframes progressIndeterminate {
  0% {
    transform: translateX(-100%);
  }

  100% {
    // 32% 宽的段要整段滑出右端：100 / 32 ≈ 3.125 个自身宽度。
    transform: translateX(312.5%);
  }
}
</style>
