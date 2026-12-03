<template>
  <div
    ref="groupRef"
    class="segmentedRadio"
    :class="{ block, hasThumb: thumbReady }"
    role="radiogroup"
    :aria-disabled="disabled || undefined">
    <span
      v-if="thumbReady"
      class="segmentThumb"
      :class="{ animate: thumbAnimated }"
      :style="thumbStyle"
      aria-hidden="true" />
    <button
      v-for="(option, index) in options"
      :key="String(option.value)"
      :ref="el => setButtonRef(el, option.value)"
      type="button"
      class="segmentItem"
      :class="{ active: option.value === modelValue }"
      role="radio"
      :aria-checked="option.value === modelValue"
      :disabled="isOptionDisabled(option)"
      :tabindex="tabIndexFor(index)"
      @click="selectOption(option)"
      @keydown="onKeydown($event, index)">
      <slot name="option" :option="option" :active="option.value === modelValue">{{ option.label }}</slot>
    </button>
  </div>
</template>

<script lang="ts">
export interface SegmentedRadioOption<T extends string | number = string> {
  value: T;
  label: string;
  disabled?: boolean;
}
</script>

<script setup lang="ts" generic="T extends string | number = string, O extends SegmentedRadioOption<T> = SegmentedRadioOption<T>">
import { computed, onBeforeUnmount, onMounted, ref, watch, type ComponentPublicInstance, type CSSProperties } from "vue";

const props = withDefaults(defineProps<{
  modelValue: T;
  options: readonly O[];
  disabled?: boolean;
  block?: boolean;
}>(), {
  disabled: false,
  block: false,
});

defineSlots<{
  option?: (props: { option: O; active: boolean }) => unknown;
}>();

const emit = defineEmits<{
  "update:modelValue": [value: T];
  change: [value: T];
}>();

const groupRef = ref<HTMLElement | null>(null);
const buttonRefs = new Map<T, HTMLButtonElement>();
const thumbRect = ref<{ x: number; width: number } | null>(null);
const thumbAnimated = ref(false);
const thumbReady = computed(() => thumbRect.value !== null);
const thumbStyle = computed<CSSProperties | undefined>(() => (
  thumbRect.value
    ? {
        width: `${thumbRect.value.width}px`,
        transform: `translate3d(${thumbRect.value.x}px, 0, 0)`,
      }
    : undefined
));

let resizeObserver: ResizeObserver | undefined;
let enableAnimFrame1: number | undefined;
let enableAnimFrame2: number | undefined;

function cancelAnimFrames() {
  if (typeof cancelAnimationFrame === "undefined") return;
  if (enableAnimFrame1 !== undefined) {
    cancelAnimationFrame(enableAnimFrame1);
    enableAnimFrame1 = undefined;
  }
  if (enableAnimFrame2 !== undefined) {
    cancelAnimationFrame(enableAnimFrame2);
    enableAnimFrame2 = undefined;
  }
}

function scheduleEnableAnimation() {
  cancelAnimFrames();
  if (typeof requestAnimationFrame === "undefined") {
    if (thumbRect.value) thumbAnimated.value = true;
    return;
  }
  enableAnimFrame1 = requestAnimationFrame(() => {
    enableAnimFrame1 = undefined;
    enableAnimFrame2 = requestAnimationFrame(() => {
      enableAnimFrame2 = undefined;
      if (thumbRect.value) thumbAnimated.value = true;
    });
  });
}

function measureThumb(allowAnimate = false) {
  const container = groupRef.value;
  const activeButton = buttonRefs.get(props.modelValue);
  if (!container || !activeButton || activeButton.offsetWidth <= 0) {
    cancelAnimFrames();
    thumbRect.value = null;
    thumbAnimated.value = false;
    return;
  }
  const nextX = activeButton.offsetLeft;
  const nextWidth = activeButton.offsetWidth;
  const prev = thumbRect.value;
  if (prev && prev.x === nextX && prev.width === nextWidth) {
    if (!thumbAnimated.value && allowAnimate) thumbAnimated.value = true;
    return;
  }
  if (allowAnimate && prev) {
    cancelAnimFrames();
    thumbAnimated.value = true;
    thumbRect.value = { x: nextX, width: nextWidth };
    return;
  }
  thumbAnimated.value = false;
  thumbRect.value = { x: nextX, width: nextWidth };
  scheduleEnableAnimation();
}

function setButtonRef(el: Element | ComponentPublicInstance | null, value: T) {
  if (el instanceof HTMLButtonElement) {
    buttonRefs.set(value, el);
  } else {
    buttonRefs.delete(value);
  }
}

function isOptionDisabled(option: O) {
  return Boolean(props.disabled || option.disabled);
}

