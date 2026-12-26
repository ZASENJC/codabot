<template>
  <span
    v-if="!virtualTriggering"
    ref="triggerRef"
    v-bind="$attrs"
    class="dropdownTrigger"
    @click="onTriggerClick"
    @contextmenu="onTriggerContextMenu">
    <slot />
  </span>
  <Teleport to="body">
    <Transition name="dropdownMenuFade">
      <div
        v-if="open"
        :id="menuId"
        ref="menuRef"
        class="dropdownMenuSurface"
        :class="menuClass"
        role="menu"
        :aria-label="menuLabel || undefined"
        tabindex="-1"
        :style="floatingStyle"
        @keydown="onMenuKeydown"
        @mouseleave="onMenuMouseLeave">
        <slot name="dropdown" />
      </div>
    </Transition>
  </Teleport>
</template>

<script lang="ts">
import type { InjectionKey, Ref } from "vue";

export type DropdownContext = {
  activeId: Ref<string | null>;
  setActive: (id: string | null) => void;
  setActiveFromPointer: (id: string | null, event?: MouseEvent | PointerEvent) => void;
  select: (command: any) => void;
  close: () => void;
  registerSubmenuEl: (el: HTMLElement) => () => void;
};

export const dropdownContextKey: InjectionKey<DropdownContext> = Symbol("dropdownMenu");

let menuIdSeq = 0;
</script>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, onUpdated, provide, ref, watch } from "vue";
import {
  acquireOverlayZIndex,
  computeFloatingPosition,
  observeFloating,
  registerEscDismiss,
  type FloatingAnchor,
  type FloatingPlacement,
} from "@/lib/floating";
import { isLinux } from "@/lib/platform";

defineOptions({ inheritAttrs: false });

const props = withDefaults(
  defineProps<{
    trigger?: "click" | "contextmenu";
    placement?: FloatingPlacement;
    offset?: number;
    disabled?: boolean;
    virtualTriggering?: boolean;
    virtualRef?: FloatingAnchor | null;
    menuClass?: string;
    menuLabel?: string;
  }>(),
  {
    trigger: "click",
    placement: "bottom-start",
    offset: 6,
    disabled: false,
    virtualTriggering: false,
    virtualRef: null,
    menuClass: undefined,
    menuLabel: undefined,
  },
);

const emit = defineEmits<{
  command: [command: any];
  visibleChange: [visible: boolean];
}>();

const menuId = `dropdownMenu${++menuIdSeq}`;
const triggerRef = ref<HTMLElement | null>(null);
const menuRef = ref<HTMLElement | null>(null);
const open = ref(false);
const activeId = ref<string | null>(null);
const position = ref({ top: 0, left: 0, transformOrigin: "top left" });
const zIndex = ref(2050);

const triggerControlSelector =
  "button, [role='button'], [href], input, select, textarea, [tabindex]:not([tabindex='-1'])";
const focusableTriggerSelector =
  "button:not([disabled]), [role='button']:not([aria-disabled='true']), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex='-1'])";

let stopObserving: (() => void) | undefined;
let unregisterEsc: (() => void) | undefined;
let releaseZIndex: (() => void) | undefined;
let ariaTarget: HTMLElement | null = null;
let outsideBound = false;
let unmounted = false;
let openToken = 0;
let openViaKeyboard = false;
let activeSource: "pointer" | "keyboard" | null = null;
let lastKeyboardAt = 0;
let lastPointerX = -1;
let lastPointerY = -1;

const floatingStyle = computed(() => ({
  top: `${position.value.top}px`,
  left: `${position.value.left}px`,
  transformOrigin: position.value.transformOrigin,
  zIndex: zIndex.value,
}));

function findTriggerControl(): HTMLElement | null {
  if (props.virtualTriggering || !triggerRef.value) return null;
  return triggerRef.value.querySelector<HTMLElement>(triggerControlSelector);
}

function clearTriggerAria(target: HTMLElement | null) {
  if (!target) return;
  target.removeAttribute("aria-haspopup");
  target.removeAttribute("aria-expanded");
  target.removeAttribute("aria-controls");
}

function syncTriggerAria() {
  if (unmounted) return;
  const next = findTriggerControl();
  if (ariaTarget && ariaTarget !== next) {
    clearTriggerAria(ariaTarget);
    ariaTarget = null;
  }
  if (!next) return;
  ariaTarget = next;
  next.setAttribute("aria-haspopup", "menu");
  next.setAttribute("aria-expanded", open.value ? "true" : "false");
  if (open.value) next.setAttribute("aria-controls", menuId);
  else next.removeAttribute("aria-controls");
}

function getAnchor(): FloatingAnchor | null {
  const anchor = props.virtualTriggering ? (props.virtualRef ?? null) : triggerRef.value;
  if (!anchor) return null;
  if (anchor instanceof Element && !anchor.isConnected) return null;
  return anchor;
}

