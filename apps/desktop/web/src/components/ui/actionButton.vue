<template>
  <a v-if="resolvedHref && !inactive" :href="resolvedHref" class="actionButton" :class="[variantClass, sizeClass, { iconOnly, compactTouch }]">
    <slot />
  </a>
  <button v-else :type="nativeType ?? 'button'" class="actionButton" :class="[variantClass, sizeClass, { iconOnly, compactTouch, loading }]" :disabled="inactive" :aria-busy="loading || undefined">
    <spinnerIcon v-if="loading" class="loadingIcon" :size="16" />
    <slot v-if="!loading || !iconOnly" />
  </button>
</template>

<script setup lang="ts">
import { computed } from "vue";
import spinnerIcon from "./spinnerIcon.vue";

const props = defineProps<{
  href?: string;
  nativeType?: "button" | "submit" | "reset";
  iconOnly?: boolean;
  primary?: boolean;
  variant?: "ghost" | "secondary" | "tonal" | "ink" | "brand" | "primary" | "danger" | "link";
  size?: "compact" | "small" | "medium" | "large" | "xl";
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
@use "./interaction" as *;

// 设计规范 §11.1（D44、D68）：五档尺寸 xs 28 / sm 32 / md 36 / lg 44 / xl 56；
// 按下 90ms 下沉 0.5px 并缩放、顶部出现内阴影，松开走 Press 弹簧回弹；状态层见 _interaction.scss。
.actionButton {
  --pressScale: 0.96;
  --pressDuration: var(--uiDurationSpringPress);
  --pressEase: var(--uiSpringPress);

  position: relative;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace6);
  flex: none;
  box-sizing: border-box;
  height: var(--uiControlDense);
  margin: 0;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  font-weight: 500;
  line-height: var(--uiLineBodySm);
  text-decoration: none;
  cursor: pointer;
  -webkit-user-select: none;
  user-select: none;
  touch-action: manipulation;
  transition:
    background-color var(--uiDurationFast) var(--uiEaseStandard),
    color var(--uiDurationFast) var(--uiEaseStandard),
    box-shadow var(--pressDuration) var(--uiEaseStandard),
    transform var(--pressDuration) var(--pressEase);

  @include stateLayer;

  &.iconOnly {
    width: var(--uiControlDense);
    padding: 0;
  }

  &.small {
    --pressScale: 0.965;
    height: var(--uiControlSm);
    padding: 0 14px;

    &.iconOnly {
      width: var(--uiControlSm);
      padding: 0;
    }
  }

  &.medium {
    --pressScale: 0.97;
    gap: var(--uiSpace8);
    height: var(--uiControlMd);
    padding: 0 var(--uiSpace16);
    font-size: var(--uiFontControl);
    line-height: var(--uiLineControl);

    &.iconOnly {
      width: var(--uiControlMd);
      padding: 0;
    }
  }

  &.large {
    --pressScale: 0.975;
    gap: var(--uiSpace8);
    height: var(--uiControlLg);
    padding: 0 var(--uiSpace20);
    font-size: var(--uiFontBody);
    line-height: var(--uiLineBody);

    &.iconOnly {
      width: var(--uiControlLg);
      padding: 0;
    }
  }

  &.xl {
    --pressScale: 0.98;
    gap: var(--uiSpace10);
    height: var(--uiControlXl);
    padding: 0 28px;
    // §11.1 xl 首屏点火 17 / 500。
    font-size: calc(17px * var(--uiFontScale));
    line-height: var(--uiLineBody);

    &.iconOnly {
      width: var(--uiControlXl);
      padding: 0;
    }
  }

  &:hover:not(:disabled),
  &:focus-visible {
    color: var(--uiTextPrimary);
  }

  &:active:not(:disabled) {
    --pressDuration: var(--uiDurationPress);
    --pressEase: var(--uiEaseStandard);
    color: var(--uiTextPrimary);
    box-shadow: var(--uiShadowPress);
    transform: translateY(0.5px) scale(var(--pressScale));
  }

  &.secondary {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &.tonal {
    background: var(--uiBrandContainer);

    &,
    &:hover:not(:disabled),
    &:focus-visible,
    &:active:not(:disabled) {
      color: var(--uiOnBrandContainer);
    }
  }

  &.ink {
    background: var(--uiInkFill);

    &,
    &:hover:not(:disabled),
    &:focus-visible,
    &:active:not(:disabled) {
      color: var(--uiTextOnInk);
    }

    &:active:not(:disabled) {
      background: var(--uiInkFillPressed);
      box-shadow: var(--uiShadowPressStrong);

      &::after {
        opacity: 0;
      }
    }
  }

  // 点火按钮：悬停只亮 G1 微光、底色不变；按下换 Pressed 底色、微光收紧。
  &.brand,
  &.primary {
    background: var(--uiBrandFill);

    &,
    &:hover:not(:disabled),
    &:focus-visible,
    &:active:not(:disabled) {
      color: var(--uiTextOnBrand);
    }

    &:hover:not(:disabled),
    &:focus-visible {
      box-shadow: var(--uiGlowG1);
    }

    &:hover:not(:disabled)::after {
      opacity: 0;
    }

    &:active:not(:disabled) {
      background: var(--uiBrandFillPressed);
      box-shadow: var(--uiGlowG1Pressed), var(--uiShadowPressStrong);

      &::after {
        opacity: 0;
      }
    }
  }

  &.danger {
    background: var(--uiDangerTint);

    &,
    &:hover:not(:disabled),
    &:focus-visible,
    &:active:not(:disabled) {
      color: var(--uiDangerText);
    }

    .loadingIcon,
    :deep(svg) {
      color: var(--uiDangerIcon);
    }
  }

  // 有色实底控件的键盘聚焦叠 12% 内容色，不用品牌色底板。
  &.tonal,
  &.ink,
  &.brand,
  &.primary,
  &.danger {
    &:focus-visible::after {
      background: currentColor;
      opacity: var(--uiStateFocus);
    }
  }

  // 链接：主文字 + 35% 下划线，悬停下划线加深；没有按下态。
  &.link {
    background: transparent;
    text-decoration: underline;
    text-decoration-color: color-mix(in srgb, currentColor 35%, transparent);
    text-decoration-thickness: 1px;
    text-underline-offset: 3px;

    &,
    &:hover:not(:disabled),
    &:focus-visible,
    &:active:not(:disabled) {
      color: var(--uiTextPrimary);
    }

    &:hover:not(:disabled) {
      text-decoration-color: currentColor;

      &::after {
        opacity: 0;
      }
    }

    &:active:not(:disabled) {
      box-shadow: none;
      transform: none;

      &::after {
        opacity: 0;
      }
    }
  }

  &:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .loadingIcon {
    flex-shrink: 0;
  }

  @media (max-width: 640px) {
    &.medium {
      height: var(--uiControlLg);

      &.iconOnly {
        width: var(--uiControlLg);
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
  }
}

// §13 dense（Harness）：small 与 medium 各降一档（28 / 32），控件字号 13。
[data-density="dense"] .actionButton {
  &.small {
    --pressScale: 0.96;
    height: var(--uiControlDense);
    padding: 0 var(--uiSpace12);

    &.iconOnly {
      width: var(--uiControlDense);
      padding: 0;
    }
  }

  &.medium {
    --pressScale: 0.965;
    gap: var(--uiSpace6);
    height: var(--uiControlSm);
    padding: 0 14px;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    &.iconOnly {
      width: var(--uiControlSm);
      padding: 0;
    }
  }
}
</style>