const activeTabIndex = computed(() => {
  if (props.disabled) return -1;
  const selectedIndex = props.options.findIndex(option => option.value === props.modelValue && !option.disabled);
  if (selectedIndex >= 0) return selectedIndex;
  return props.options.findIndex(option => !option.disabled);
});

function tabIndexFor(index: number) {
  return index === activeTabIndex.value ? 0 : -1;
}

function selectOption(option: O) {
  if (isOptionDisabled(option)) return;
  if (option.value !== props.modelValue) {
    emit("update:modelValue", option.value);
    emit("change", option.value);
  }
}

function findEnabledIndex(start: number, step: 1 | -1) {
  const total = props.options.length;
  for (let offset = 1; offset <= total; offset++) {
    const candidate = (start + step * offset + total) % total;
    const option = props.options[candidate];
    if (option && !isOptionDisabled(option)) return candidate;
  }
  return -1;
}

function onKeydown(event: KeyboardEvent, index: number) {
  if (props.disabled || !props.options.length) return;
  let targetIndex = -1;
  if (event.key === "ArrowRight" || event.key === "ArrowDown") {
    targetIndex = findEnabledIndex(index, 1);
  } else if (event.key === "ArrowLeft" || event.key === "ArrowUp") {
    targetIndex = findEnabledIndex(index, -1);
  } else if (event.key === "Home") {
    targetIndex = props.options.findIndex(option => !isOptionDisabled(option));
  } else if (event.key === "End") {
    for (let i = props.options.length - 1; i >= 0; i--) {
      const option = props.options[i];
      if (option && !isOptionDisabled(option)) {
        targetIndex = i;
        break;
      }
    }
  } else {
    return;
  }
  if (targetIndex < 0) return;
  event.preventDefault();
  const targetOption = props.options[targetIndex];
  if (!targetOption) return;
  selectOption(targetOption);
  buttonRefs.get(targetOption.value)?.focus();
}

watch(
  () => props.modelValue,
  () => measureThumb(true),
  { flush: "post" },
);

watch(
  [() => props.options, () => props.block],
  () => measureThumb(false),
  { flush: "post" },
);

onMounted(() => {
  measureThumb(false);
  if (typeof ResizeObserver !== "undefined" && groupRef.value) {
    resizeObserver = new ResizeObserver(() => measureThumb(false));
    resizeObserver.observe(groupRef.value);
  }
});

onBeforeUnmount(() => {
  cancelAnimFrames();
  resizeObserver?.disconnect();
  resizeObserver = undefined;
});
</script>

<style scoped lang="scss">
.segmentedRadio {
  position: relative;
  isolation: isolate;
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace2);
  box-sizing: border-box;
  height: 32px;
  padding: var(--uiSpace2);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);

  &.block {
    display: flex;
    width: 100%;

    .segmentItem {
      flex: 1 1 0;
      min-width: 0;
    }
  }

  .segmentThumb {
    position: absolute;
    top: var(--uiSpace2);
    bottom: var(--uiSpace2);
    left: 0;
    z-index: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
    pointer-events: none;

    &.animate {
      transition:
        transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy),
        width var(--uiDurationSpringSnappy) var(--uiSpringSnappy);
    }
  }

  .segmentItem {
    position: relative;
    z-index: 1;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: 1 0 auto;
    box-sizing: border-box;
    height: 100%;
    margin: 0;
    padding: 0 var(--uiSpace12);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    font: inherit;
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    line-height: var(--uiLineBodySm);
    white-space: nowrap;
    cursor: pointer;
    -webkit-user-select: none;
    user-select: none;
    touch-action: manipulation;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(:disabled):not(.active) {
      color: var(--uiTextPrimary);
    }

    &.active {
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiBrandTintStrong);
      box-shadow: none;
      color: var(--uiTextPrimary);
    }

    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }

    @media (max-width: 640px), (pointer: coarse) {
      &::before {
        position: absolute;
        top: 50%;
        left: 50%;
        width: 100%;
        height: max(100%, 44px);
        transform: translate(-50%, -50%);
        content: "";
      }
    }
  }

  &:not(.hasThumb) .segmentItem.active:not(:focus-visible) {
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
  }

  @media (prefers-reduced-motion: reduce) {
    .segmentThumb.animate,
    .segmentItem {
      transition: none;
    }
  }
}

:global(html.dark) .segmentedRadio {
  .segmentThumb {
    background: var(--uiFillStrong);
    box-shadow: var(--uiSurfaceRim);
  }

  &:not(.hasThumb) .segmentItem.active:not(:focus-visible) {
    background: var(--uiFillStrong);
    box-shadow: var(--uiSurfaceRim);
  }
}

:global([data-density="dense"]) .segmentedRadio {
  height: 28px;

  .segmentItem {
    padding: 0 var(--uiSpace10);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }
}
</style>