function getMenuItems(): HTMLElement[] {
  if (!menuRef.value) return [];
  return Array.from(
    menuRef.value.querySelectorAll<HTMLElement>('[role="menuitem"]:not(:disabled):not([aria-disabled="true"])'),
  );
}

function focusMenu() {
  const items = getMenuItems();
  if (openViaKeyboard && items[0]) {
    openViaKeyboard = false;
    activeId.value = items[0].dataset.dropdownItemId ?? null;
    activeSource = activeId.value ? "keyboard" : null;
    items[0].focus({ preventScroll: true });
    return;
  }
  openViaKeyboard = false;
  activeId.value = null;
  activeSource = null;
  menuRef.value?.focus({ preventScroll: true });
}

function restoreTriggerFocus() {
  if (props.virtualTriggering) return;
  const focusable = triggerRef.value?.querySelector<HTMLElement>(focusableTriggerSelector);
  (focusable ?? triggerRef.value)?.focus();
}

const submenuElements = new Set<HTMLElement>();

function registerSubmenuEl(el: HTMLElement): () => void {
  submenuElements.add(el);
  return () => {
    submenuElements.delete(el);
  };
}

function isInsideMenu(target: Node): boolean {
  if (menuRef.value?.contains(target)) return true;
  for (const el of submenuElements) {
    if (el.contains(target)) return true;
  }
  return false;
}

function isOwnTriggerPointer(event: PointerEvent): boolean {
  if (props.trigger === "click") return event.button === 0;
  return event.button === 2 || (!isLinux && event.ctrlKey && event.button === 0);
}

function handleOutsidePointerDown(event: PointerEvent) {
  const target = event.target as Node | null;
  if (!target) return;
  if (isInsideMenu(target)) return;
  if (!props.virtualTriggering && triggerRef.value?.contains(target) && isOwnTriggerPointer(event)) return;
  closeMenu(false);
}

function handleOutsideContextMenu(event: MouseEvent) {
  const target = event.target as Node | null;
  if (!target) return;
  if (isInsideMenu(target)) return;
  if (!props.virtualTriggering && props.trigger === "contextmenu" && triggerRef.value?.contains(target)) return;
  closeMenu(false);
}

function cleanupOverlay() {
  stopObserving?.();
  stopObserving = undefined;
  unregisterEsc?.();
  unregisterEsc = undefined;
  releaseZIndex?.();
  releaseZIndex = undefined;
  if (outsideBound && typeof document !== "undefined") {
    document.removeEventListener("pointerdown", handleOutsidePointerDown, true);
    document.removeEventListener("contextmenu", handleOutsideContextMenu, true);
    outsideBound = false;
  }
}

function updatePosition() {
  if (unmounted || !open.value) return;
  const anchor = getAnchor();
  if (!anchor) {
    closeMenu(false);
    return;
  }
  if (!menuRef.value) return;
  const next = computeFloatingPosition(anchor, menuRef.value, {
    placement: props.placement,
    offset: props.offset,
  });
  position.value = {
    top: next.top,
    left: next.left,
    transformOrigin: next.transformOrigin,
  };
}

function bindObserver() {
  if (unmounted || !open.value) return;
  stopObserving?.();
  stopObserving = undefined;
  const anchor = getAnchor();
  if (!anchor) {
    closeMenu(false);
    return;
  }
  if (!menuRef.value) return;
  updatePosition();
  stopObserving = observeFloating(anchor, menuRef.value, updatePosition);
}

async function handleOpen() {
  if (unmounted || props.disabled || !getAnchor()) return;
  const token = ++openToken;
  const wasOpen = open.value;
  if (!wasOpen) {
    open.value = true;
    const layer = acquireOverlayZIndex();
    zIndex.value = layer.zIndex;
    releaseZIndex = layer.release;
    unregisterEsc = registerEscDismiss(() => {
      closeMenu(!props.virtualTriggering);
    });
    if (typeof document !== "undefined" && !outsideBound) {
      document.addEventListener("pointerdown", handleOutsidePointerDown, true);
      document.addEventListener("contextmenu", handleOutsideContextMenu, true);
      outsideBound = true;
    }
    emit("visibleChange", true);
  }
  await nextTick();
  if (unmounted || token !== openToken || !open.value) return;
  bindObserver();
  if (open.value) focusMenu();
}

function closeMenu(restoreFocus: boolean) {
  if (!open.value) return;
  openToken += 1;
  open.value = false;
  activeId.value = null;
  activeSource = null;
  openViaKeyboard = false;
  lastPointerX = -1;
  lastPointerY = -1;
  cleanupOverlay();
  emit("visibleChange", false);
  if (restoreFocus) restoreTriggerFocus();
}

