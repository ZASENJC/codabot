<template>
  <div
    class="rangeSlider"
    :class="[rootClass, sizeClass, toneClass, { disabled }]"
    :style="rootStyle">
    <input
      v-bind="inputAttrs"
      type="range"
      class="nativeRange"
      :min="min"
      :max="nativeMax"
      :step="step"
      :value="nativeValue"
      :aria-valuenow="clampedValue"
      :aria-valuemin="min"
      :aria-valuemax="max"
      :disabled="disabled"
      @input="onInput"
      @change="onChange" />
    <div class="sliderVisual" aria-hidden="true">
      <div class="sliderTrack">
        <div class="sliderFill" :style="{ width: `${percent}%` }" />
        <span
          v-for="(stop, index) in stops"
          :key="index"
          class="sliderStop"
          :style="{ left: `${stop}%` }" />
      </div>
      <span class="sliderThumb" :style="{ left: `${percent}%` }" />
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, useAttrs, type StyleValue } from "vue";

defineOptions({ inheritAttrs: false });

const props = withDefaults(defineProps<{
  modelValue: number;
  min?: number;
  max?: number;
  step?: number;
  disabled?: boolean;
  showStops?: boolean;
  size?: "default" | "small";
  tone?: "brand" | "neutral";
}>(), {
  min: 0,
  max: 100,
  step: 1,
  disabled: false,
  showStops: false,
  size: "default",
  tone: "brand",
});

const emit = defineEmits<{
  "update:modelValue": [value: number];
  change: [value: number];
}>();

const attrs = useAttrs();
const rootClass = computed(() => attrs.class);
const rootStyle = computed(() => attrs.style as StyleValue);
const inputAttrs = computed(() => {
  const { class: _class, style: _style, ...rest } = attrs;
  return rest;
});

const sizeClass = computed(() => (props.size === "small" ? "small" : undefined));
const toneClass = computed(() => (props.tone === "neutral" ? "neutral" : undefined));

const clampedValue = computed(() => {
  if (props.max <= props.min) return props.min;
  const value = Number.isFinite(props.modelValue) ? props.modelValue : props.min;
  return Math.min(props.max, Math.max(props.min, value));
});

function decimalPlaces(value: number) {
  if (!Number.isFinite(value)) return 0;
  const text = value.toString().toLowerCase();
  const [mantissa, expPart] = text.split("e");
  const fracLength = mantissa?.split(".")[1]?.length ?? 0;
  const exp = expPart ? Number(expPart) : 0;
  return Math.max(0, fracLength - exp);
}

const nativeMax = computed(() => {
  if (props.step <= 0 || props.max <= props.min) return props.max;
  const steps = (props.max - props.min) / props.step;
  if (Math.abs(steps - Math.round(steps)) <= 1e-9) return props.max;
  const raw = props.min + Math.ceil(steps - 1e-9) * props.step;
  const digits = Math.min(Math.max(decimalPlaces(props.min), decimalPlaces(props.step)), 12);
  return Number(raw.toFixed(digits));
});

const nativeValue = computed(() => (
  props.max > props.min && clampedValue.value >= props.max ? nativeMax.value : clampedValue.value
));

const percent = computed(() => {
  if (props.max <= props.min) return 0;
  return ((clampedValue.value - props.min) / (props.max - props.min)) * 100;
});

const stops = computed<number[]>(() => {
  if (!props.showStops || props.step <= 0 || props.max <= props.min) return [];
  const span = props.max - props.min;
  const count = Math.floor(span / props.step) - 1;
  if (count <= 0 || count > 50) return [];
  const result: number[] = [];
  for (let i = 1; i <= count; i++) {
    const ratio = (i * props.step) / span;
    if (ratio > 0 && ratio < 1) result.push(ratio * 100);
  }
  return result;
});

