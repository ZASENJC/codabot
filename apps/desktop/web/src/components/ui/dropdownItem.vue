<template>
  <button
    type="button"
    role="menuitem"
    class="dropdownItem"
    :class="{ divided, danger, selected }"
    :disabled="disabled"
    @click="onClick">
    <component :is="icon" v-if="icon" class="dropdownItemIcon" :size="15" aria-hidden="true" />
    <slot />
  </button>
</template>

<script setup lang="ts">
import { inject, type Component } from "vue";
import { dropdownContextKey } from "./dropdownMenu.vue";

const props = withDefaults(
  defineProps<{
    command?: any;
    disabled?: boolean;
    divided?: boolean;
    danger?: boolean;
    selected?: boolean;
    icon?: Component;
  }>(),
  {
    command: undefined,
    disabled: false,
    divided: false,
    danger: false,
    selected: false,
    icon: undefined,
  },
);

const context = inject(dropdownContextKey, null);

function onClick() {
  if (props.disabled) return;
  context?.select(props.command);
}
</script>

<style scoped lang="scss">
.dropdownItem {
  position: relative;
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;
  min-height: 34px;
  box-sizing: border-box;
  margin: 0;
  padding: var(--uiSpace6) var(--uiMenuItemPaddingX);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  text-align: left;
  cursor: pointer;
  touch-action: manipulation;
  transition: background-color var(--uiDurationInstant) var(--uiEaseStandard), color var(--uiDurationInstant) var(--uiEaseStandard);

  .dropdownItemIcon,
  > :deep(svg) {
    flex-shrink: 0;
  }

  &:hover:not(:disabled),
  &:focus-visible:not(:disabled) {
    outline: none;
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &.danger {
    color: var(--uiDangerText);

    &:hover:not(:disabled),
    &:focus-visible:not(:disabled) {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }
  }

  &.selected {
    padding-right: calc(var(--uiMenuItemPaddingX) + 22px);
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
    font-weight: 400;

    &:hover:not(:disabled),
    &:focus-visible:not(:disabled) {
      background: var(--uiFillDefault);
    }

    &::after {
      content: "";
      position: absolute;
      top: 50%;
      right: var(--uiMenuItemPaddingX);
      width: 14px;
      height: 14px;
      background-color: var(--uiTextPrimary);
      mask: url("data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='black' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'><path d='M5 12l5 5L20 7'/></svg>") center / 100% no-repeat;
      transform: translateY(-50%);
    }
  }

  &.divided {
    margin-top: 12px;

    &::before {
      content: "";
      position: absolute;
      top: -6px;
      left: var(--uiMenuItemPaddingX);
      right: var(--uiMenuItemPaddingX);
      height: 1px;
      background: var(--uiBorderSubtle);
      pointer-events: none;
    }
  }

  &:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  @media (max-width: 640px), (pointer: coarse) {
    min-height: 44px;
  }
}
</style>
