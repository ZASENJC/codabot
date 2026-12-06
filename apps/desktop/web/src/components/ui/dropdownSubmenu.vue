<template>
  <button
    ref="triggerRef"
    type="button"
    role="menuitem"
    aria-haspopup="menu"
    :aria-expanded="subOpen ? 'true' : 'false'"
    :aria-controls="subOpen ? subMenuId : undefined"
    class="dropdownSubmenuTrigger"
    :class="{ divided, isActive }"
    :data-dropdown-item-id="itemId"
    :disabled="disabled"
    @pointerenter="onTriggerPointerEnter"
    @pointermove="onTriggerPointerMove"
    @pointerleave="onTriggerPointerLeave"
    @focus="onTriggerFocus"
    @keydown="onTriggerKeydown"
    @click="onTriggerClick">
    <component :is="icon" v-if="icon" class="dropdownItemIcon" :size="15" aria-hidden="true" />
    <span class="dropdownSubmenuLabel"><slot name="label">{{ label }}</slot></span>
    <icon-chevron-right class="dropdownSubmenuArrow" :size="14" aria-hidden="true" />
  </button>
  <Teleport to="body">
    <Transition name="dropdownSubmenuFade">
      <div
        v-if="subOpen"
        :id="subMenuId"
        ref="subMenuRef"
        class="dropdownMenuSurface dropdownSubmenuSurface"
        :class="menuClass"
        role="menu"
        :aria-label="menuLabel || label || undefined"
        tabindex="-1"
        :style="floatingStyle"
        @pointerenter="onSubmenuPointerEnter"
        @pointerleave="onSubmenuPointerLeave"
        @keydown="onSubmenuKeydown">
        <slot />
      </div>
    </Transition>
  </Teleport>
</template>

<script lang="ts">
let dropdownSubmenuIdSeq = 0;
</script>

<script setup lang="ts">
import { computed, inject, nextTick, onBeforeUnmount, provide, ref, watch, type Component } from "vue";
import { IconChevronRight } from "@tabler/icons-vue";
import {
  acquireOverlayZIndex,
  computeFloatingPosition,
  observeFloating,
  registerEscDismiss,
  type FloatingAnchor,
} from "@/lib/floating";
import { touchInput } from "@/lib/viewport";
import { dropdownContextKey } from "./dropdownMenu.vue";

// 下拉菜单右侧悬停子菜单（规范 §11.3：水平重叠 -6px、悬停 120ms 展开、Esc 逐级关闭、右侧不足自动翻转至左侧）。
const props = withDefaults(
  defineProps<{
    label?: string;
    icon?: Component;
    disabled?: boolean;
    divided?: boolean;
    menuClass?: string;
    menuLabel?: string;
  }>(),
  {
    label: "",
    icon: undefined,
    disabled: false,
    divided: false,
    menuClass: undefined,
    menuLabel: undefined,
  },
);

const seq = ++dropdownSubmenuIdSeq;
const itemId = `dropdownSubmenuItem${seq}`;
const subMenuId = `dropdownSubmenu${seq}`;

const parent = inject(dropdownContextKey, null);

const triggerRef = ref<HTMLElement | null>(null);
const subMenuRef = ref<HTMLElement | null>(null);
const subOpen = ref(false);
const subActiveId = ref<string | null>(null);
const position = ref({ top: 0, left: 0, transformOrigin: "left top" });
const zIndex = ref(2051);

let stopObserving: (() => void) | undefined;
let unregisterEsc: (() => void) | undefined;
let releaseZIndex: (() => void) | undefined;
let unregisterSubmenuEl: (() => void) | undefined;
let openTimer: ReturnType<typeof setTimeout> | undefined;
let closeTimer: ReturnType<typeof setTimeout> | undefined;
let unmounted = false;
let openToken = 0;
let openViaKeyboard = false;
let subActiveSource: "pointer" | "keyboard" | null = null;
let lastKeyboardAt = 0;
let lastPointerX = -1;
let lastPointerY = -1;

// 同级项被悬停或聚焦时立即取消本行高亮，保持同一菜单内单激活互斥；指针进入子菜单后维持归属行高亮。
const isActive = computed(() =>
  !props.disabled && (parent?.activeId.value === itemId || (subOpen.value && parent?.activeId.value === null)),
);

