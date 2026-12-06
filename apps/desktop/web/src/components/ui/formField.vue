<template>
  <div class="formField">
    <component :is="forId ? 'label' : 'div'" v-if="$slots.label || label" class="fieldLabel" :for="forId || undefined">
      <slot name="label">{{ label }}</slot>
      <span v-if="required" class="requiredMark" aria-hidden="true">*</span>
    </component>
    <div class="fieldControl">
      <slot />
    </div>
  </div>
</template>

<script setup lang="ts">
withDefaults(defineProps<{
  label?: string;
  forId?: string;
  required?: boolean;
}>(), {
  required: false,
});

defineSlots<{
  default?: () => unknown;
  label?: () => unknown;
}>();
</script>

<style scoped lang="scss">
.formField {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  width: 100%;
  min-width: 0;
  margin-bottom: var(--uiSpace16);

  &:last-child {
    margin-bottom: 0;
  }

  .fieldLabel {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    font-weight: 500;
    color: var(--uiTextSecondary);
    -webkit-user-select: none;
    user-select: none;
    transition: color var(--uiDurationFast) var(--uiEaseStandard);

    .requiredMark {
      color: var(--uiDangerText);
    }
  }

  // D64：字段聚焦时标签由 textSecondary 加深为 textPrimary。
  &:focus-within .fieldLabel {
    color: var(--uiTextPrimary);
  }

  .fieldControl {
    display: flex;
    flex-direction: column;
    width: 100%;
    min-width: 0;
  }
}
</style>