function normalizeValue(raw: number) {
  if (!Number.isFinite(raw) || props.max <= props.min) return props.min;
  if (raw >= props.max || Math.abs(raw - nativeMax.value) <= 1e-9) return props.max;
  return Math.min(props.max, Math.max(props.min, raw));
}

function onInput(event: Event) {
  if (props.disabled) return;
  emit("update:modelValue", normalizeValue(Number((event.target as HTMLInputElement).value)));
}

function onChange(event: Event) {
  if (props.disabled) return;
  emit("change", normalizeValue(Number((event.target as HTMLInputElement).value)));
}
</script>

<style scoped lang="scss">
.rangeSlider {
  --trackH: 4px;
  --trackBg: var(--uiFillStrong);
  --fillBg: var(--uiBrand);
  --thumbSize: 16px;

  position: relative;
  display: flex;
  align-items: center;
  width: 100%;
  height: 32px;
  box-sizing: border-box;
  // 两端预留半个圆钮宽度，确保圆钮在 0% / 100% 端点不被容器裁切且与原生 range 拇指对齐。
  padding-inline: calc(var(--thumbSize) / 2);
  border-radius: var(--uiRadiusFull);
  -webkit-user-select: none;
  user-select: none;
  touch-action: pan-y;

  &.small {
    --trackH: 3px;
    --trackBg: var(--uiFillDefault);
    --thumbSize: 12px;
    height: 18px;
  }

  &.neutral {
    --fillBg: var(--uiTextPrimary);
  }

  &.disabled {
    opacity: 0.4;
    cursor: not-allowed;

    .nativeRange {
      cursor: not-allowed;
    }
  }

  .nativeRange {
    position: absolute;
    inset: 0;
    z-index: 1;
    width: 100%;
    height: 100%;
    margin: 0;
    padding: 0;
    opacity: 0;
    cursor: pointer;
    appearance: none;

    &::-webkit-slider-thumb {
      appearance: none;
      width: var(--thumbSize);
      height: var(--thumbSize);
    }

    &::-moz-range-thumb {
      width: var(--thumbSize);
      height: var(--thumbSize);
      border: 0;
    }

    &:focus-visible {
      outline: none;
    }

    &:focus-visible + .sliderVisual::before {
      opacity: 1;
    }
  }

  .sliderVisual {
    position: relative;
    display: flex;
    align-items: center;
    width: 100%;
    height: 100%;
    pointer-events: none;

    // 键盘焦点底板（D15：只改底板，不画外框）。
    &::before {
      position: absolute;
      inset-block: 0;
      inset-inline: calc(var(--thumbSize) / -2);
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrandTintStrong);
      opacity: 0;
      content: "";
      transition: opacity var(--uiDurationFast) var(--uiEaseStandard);
    }

    .sliderTrack {
      position: relative;
      width: 100%;
      height: var(--trackH);
      border-radius: var(--uiRadiusFull);
      background: var(--trackBg);
    }

    .sliderFill {
      position: absolute;
      inset-block: 0;
      left: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--fillBg);
    }

    .sliderStop {
      position: absolute;
      top: 50%;
      width: var(--trackH);
      height: var(--trackH);
      border-radius: var(--uiRadiusFull);
      background: var(--uiTextTertiary);
      transform: translate(-50%, -50%);
    }

    .sliderThumb {
      position: absolute;
      top: 50%;
      width: var(--thumbSize);
      height: var(--thumbSize);
      border-radius: var(--uiRadiusFull);
      background: var(--uiBgFixedWhite);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
      transform: translate(-50%, -50%);
      transition: transform var(--uiDurationInstant) var(--uiEaseStandard);
    }
  }

  @media (max-width: 640px), (pointer: coarse) {
    --thumbSize: 20px;
    height: 44px;

    &.small {
      --thumbSize: 20px;
      height: 44px;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .sliderVisual::before,
    .sliderVisual .sliderThumb {
      transition: none;
    }
  }
}
</style>
