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
        <icon-loader-2 v-if="loading" class="loadingIcon" :size="size === 'small' ? 10 : 12" />
      </span>
    </span>
  </button>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconLoader2 } from "@tabler/icons-vue";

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
    background: var(--uiBrandTintStrong);
  }

  &.checked:focus-visible:not(:disabled) .switchTrack {
    background: var(--uiBrandFillPressed);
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
    color: var(--uiTextOnBrand);
    transform: scale(0.75);
    transition: transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy), background-color var(--uiDurationFast) var(--uiEaseStandard);
  }

  &.loading .switchThumb {
    transform: scale(1);
  }

  &.checked {
    .switchTrack {
      background: var(--uiBrand);
      box-shadow: none;
    }

    .switchThumb {
      background: var(--uiTextOnBrand);
      color: var(--uiBrand);
      transform: translateX(var(--thumbTravel));
    }
  }

  .loadingIcon {
    flex-shrink: 0;
    animation: toggleSwitchSpin 1s linear infinite;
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

    .loadingIcon {
      animation: none;
    }
  }
}

@keyframes toggleSwitchSpin {
  to {
    transform: rotate(1turn);
  }
}
</style>
