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
      <icon-check v-if="modelValue" :size="12" stroke="2.5" aria-hidden="true" />
    </span>
    <span v-if="$slots.default" class="labelText"><slot /></span>
  </label>
</template>

<script setup lang="ts">
import { computed, useAttrs, type StyleValue } from "vue";
import { IconCheck } from "@tabler/icons-vue";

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
      background: var(--uiBrandTintStrong);
    }
  }

  .box {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    width: 16px;
    height: 16px;
    // 设计规范 §6 / §11.4 唯一允许的 4px 圆角例外。
    border-radius: 4px;
    background: transparent;
    box-shadow: inset 0 0 0 1.5px var(--uiBorderControl);
    color: var(--uiTextOnBrand);
    transition: background-color var(--uiDurationInstant) var(--uiEaseStandard), box-shadow var(--uiDurationInstant) var(--uiEaseStandard);
  }

  &.checked {
    .box {
      background: var(--uiBrand);
      box-shadow: none;
    }

    .nativeInput:focus-visible + .box {
      background: var(--uiBrandFillPressed);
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
    .box {
      transition: none;
    }
  }
}
</style>
