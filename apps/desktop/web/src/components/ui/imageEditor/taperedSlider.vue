<template>
  <div
    ref="sliderRef"
    class="taperSliderWrap"
    role="slider"
    tabindex="0"
    :aria-label="ariaLabel"
    :aria-valuemin="min"
    :aria-valuemax="max"
    :aria-valuenow="modelValue"
    :aria-disabled="disabled || undefined"
    :title="`${ariaLabel}：${modelValue}`"
    @pointerdown="onPointerDown"
    @keydown="onKeydown">
    <svg class="taperSliderSvg" viewBox="0 0 24 156" fill="none" aria-hidden="true">
      <defs>
        <clipPath :id="clipId">
          <path d="M6 7 C6 3.5 8.7 1 12 1 C15.3 1 18 3.5 18 7 L13.4 153 C13.2 154.6 10.8 154.6 10.6 153 Z" />
        </clipPath>
      </defs>
      <rect x="0" y="0" width="24" height="156" class="taperTrackBg" :clip-path="`url(#${clipId})`" />
      <rect x="0" :y="thumbY" width="24" :height="Math.max(0, 156 - thumbY)" class="taperTrackFill" :clip-path="`url(#${clipId})`" />
    </svg>
    <div class="taperThumb" :style="{ top: `${thumbY}px` }" />
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";

const props = withDefaults(defineProps<{
  modelValue: number;
  min?: number;
  max?: number;
  step?: number;
  disabled?: boolean;
  ariaLabel?: string;
}>(), {
  min: 8,
  max: 84,
  step: 2,
  disabled: false,
  ariaLabel: "画笔大小",
});

const emit = defineEmits<{ "update:modelValue": [value: number] }>();
const sliderRef = ref<HTMLElement>();
const clipId = `taperClip-${Math.random().toString(36).slice(2, 9)}`;

const thumbY = computed(() => {
  const span = Math.max(1, props.max - props.min);
  const norm = Math.max(0, Math.min(1, (props.modelValue - props.min) / span));
  return Number((148 - norm * 138).toFixed(1));
});

function updateFromClientY(clientY: number) {
  const el = sliderRef.value;
  if (!el) return;
  const rect = el.getBoundingClientRect();
  const rel = Math.max(0, Math.min(1, (clientY - rect.top - 10) / Math.max(1, rect.height - 18)));
  const raw = props.max - rel * (props.max - props.min);
  const snapped = Math.round(raw / props.step) * props.step;
  emit("update:modelValue", Math.max(props.min, Math.min(props.max, snapped)));
}

function onPointerDown(event: PointerEvent) {
  if (props.disabled || event.button !== 0) return;
  const el = sliderRef.value;
  if (!el) return;
  el.setPointerCapture(event.pointerId);
  updateFromClientY(event.clientY);
  const onMove = (moveEvent: PointerEvent) => updateFromClientY(moveEvent.clientY);
  const onUp = () => {
    el.removeEventListener("pointermove", onMove);
    el.removeEventListener("pointerup", onUp);
    el.removeEventListener("pointercancel", onUp);
  };
  el.addEventListener("pointermove", onMove);
  el.addEventListener("pointerup", onUp);
  el.addEventListener("pointercancel", onUp);
}

function onKeydown(event: KeyboardEvent) {
  if (props.disabled) return;
  if (event.key === "ArrowUp" || event.key === "ArrowRight") {
    event.preventDefault();
    emit("update:modelValue", Math.min(props.max, props.modelValue + props.step));
  } else if (event.key === "ArrowDown" || event.key === "ArrowLeft") {
    event.preventDefault();
    emit("update:modelValue", Math.max(props.min, props.modelValue - props.step));
  }
}
</script>

<style scoped lang="scss">
.taperSliderWrap {
  position: relative;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 36px;
  height: 156px;
  cursor: ns-resize;
  touch-action: none;
  border-radius: var(--uiRadiusFull);

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  &[aria-disabled="true"] {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .taperSliderSvg {
    width: 24px;
    height: 156px;
    overflow: visible;
    pointer-events: none;

    .taperTrackBg {
      fill: rgba(255, 255, 255, 0.22);
    }

    .taperTrackFill {
      fill: var(--uiBgFixedWhite);
    }
  }

  .taperThumb {
    position: absolute;
    left: 50%;
    width: 18px;
    height: 18px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBgFixedWhite);
    box-shadow: var(--uiShadowKnob);
    transform: translate(-50%, -50%);
    pointer-events: none;
    transition: transform 120ms var(--uiEaseStandard);
  }

  &:active .taperThumb {
    transform: translate(-50%, -50%) scale(1.16);
  }

  @media (prefers-reduced-motion: reduce) {
    .taperThumb {
      transition: none;
    }
  }
}
</style>