const floatingStyle = computed(() => ({
  top: `${position.value.top}px`,
  left: `${position.value.left}px`,
  transformOrigin: position.value.transformOrigin,
  zIndex: zIndex.value,
}));

function clearOpenTimer() {
  if (openTimer !== undefined) {
    clearTimeout(openTimer);
    openTimer = undefined;
  }
}

function clearCloseTimer() {
  if (closeTimer !== undefined) {
    clearTimeout(closeTimer);
    closeTimer = undefined;
  }
}

function clearTimers() {
  clearOpenTimer();
  clearCloseTimer();
}

function getSubmenuAnchor(): FloatingAnchor | null {
  const trigger = triggerRef.value;
  if (!trigger || !trigger.isConnected) return null;
  const rowRect = trigger.getBoundingClientRect();
  const parentSurface = trigger.closest<HTMLElement>(".dropdownMenuSurface");
  const menuRect = parentSurface?.getBoundingClientRect() ?? rowRect;
  const pad = 6;
  return {
    getBoundingClientRect: () =>
      new DOMRect(menuRect.left, rowRect.top - pad, menuRect.width, rowRect.height + pad * 2),
  };
}

function getSubmenuItems(): HTMLElement[] {
  if (!subMenuRef.value) return [];
  return Array.from(
    subMenuRef.value.querySelectorAll<HTMLElement>('[role="menuitem"]:not(:disabled):not([aria-disabled="true"])'),
  );
}

function updatePosition() {
  if (unmounted || !subOpen.value || !subMenuRef.value) return;
  const anchor = getSubmenuAnchor();
  if (!anchor) {
    closeSubmenu(false);
    return;
  }
  const next = computeFloatingPosition(anchor, subMenuRef.value, {
    placement: "right-start",
    fallbackPlacements: ["left-start"],
    offset: -6,
    viewportPadding: 12,
  });
  position.value = {
    top: next.top,
    left: next.left,
    transformOrigin: next.transformOrigin,
  };
}

function cleanupOverlay() {
  stopObserving?.();
  stopObserving = undefined;
  unregisterEsc?.();
  unregisterEsc = undefined;
  releaseZIndex?.();
  releaseZIndex = undefined;
  unregisterSubmenuEl?.();
  unregisterSubmenuEl = undefined;
}

async function openSubmenu(viaKeyboard: boolean) {
  if (unmounted || props.disabled) return;
  clearTimers();
  const token = ++openToken;
  openViaKeyboard = viaKeyboard;
  if (!subOpen.value) {
    subOpen.value = true;
    const layer = acquireOverlayZIndex();
    zIndex.value = layer.zIndex;
    releaseZIndex = layer.release;
    unregisterEsc = registerEscDismiss(() => {
      closeSubmenu(true);
    });
  }
  await nextTick();
  if (unmounted || token !== openToken || !subOpen.value || !subMenuRef.value) return;
  unregisterSubmenuEl?.();
  unregisterSubmenuEl = parent?.registerSubmenuEl(subMenuRef.value);
  stopObserving?.();
  const anchor = getSubmenuAnchor();
  if (!anchor) {
    closeSubmenu(false);
    return;
  }
  updatePosition();
  stopObserving = observeFloating(anchor, subMenuRef.value, updatePosition);
  if (openViaKeyboard) {
    openViaKeyboard = false;
    const items = getSubmenuItems();
    if (items[0]) {
      subActiveId.value = items[0].dataset.dropdownItemId ?? null;
      subActiveSource = subActiveId.value ? "keyboard" : null;
      items[0].focus({ preventScroll: true });
    } else {
      subMenuRef.value.focus({ preventScroll: true });
    }
  }
}

function closeSubmenu(restoreFocus: boolean) {
  clearTimers();
  if (!subOpen.value) return;
  openToken += 1;
  subOpen.value = false;
  subActiveId.value = null;
  subActiveSource = null;
  openViaKeyboard = false;
  lastPointerX = -1;
  lastPointerY = -1;
  cleanupOverlay();
  if (restoreFocus && triggerRef.value) {
    parent?.setActive(itemId);
    triggerRef.value.focus({ preventScroll: true });
  }
}

