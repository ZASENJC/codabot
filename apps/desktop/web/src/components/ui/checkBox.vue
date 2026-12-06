<template>
  <label
    class="checkBox"
    :class="[rootClass, { checked: modelValue, disabled }]"
    :style="rootStyle">
    <input
      v-bind="inputAttrs"
      type="checkbox"
      class="nativeInput"
      :checked="modelValue"
      :disabled="disabled"
      @change="onChange" />
    <span class="box" aria-hidden="true">
      <svg class="checkMark" viewBox="0 0 24 24" fill="none" aria-hidden="true">
        <path d="M5 12.5l4.5 4.5L19 7.5" pathLength="1" />
      </svg>
    </span>
    <span v-if="$slots.default" class="labelText"><slot /></span>
  </label>
</template>

<script setup lang="ts">
import { computed, useAttrs, type StyleValue } from "vue";

defineOptions({ inheritAttrs: false });

const props = withDefaults(defineProps<{
  modelValue?: boolean;
  disabled?: boolean;
}>(), {
  modelValue: false,
  disabled: false,
});

const emit = defineEmits<{
  "update:modelValue": [value: boolean];
  change: [value: boolean];
}>();

const attrs = useAttrs();
const rootClass = computed(() => attrs.class);
const rootStyle = computed(() => attrs.style as StyleValue);
const inputAttrs = computed(() => {
  const { class: _class, style: _style, ...rest } = attrs;
  return rest;
});

function onChange(event: Event) {
  if (props.disabled) return;
  const next = (event.target as HTMLInputElement).checked;
  emit("update:modelValue", next);
  emit("change", next);
}
</script>

<style scoped lang="scss">
.checkBox {
  position: relative;
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-height: 20px;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  cursor: pointer;
  -webkit-user-select: none;
  user-select: none;
  touch-action: manipulation;

  &.disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .nativeInput {
    position: absolute;
    width: 1px;
    height: 1px;
    margin: -1px;
    padding: 0;
    border: 0;
    outline: none;
    overflow: hidden;
    clip: rect(0 0 0 0);
    clip-path: inset(50%);
    white-space: nowrap;

    &:focus-visible + .box {
      background: var(--uiFocusPlate);
    }
  }

  .box {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    width: 18px;
    height: 18px;
    // 设计规范 §6 / §11.4 唯一允许的 5px 圆角例外。
    border-radius: 5px;
    background: transparent;
    box-shadow: inset 0 0 0 2px var(--uiBorderControl);
    color: var(--uiOnAccent);
    transition: background-color var(--uiDurationInstant) var(--uiEaseStandard), box-shadow var(--uiDurationInstant) var(--uiEaseStandard);
  }

  // 对勾以描边动画画出（§11.4，200ms）；取消勾选时直接收起。
  .checkMark {
    width: 14px;
    height: 14px;

    path {
      stroke: currentColor;
      stroke-width: 2.75;
      stroke-linecap: round;
      stroke-linejoin: round;
      stroke-dasharray: 1;
      stroke-dashoffset: 1;
    }
  }

  &.checked {
    .box {
      background: var(--uiAccent);
      box-shadow: none;
    }

    .checkMark path {
      stroke-dashoffset: 0;
      transition: stroke-dashoffset var(--uiDurationBase) var(--uiEaseOutExpo);
    }

    .nativeInput:focus-visible + .box {
      background: color-mix(in srgb, var(--uiOnAccent) var(--uiStateFocus), var(--uiAccent));
    }
  }

  .labelText {
    min-width: 0;
  }

  @media (max-width: 640px), (pointer: coarse) {
    &::before {
      position: absolute;
      top: 50%;
      left: 50%;
      width: max(100%, 44px);
      height: max(100%, 44px);
      transform: translate(-50%, -50%);
      content: "";
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .box,
    &.checked .checkMark path {
      transition: none;
    }
  }
}
</style>
