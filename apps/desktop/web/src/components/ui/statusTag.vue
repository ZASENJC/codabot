<template>
  <span class="statusTag" :class="[tone, size, { round }]">
    <slot />
  </span>
</template>

<script setup lang="ts">
withDefaults(defineProps<{
  tone?: "primary" | "success" | "warning" | "danger" | "info" | "neutral";
  size?: "small" | "default";
  round?: boolean;
}>(), {
  tone: "neutral",
  size: "default",
  round: false,
});
</script>

<style scoped lang="scss">
.statusTag {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace4);
  flex-shrink: 0;
  box-sizing: border-box;
  min-height: 24px;
  padding: var(--uiSpace2) var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 500;
  line-height: var(--uiLineLabel);
  white-space: nowrap;

  &.small {
    min-height: 20px;
    padding: var(--uiSpace2) var(--uiSpace6);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }

  &.round {
    border-radius: var(--uiRadiusFull);
  }

  &.primary {
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
  }

  &.success {
    background: var(--uiSuccessTint);
    color: var(--uiSuccessText);
  }

  &.warning {
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
  }

  &.danger {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
  }
}
</style>