function scheduleOpen() {
  clearCloseTimer();
  if (subOpen.value || openTimer !== undefined) return;
  openTimer = setTimeout(() => {
    openTimer = undefined;
    void openSubmenu(false);
  }, 120);
}

function scheduleClose() {
  clearOpenTimer();
  if (!subOpen.value) return;
  clearCloseTimer();
  closeTimer = setTimeout(() => {
    closeTimer = undefined;
    closeSubmenu(false);
  }, 150);
}

function onTriggerPointerEnter(event: PointerEvent) {
  if (props.disabled) {
    parent?.setActiveFromPointer(null, event);
    return;
  }
  parent?.setActiveFromPointer(itemId, event);
  if (touchInput.value || event.pointerType === "touch") return;
  scheduleOpen();
}

function onTriggerPointerMove(event: PointerEvent) {
  if (props.disabled) {
    parent?.setActiveFromPointer(null, event);
    return;
  }
  parent?.setActiveFromPointer(itemId, event);
}

function onTriggerPointerLeave(event: PointerEvent) {
  if (touchInput.value || event.pointerType === "touch") return;
  scheduleClose();
}

function onTriggerFocus() {
  if (props.disabled) return;
  parent?.setActive(itemId);
}

function onTriggerKeydown(event: KeyboardEvent) {
  if (props.disabled) return;
  if (event.key === "ArrowRight" || event.key === "Enter" || event.key === " ") {
    event.preventDefault();
    event.stopPropagation();
    void openSubmenu(true);
  }
}

function onTriggerClick(event: MouseEvent) {
  if (props.disabled) return;
  event.stopPropagation();
  if (touchInput.value && subOpen.value) {
    closeSubmenu(false);
    return;
  }
  void openSubmenu(event.detail === 0);
}

function onSubmenuPointerEnter(event: PointerEvent) {
  if (touchInput.value || event.pointerType === "touch") return;
  clearCloseTimer();
}

function onSubmenuPointerLeave(event: PointerEvent) {
  if (subActiveSource === "pointer") {
    subActiveId.value = null;
    subActiveSource = null;
  }
  if (touchInput.value || event.pointerType === "touch") return;
  scheduleClose();
}

function setSubActive(id: string | null) {
  subActiveId.value = id;
  subActiveSource = id ? "keyboard" : null;
}

function setSubActiveFromPointer(id: string | null, event?: MouseEvent | PointerEvent) {
  if (event) {
    if (event.type === "mouseenter" && Date.now() - lastKeyboardAt < 80) return;
    if (event.type === "pointermove" && event.clientX === lastPointerX && event.clientY === lastPointerY) return;
    lastPointerX = event.clientX;
    lastPointerY = event.clientY;
  }
  subActiveId.value = id;
  subActiveSource = id ? "pointer" : null;
  if (subMenuRef.value && typeof document !== "undefined") {
    const focused = document.activeElement;
    if (focused && focused !== subMenuRef.value && subMenuRef.value.contains(focused)) {
      subMenuRef.value.focus({ preventScroll: true });
    }
  }
}

function onSubmenuKeydown(event: KeyboardEvent) {
  if (event.key === "ArrowLeft") {
    event.preventDefault();
    event.stopPropagation();
    closeSubmenu(true);
    return;
  }
  if (event.key === "Tab") {
    closeSubmenu(false);
    parent?.close();
    return;
  }
  if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
  const items = getSubmenuItems();
  if (!items.length) return;
  event.preventDefault();
  event.stopPropagation();
  lastKeyboardAt = Date.now();
  const activeEl = subActiveId.value
    ? (items.find(item => item.dataset.dropdownItemId === subActiveId.value) ?? null)
    : null;
  const focusedEl = document.activeElement as HTMLElement | null;
  const currentEl = activeEl ?? (focusedEl && items.includes(focusedEl) ? focusedEl : null);
  const currentIndex = currentEl ? items.indexOf(currentEl) : -1;
  let nextIndex = 0;
  if (event.key === "ArrowDown") {
    nextIndex = currentIndex === -1 ? 0 : (currentIndex + 1) % items.length;
  } else if (event.key === "ArrowUp") {
    nextIndex = currentIndex <= 0 ? items.length - 1 : currentIndex - 1;
  } else if (event.key === "End") {
    nextIndex = items.length - 1;
  }
  const nextItem = items[nextIndex];
  if (nextItem) {
    subActiveId.value = nextItem.dataset.dropdownItemId ?? null;
    subActiveSource = subActiveId.value ? "keyboard" : null;
    nextItem.focus({ preventScroll: true });
  }
}

