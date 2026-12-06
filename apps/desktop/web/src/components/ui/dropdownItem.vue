<template>
  <button
    type="button"
    role="menuitem"
    class="dropdownItem"
    :class="{ divided, danger, selected, isActive }"
    :data-dropdown-item-id="itemId"
    :disabled="disabled"
    @mouseenter="onPointerEnter"
    @pointermove="onPointerMove"
    @focus="onFocus"
    @click="onClick">
    <component :is="icon" v-if="icon" class="dropdownItemIcon" :size="15" aria-hidden="true" />
    <slot />
  </button>
</template>

<script lang="ts">
let dropdownItemIdSeq = 0;
</script>

<script setup lang="ts">
import { computed, inject, onBeforeUnmount, type Component } from "vue";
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

const itemId = `dropdownItem${++dropdownItemIdSeq}`;
const context = inject(dropdownContextKey, null);
const isActive = computed(() => !props.disabled && context?.activeId.value === itemId);

function onPointerEnter(event: MouseEvent) {
  if (props.disabled) {
    context?.setActiveFromPointer(null, event);
    return;
  }
  context?.setActiveFromPointer(itemId, event);
}

function onPointerMove(event: PointerEvent) {
  if (props.disabled) {
    context?.setActiveFromPointer(null, event);
    return;
  }
  context?.setActiveFromPointer(itemId, event);
}

function onFocus() {
  if (props.disabled) return;
  context?.setActive(itemId);
}

function onClick() {
  if (props.disabled) return;
  context?.select(props.command);
}

onBeforeUnmount(() => {
  if (context?.activeId.value === itemId) {
    context.setActive(null);
  }
});
</script>

<style scoped lang="scss">
.dropdownItem {
  position: relative;
  display: flex;
  align-items: center;
  gap: var(--uiSpace10);
  width: 100%;
  min-height: var(--uiControlMd);
  box-sizing: border-box;
  margin: 0;
  padding: var(--uiSpace6) var(--uiMenuItemPaddingX);
  border: 0;
  // §6 同心：菜单容器 24 − 内边距 6 = 18，行高 36 正好是胶囊。
  border-radius: 18px;
  background: transparent;
  box-shadow: none;
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontControl);
  line-height: var(--uiLineControl);
  text-align: left;
  cursor: pointer;
  -webkit-user-select: none;
  user-select: none;
  touch-action: manipulation;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:focus,
  &:focus-visible {
    outline: none;
  }

  .dropdownItemIcon,
  > :deep(svg) {
    flex-shrink: 0;
    color: var(--uiTextSecondary);
  }

  &.isActive:not(:disabled) {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &:active:not(:disabled) {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &.danger {
    color: var(--uiDangerText);

    .dropdownItemIcon,
    > :deep(svg) {
      color: var(--uiDangerIcon);
    }

    &.isActive:not(:disabled) {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }

    &:active:not(:disabled) {
      background: var(--uiDangerTintHover);
      color: var(--uiDangerText);
    }
  }

  &.selected {
    padding-right: calc(var(--uiMenuItemPaddingX) + 24px);
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
    font-weight: 600;

    &.isActive:not(:disabled) {
      background: var(--uiFillDefault);
    }

    &:active:not(:disabled) {
      background: var(--uiFillStrong);
    }

    &::after {
      content: "";
      position: absolute;
      top: 50%;
      right: var(--uiMenuItemPaddingX);
      width: 16px;
      height: 16px;
      background-color: var(--uiAccent);
      mask: url("data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='black' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'><path d='M5 12l5 5L20 7'/></svg>") center / 100% no-repeat;
      transform: translateY(-50%);
    }
  }

  &.divided {
    // 叠加容器 2px flex gap 后：上方 6px + 分割线 1px + 下方 6px = 精确 6·1·6 净距。
    margin-top: 11px;

    &::before {
      content: "";
      position: absolute;
      top: -7px;
      left: var(--uiMenuItemPaddingX);
      right: var(--uiMenuItemPaddingX);
      height: 1px;
      background: var(--uiBorderSubtle);
      pointer-events: none;
    }
  }

  &:disabled {
    color: var(--uiTextDisabled);
    cursor: not-allowed;

    .dropdownItemIcon,
    > :deep(svg) {
      color: var(--uiTextDisabled);
    }

    &.selected::after {
      background-color: var(--uiTextDisabled);
    }
  }

  @media (max-width: 640px), (pointer: coarse) {
    min-height: 44px;
  }

  @media (prefers-reduced-motion: reduce) {
    transition: none;
  }
}

[data-density="dense"] .dropdownItem {
  min-height: var(--uiControlSm);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}
</style>
