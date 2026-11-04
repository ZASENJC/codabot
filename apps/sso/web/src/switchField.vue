<template>
  <div class="switchField">
    <span class="switchLabel">{{ label }}</span>
    <button
      type="button"
      class="switchControl"
      :class="{ switchOn: modelValue }"
      role="switch"
      :aria-checked="modelValue"
      :aria-label="label"
      :disabled="disabled"
      @click="emit('update:modelValue', !modelValue)"
    >
      <span class="switchTrack" aria-hidden="true">
        <span class="switchThumb"></span>
      </span>
    </button>
  </div>
</template>

<script setup lang="ts">
defineProps<{
  label: string;
  modelValue: boolean;
  disabled?: boolean;
}>();

const emit = defineEmits<{
  "update:modelValue": [value: boolean];
}>();
</script>

<style lang="scss" scoped>
.switchField {
  min-height: 44px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace16);
}

.switchLabel {
  min-width: 0;
  color: var(--uiTextPrimary);
  font-size: 13px;
  line-height: 20px;
}

.switchControl {
  width: 44px;
  height: 44px;
  min-height: 44px;
  flex: 0 0 44px;
  padding: var(--uiSpace12) var(--uiSpace2);
  background: transparent;
}

.switchControl:hover:not(:disabled),
.switchControl:focus-visible:not(:disabled) {
  background: transparent;
}

.switchControl:focus-visible {
  outline: none;
}

.switchControl:focus-visible .switchTrack {
  outline: 2px solid var(--uiBrand);
  outline-offset: 2px;
}

.switchTrack {
  width: 40px;
  height: 24px;
  padding: var(--uiSpace2);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillStrong);
  display: flex;
  align-items: center;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);
}

.switchThumb {
  width: 20px;
  height: 20px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowNode);
  transition: transform var(--uiDurationFast) var(--uiEaseStandard);
}

.switchOn .switchTrack {
  background: var(--uiBrandFill);
}

.switchOn:hover:not(:disabled) .switchTrack {
  background: var(--uiBrandFillHover);
}

.switchOn .switchThumb {
  transform: translateX(16px);
}
</style>