// 为子菜单内的 dropdownItem 提供独立激活态，选中后交回父菜单执行命令并整体收起。
provide(dropdownContextKey, {
  activeId: subActiveId,
  setActive: setSubActive,
  setActiveFromPointer: setSubActiveFromPointer,
  select(command: any) {
    closeSubmenu(false);
    parent?.select(command);
  },
  close() {
    closeSubmenu(false);
    parent?.close();
  },
  registerSubmenuEl(el: HTMLElement) {
    return parent ? parent.registerSubmenuEl(el) : () => {};
  },
});

watch(
  () => parent?.activeId.value,
  next => {
    if (next && next !== itemId) {
      closeSubmenu(false);
    }
  },
);

watch(
  () => props.disabled,
  disabled => {
    if (disabled) closeSubmenu(false);
  },
);

onBeforeUnmount(() => {
  unmounted = true;
  clearTimers();
  openToken += 1;
  subOpen.value = false;
  cleanupOverlay();
  if (parent?.activeId.value === itemId) {
    parent.setActive(null);
  }
});
</script>

<style scoped lang="scss">
.dropdownSubmenuTrigger {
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

  .dropdownItemIcon {
    flex-shrink: 0;
    color: var(--uiTextSecondary);
  }

  .dropdownSubmenuLabel {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dropdownSubmenuArrow {
    flex-shrink: 0;
    margin-left: auto;
    color: var(--uiTextTertiary);
    transition: color var(--uiDurationFast) var(--uiEaseStandard);
  }

  &.isActive:not(:disabled) {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);

    .dropdownSubmenuArrow {
      color: var(--uiTextSecondary);
    }
  }

  &:active:not(:disabled) {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &.divided {
    // 与 dropdownItem 一致：叠加容器 2px flex gap 后呈现精确 6·1·6 净距。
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
    .dropdownSubmenuArrow {
      color: var(--uiTextDisabled);
    }
  }

  @media (max-width: 640px), (pointer: coarse) {
    min-height: 44px;
  }

  @media (prefers-reduced-motion: reduce) {
    transition: none;

    .dropdownSubmenuArrow {
      transition: none;
    }
  }
}

[data-density="dense"] .dropdownSubmenuTrigger {
  min-height: var(--uiControlSm);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.dropdownSubmenuSurface {
  position: fixed;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  box-sizing: border-box;
  min-width: 160px;
  max-width: min(260px, calc(100vw - 24px));
  max-height: min(320px, calc(100vh - 24px));
  overflow-y: auto;
  overscroll-behavior: contain;
  scrollbar-width: none;
  padding: var(--uiSpace6);
  border: none;
  border-radius: var(--uiRadiusLg);
  background: var(--uiGlassMenu);
  box-shadow: var(--uiShadowFloat);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontSans);
  outline: none;

  &::-webkit-scrollbar {
    display: none;
  }
}

// §9.2：从触发点 scale(0.96 → 1) + 淡入（Gentle），退出只淡出（效果弹簧）。
.dropdownSubmenuFade-enter-active {
  transition:
    opacity var(--uiDurationEffects) var(--uiEaseEffects),
    transform var(--uiDurationSpringGentle) var(--uiSpringGentle);
}

.dropdownSubmenuFade-leave-active {
  transition: opacity var(--uiDurationEffects) var(--uiEaseEffects);
}

.dropdownSubmenuFade-enter-from {
  opacity: 0;
  transform: scale(0.96);
}

.dropdownSubmenuFade-leave-to {
  opacity: 0;
}

@media (prefers-reduced-motion: reduce) {
  .dropdownSubmenuFade-enter-active,
  .dropdownSubmenuFade-leave-active {
    transition: none;
  }

  .dropdownSubmenuFade-enter-from {
    transform: none;
  }
}
</style>
