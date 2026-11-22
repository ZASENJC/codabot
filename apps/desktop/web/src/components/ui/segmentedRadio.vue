<template>
  <div class="segmentedRadio" :class="{ block }" role="radiogroup" :aria-disabled="disabled || undefined">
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
import { computed, type ComponentPublicInstance } from "vue";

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

const buttonRefs = new Map<T, HTMLButtonElement>();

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
</script>

<style scoped lang="scss">
.segmentedRadio {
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

  .segmentItem {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: 1 0 auto;
    box-sizing: border-box;
    height: 28px;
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
    touch-action: manipulation;
    transition: background-color var(--uiDurationInstant) var(--uiEaseStandard), color var(--uiDurationInstant) var(--uiEaseStandard), box-shadow var(--uiDurationInstant) var(--uiEaseStandard);

    &:hover:not(:disabled):not(.active) {
      color: var(--uiTextPrimary);
    }

    &.active {
      background: var(--uiBgElevated);
      box-shadow: var(--uiShadowFloat);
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

    @media (prefers-reduced-motion: reduce) {
      transition: none;
    }
  }
}

:global(html.dark) .segmentedRadio .segmentItem.active:not(:focus-visible) {
  background: var(--uiFillStrong);
  box-shadow: none;
}
</style>
