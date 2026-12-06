<template>
  <button
    type="button"
    class="toggleSwitch"
    :class="[sizeClass, { checked: modelValue, loading }]"
    role="switch"
    :aria-checked="modelValue"
    :aria-busy="loading || undefined"
    :disabled="disabled || loading"
    @click="toggle">
    <span class="switchTrack" aria-hidden="true">
      <span class="switchThumb">
        <spinnerIcon v-if="loading" class="loadingIcon" :size="size === 'small' ? 10 : 12" />
      </span>
    </span>
  </button>
</template>

<script setup lang="ts">
import { computed } from "vue";
import spinnerIcon from "./spinnerIcon.vue";

const props = withDefaults(defineProps<{
  modelValue?: boolean;
  disabled?: boolean;
  loading?: boolean;
  size?: "default" | "small";
}>(), {
  modelValue: false,
  disabled: false,
  loading: false,
  size: "default",
});

const emit = defineEmits<{
  "update:modelValue": [value: boolean];
  change: [value: boolean];
}>();

const sizeClass = computed(() => (props.size === "small" ? "small" : undefined));

function toggle() {
  if (props.disabled || props.loading) return;
  const next = !props.modelValue;
  emit("update:modelValue", next);
  emit("change", next);
}
</script>

<style scoped lang="scss">
// 设计规范 §11.4（D69）：开关形制保持现状，只把开启色换成墨色强调 --uiAccent / --uiOnAccent。
.toggleSwitch {
  --trackW: 36px;
  --trackH: 20px;
  --thumbSize: 16px;
  --thumbTravel: 16px;

  position: relative;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: none;
  margin: 0;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  cursor: pointer;
  -webkit-user-select: none;
  user-select: none;
  touch-action: manipulation;

  &.small {
    --trackW: 30px;
    --trackH: 17px;
    --thumbSize: 13px;
    --thumbTravel: 13px;
  }

  &:focus-visible {
    outline: none;
  }

  &:focus-visible:not(:disabled) .switchTrack {
    background: linear-gradient(var(--uiFocusPlate), var(--uiFocusPlate)), var(--uiFillStrong);
  }

  &.checked:focus-visible:not(:disabled) .switchTrack {
    background: color-mix(in srgb, var(--uiOnAccent) var(--uiStateFocus), var(--uiAccent));
    box-shadow: none;
  }

  &:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .switchTrack {
    box-sizing: border-box;
    display: flex;
    align-items: center;
    width: var(--trackW);
    height: var(--trackH);
    padding: var(--uiSpace2);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillStrong);
    box-shadow: inset 0 0 0 1.5px var(--uiBorderControl);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationFast) var(--uiEaseStandard);
  }

  .switchThumb {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: var(--thumbSize);
    height: var(--thumbSize);
    border-radius: var(--uiRadiusFull);
    background: var(--uiBorderControl);
    color: var(--uiOnAccent);
    transform: scale(0.75);
    transition: transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy), background-color var(--uiDurationFast) var(--uiEaseStandard);
  }

  &.loading .switchThumb {
    transform: scale(1);
  }

  &.checked {
    .switchTrack {
      background: var(--uiAccent);
      box-shadow: none;
    }

    .switchThumb {
      background: var(--uiOnAccent);
      color: var(--uiAccent);
      transform: translateX(var(--thumbTravel));
    }
  }

  .loadingIcon {
    flex-shrink: 0;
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
    .switchTrack,
    .switchThumb {
      transition: none;
    }
  }
}
</style>
