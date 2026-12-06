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
  -webkit-user-select: none;
  user-select: none;

  &.small {
    min-height: 20px;
    padding: var(--uiSpace2) var(--uiSpace6);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }

  &.round {
    border-radius: var(--uiRadiusFull);
  }

  // D69：品牌色只给点火、光与记号，带品牌色的标签用 container 色调。
  &.primary {
    background: var(--uiBrandContainer);
    color: var(--uiOnBrandContainer);

    :deep(svg) {
      color: var(--uiOnBrandContainer);
    }
  }

  &.success {
    background: var(--uiSuccessTint);
    color: var(--uiSuccessText);

    :deep(svg) {
      color: var(--uiSuccessIcon);
    }
  }

  &.warning {
    background: var(--uiWarningTint);
    color: var(--uiWarningText);

    :deep(svg) {
      color: var(--uiWarningIcon);
    }
  }

  &.danger {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);

    :deep(svg) {
      color: var(--uiDangerIcon);
    }
  }

  &.info {
    background: var(--uiInfoTint);
    color: var(--uiInfoText);

    :deep(svg) {
      color: var(--uiInfoIcon);
    }
  }
}
</style>