function handleClose() {
  closeMenu(false);
}

function onTriggerClick(event: MouseEvent) {
  if (props.trigger !== "click" || props.disabled) return;
  const target = event.target as HTMLElement | null;
  if (target?.closest("[disabled], [aria-disabled='true']")) return;
  if (open.value) {
    closeMenu(false);
    return;
  }
  openViaKeyboard = event.detail === 0;
  void handleOpen();
}

function onTriggerContextMenu(event: MouseEvent) {
  if (props.trigger !== "contextmenu" || props.disabled) return;
  const target = event.target as HTMLElement | null;
  if (target?.closest("[disabled], [aria-disabled='true']")) return;
  event.preventDefault();
  openViaKeyboard = false;
  void handleOpen();
}

function onMenuMouseLeave() {
  if (activeSource === "pointer") {
    activeId.value = null;
    activeSource = null;
  }
}

function setActive(id: string | null) {
  activeId.value = id;
  activeSource = id ? "keyboard" : null;
}

function setActiveFromPointer(id: string | null, event?: MouseEvent | PointerEvent) {
  if (event) {
    if (event.type === "mouseenter" && Date.now() - lastKeyboardAt < 80) return;
    if (event.type === "pointermove" && event.clientX === lastPointerX && event.clientY === lastPointerY) return;
    lastPointerX = event.clientX;
    lastPointerY = event.clientY;
  }
  activeId.value = id;
  activeSource = id ? "pointer" : null;
  if (menuRef.value && typeof document !== "undefined") {
    const focused = document.activeElement;
    if (focused && focused !== menuRef.value && menuRef.value.contains(focused)) {
      menuRef.value.focus({ preventScroll: true });
    }
  }
}

function onMenuKeydown(event: KeyboardEvent) {
  if (event.key === "Tab") {
    closeMenu(!props.virtualTriggering);
    return;
  }
  if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
  const items = getMenuItems();
  if (!items.length) return;
  event.preventDefault();
  lastKeyboardAt = Date.now();
  const activeEl = activeId.value
    ? (items.find(item => item.dataset.dropdownItemId === activeId.value) ?? null)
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
    activeId.value = nextItem.dataset.dropdownItemId ?? null;
    activeSource = activeId.value ? "keyboard" : null;
    nextItem.focus({ preventScroll: true });
  }
}

provide(dropdownContextKey, {
  activeId,
  setActive,
  setActiveFromPointer,
  select(command: any) {
    closeMenu(!props.virtualTriggering);
    emit("command", command);
  },
  close: handleClose,
  registerSubmenuEl,
});

watch(
  () => props.disabled,
  disabled => {
    if (disabled) closeMenu(false);
    syncTriggerAria();
  },
);

watch([open, () => props.virtualTriggering], () => {
  syncTriggerAria();
});

watch([() => props.placement, () => props.offset, () => props.virtualRef], () => {
  if (open.value) void nextTick(bindObserver);
});

onMounted(syncTriggerAria);
onUpdated(syncTriggerAria);

onBeforeUnmount(() => {
  unmounted = true;
  openToken += 1;
  open.value = false;
  cleanupOverlay();
  clearTriggerAria(ariaTarget);
  ariaTarget = null;
});

defineExpose({
  handleOpen,
  handleClose,
});
</script>

<style scoped lang="scss">
.dropdownTrigger {
  display: inline-flex;
  align-items: center;
}

.dropdownMenuSurface {
  position: fixed;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  box-sizing: border-box;
  min-width: 160px;
  max-width: min(320px, calc(100vw - 24px));
  max-height: calc(100vh - 24px);
  overflow-y: auto;
  padding: var(--uiSpace6);
  border: none;
  border-radius: var(--uiRadiusLg);
  background: var(--uiGlassMenu);
  box-shadow: var(--uiShadowFloat);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontSans);
  outline: none;
}

// §9.2：从触发点 scale(0.96 → 1) + 淡入（Gentle），退出只淡出（效果弹簧）。
.dropdownMenuFade-enter-active {
  transition:
    opacity var(--uiDurationEffects) var(--uiEaseEffects),
    transform var(--uiDurationSpringGentle) var(--uiSpringGentle);
}

.dropdownMenuFade-leave-active {
  transition: opacity var(--uiDurationEffects) var(--uiEaseEffects);
}

.dropdownMenuFade-enter-from {
  opacity: 0;
  transform: scale(0.96);
}

.dropdownMenuFade-leave-to {
  opacity: 0;
}

@media (prefers-reduced-motion: reduce) {
  .dropdownMenuFade-enter-active,
  .dropdownMenuFade-leave-active {
    transition: none;
  }

  .dropdownMenuFade-enter-from {
    transform: none;
  }
}
</style>
