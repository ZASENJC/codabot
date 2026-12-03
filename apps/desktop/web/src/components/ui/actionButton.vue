<template>
  <a v-if="resolvedHref && !inactive" :href="resolvedHref" class="actionButton" :class="[variantClass, sizeClass, { iconOnly, compactTouch }]">
    <slot />
  </a>
  <button v-else :type="nativeType ?? 'button'" class="actionButton" :class="[variantClass, sizeClass, { iconOnly, compactTouch, loading }]" :disabled="inactive" :aria-busy="loading || undefined">
    <icon-loader-2 v-if="loading" class="loadingIcon" :size="14" aria-hidden="true" />
    <slot v-if="!loading || !iconOnly" />
  </button>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconLoader2 } from "@tabler/icons-vue";

const props = defineProps<{
  href?: string;
  nativeType?: "button" | "submit" | "reset";
  iconOnly?: boolean;
  primary?: boolean;
  variant?: "ghost" | "secondary" | "ink" | "brand" | "primary" | "danger" | "link";
  size?: "compact" | "small" | "medium" | "large";
  compactTouch?: boolean;
  disabled?: boolean;
  loading?: boolean;
}>();

const resolvedHref = computed(() => props.href?.trim() || undefined);
const inactive = computed(() => Boolean(props.disabled || props.loading));
const variantClass = computed(() => {
  const variant = props.variant ?? (props.primary ? "primary" : "ghost");
  return variant === "ghost" ? undefined : variant;
});
const sizeClass = computed(() => (props.size && props.size !== "compact" ? props.size : undefined));
</script>

<style scoped lang="scss">
.actionButton {
  position: relative;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace4);
  flex: none;
  box-sizing: border-box;
  height: var(--uiSpace24);
  margin: 0;
  padding: 0 var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontLabel);
  font-weight: 500;
  line-height: var(--uiLineLabel);
  text-decoration: none;
  cursor: pointer;
  -webkit-user-select: none;
  user-select: none;
  touch-action: manipulation;
  transition:
    background-color var(--uiDurationFast) var(--uiEaseStandard),
    color var(--uiDurationFast) var(--uiEaseStandard),
    transform var(--uiDurationInstant) var(--uiEaseStandard);

  &.iconOnly {
    width: var(--uiSpace24);
    padding: 0;
  }

  &.small {
    gap: var(--uiSpace6);
    height: 28px;
    padding: 0 var(--uiSpace12);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);

    &.iconOnly {
      width: 28px;
      padding: 0;
    }
  }

  &.medium {
    gap: var(--uiSpace6);
    height: var(--uiSpace32);
    padding: 0 14px;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    &.iconOnly {
      width: var(--uiSpace32);
      padding: 0;
    }
  }

  &.large {
    gap: var(--uiSpace8);
    height: var(--uiSpace40);
    padding: 0 18px;
    font-size: var(--uiFontBody);
    line-height: var(--uiLineBody);

    &.iconOnly {
      width: var(--uiSpace40);
      padding: 0;
    }
  }

  &:hover:not(:disabled) {
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
    color: var(--uiTextPrimary);
  }

  &:active:not(:disabled) {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    transform: scale(0.97);
  }

  &.secondary {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);

    &:hover:not(:disabled) {
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      background: var(--uiBrandTintStrong);
      color: var(--uiTextPrimary);
    }

    &:active:not(:disabled) {
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
    }
  }

  &.ink {
    background: var(--uiInkFill);
    color: var(--uiTextOnInk);

    &:hover:not(:disabled) {
      background: var(--uiInkFillHover);
      color: var(--uiTextOnInk);
    }

    &:focus-visible,
    &:active:not(:disabled) {
      background: var(--uiInkFillPressed);
      color: var(--uiTextOnInk);
    }
  }

  &.brand,
  &.primary {
    background: var(--uiBrandFill);
    box-shadow: var(--uiBrandRim);
    color: var(--uiTextOnBrand);

    &:hover:not(:disabled) {
      background: var(--uiBrandFillHover);
      color: var(--uiTextOnBrand);
    }

    &:focus-visible,
    &:active:not(:disabled) {
      background: var(--uiBrandFillPressed);
      color: var(--uiTextOnBrand);
    }
  }

  &.danger {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);

    .loadingIcon,
    :deep(svg) {
      color: var(--uiDangerIcon);
    }

    &:hover:not(:disabled),
    &:focus-visible,
    &:active:not(:disabled) {
      background: var(--uiDangerTintHover);
      color: var(--uiDangerText);
    }
  }

  &.link {
    background: transparent;
    color: var(--uiBrandText);

    &:hover:not(:disabled) {
      background: transparent;
      color: var(--uiBrandText);
      text-decoration: underline;
      text-underline-offset: 2px;
    }

    &:focus-visible {
      background: var(--uiBrandTintStrong);
      color: var(--uiBrandText);
    }

    &:active:not(:disabled) {
      background: transparent;
      color: var(--uiBrandText);
      text-decoration: underline;
      text-underline-offset: 2px;
    }
  }

  &:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .loadingIcon {
    flex-shrink: 0;
    animation: actionSpin 1s linear infinite;
  }

  @media (max-width: 640px) {
    &.medium {
      height: var(--uiSpace40);

      &.iconOnly {
        width: var(--uiSpace40);
      }
    }
  }

  @media (max-width: 640px), (pointer: coarse) {
    &:not(.compactTouch) {
      min-width: 44px;
      min-height: 44px;
    }

    &.compactTouch::before {
      position: absolute;
      top: 50%;
      left: 50%;
      width: max(100%, 44px);
      height: max(100%, 44px);
      transform: translate(-50%, -50%);
      content: "";
    }

    &:active:not(:disabled) {
      transform: none;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    transition: none;

    .loadingIcon {
      animation: none;
    }
  }
}

:global([data-density="dense"]) .actionButton.medium {
  height: 28px;
  padding: 0 var(--uiSpace12);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  &.iconOnly {
    width: 28px;
    padding: 0;
  }
}

@keyframes actionSpin {
  to {
    transform: rotate(1turn);
  }
}
</style>
