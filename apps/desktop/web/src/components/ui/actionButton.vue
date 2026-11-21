<template>
  <button type="button" class="actionButton" :class="{ iconOnly, primary, compactTouch }" :disabled="disabled || loading" :aria-busy="loading || undefined">
    <icon-loader-2 v-if="loading" class="loadingIcon" :size="14" aria-hidden="true" />
    <slot v-else />
  </button>
</template>

<script setup lang="ts">
import { IconLoader2 } from "@tabler/icons-vue";

defineProps<{ iconOnly?: boolean; primary?: boolean; compactTouch?: boolean; disabled?: boolean; loading?: boolean }>();
</script>

<style scoped lang="scss">
.actionButton {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: none;
  box-sizing: border-box;
  height: var(--uiSpace24);
  margin: 0;
  padding: 0 11px;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontLabel);
  font-weight: 500;
  line-height: var(--uiLineLabel);
  cursor: pointer;
  touch-action: manipulation;
  transition: background-color var(--uiDurationInstant) var(--uiEaseStandard), color var(--uiDurationInstant) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

  &.iconOnly { width: var(--uiSpace24); padding: 0; }
  &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
  &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
  &:active:not(:disabled) { background: var(--uiFillStrong); transform: scale(0.97); }
  &.primary {
    background: var(--uiBrandFill);
    color: var(--uiTextOnBrand);
    &:hover:not(:disabled), &:focus-visible { background: var(--uiBrandFillHover); color: var(--uiTextOnBrand); }
    &:active:not(:disabled) { background: var(--uiBrandFillPressed); }
  }
  &:disabled { opacity: 0.4; cursor: not-allowed; }
  .loadingIcon { animation: actionSpin 1s linear infinite; }

  @media (max-width: 640px), (pointer: coarse) {
    &:not(.compactTouch) { min-width: 44px; min-height: 44px; }
    &.compactTouch {
      position: relative;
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
    &:active:not(:disabled) { transform: none; }
  }
  @media (prefers-reduced-motion: reduce) {
    .loadingIcon { animation: none; }
  }
}
@keyframes actionSpin { to { transform: rotate(1turn); } }
</style>
