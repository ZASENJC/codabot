<template>
  <span
    v-if="!isVirtual"
    ref="triggerRef"
    v-bind="$attrs"
    class="popoverTrigger"
    @click="onTriggerClick"
    @mouseenter="onTriggerMouseEnter"
    @mouseleave="onTriggerMouseLeave">
    <slot name="reference" />
  </span>
  <Teleport :to="teleportTarget" :disabled="!teleported">
    <Transition name="popoverFade" @afterEnter="emit('afterEnter')">
      <div
        v-if="isOpen && hasValidAnchor"
        :id="panelId"
        ref="panelRef"
        class="popoverSurface"
        :class="popperClass"
        :role="panelRole || undefined"
        :aria-label="panelLabel || undefined"
        :aria-labelledby="!panelLabel && (title || $slots.title) ? titleId : undefined"
        :style="floatingStyle"
        @mouseenter="onPanelMouseEnter"
        @mouseleave="onPanelMouseLeave">
        <div v-if="title || $slots.title" :id="titleId" class="popoverTitle">
          <slot name="title">{{ title }}</slot>
        </div>
        <slot />
      </div>
    </Transition>
  </Teleport>
</template>

<script lang="ts">
let popoverIdSeq = 0;
</script>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, onUpdated, ref, useSlots, watch, type CSSProperties } from "vue";
import {
  acquireOverlayZIndex,
  computeFloatingPosition,
  observeFloating,
  registerEscDismiss,
  type FloatingAnchor,
  type FloatingPlacement,
} from "@/lib/floating";

defineOptions({ inheritAttrs: false });

const props = withDefaults(
  defineProps<{
    visible?: boolean;
    trigger?: "click" | "hover" | "manual";
    placement?: FloatingPlacement;
    fallbackPlacements?: FloatingPlacement[];
    offset?: number;
    width?: number | string;
    title?: string;
    teleported?: boolean;
    appendTo?: string | HTMLElement;
    virtualTriggering?: boolean;
    virtualRef?: FloatingAnchor | null;
    popperClass?: string;
    popperStyle?: CSSProperties;
    disabled?: boolean;
    lockPosition?: boolean;
    panelLabel?: string;
    panelRole?: string;
  }>(),
  {
    visible: undefined,
    trigger: "click",
    placement: "bottom",
    fallbackPlacements: undefined,
    offset: 8,
    width: undefined,
    title: undefined,
    teleported: true,
    appendTo: "body",
    virtualTriggering: false,
    virtualRef: null,
    popperClass: undefined,
    popperStyle: undefined,
    disabled: false,
    lockPosition: false,
    panelLabel: undefined,
    panelRole: "dialog",
  },
);

const emit = defineEmits<{
  "update:visible": [visible: boolean];
  show: [];
  hide: [];
  afterEnter: [];
}>();

const slots = useSlots();
const seq = ++popoverIdSeq;
const panelId = `popoverPanel${seq}`;
const titleId = `popoverTitle${seq}`;
const triggerRef = ref<HTMLElement | null>(null);
const panelRef = ref<HTMLElement | null>(null);
const internalOpen = ref(false);
const hasValidAnchor = ref(false);
const position = ref({ top: 0, left: 0, transformOrigin: "top center" });
const zIndex = ref(2050);

const isControlled = computed(() => props.visible !== undefined);
const isOpen = computed(() => !props.disabled && (isControlled.value ? Boolean(props.visible) : internalOpen.value));
const isVirtual = computed(() => props.virtualTriggering || (props.virtualRef != null && !slots.reference));

const triggerControlSelector =
  "button, [role='button'], [href], input, select, textarea, [tabindex]:not([tabindex='-1'])";
const focusableTriggerSelector =
  "button:not([disabled]), [role='button']:not([aria-disabled='true']), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex='-1'])";

let stopObserving: (() => void) | undefined;
let unregisterEsc: (() => void) | undefined;
let releaseZIndex: (() => void) | undefined;
let hoverCloseTimer: ReturnType<typeof setTimeout> | undefined;
let ariaTarget: HTMLElement | null = null;
let outsideBound = false;
let overlayActive = false;
let pendingRestoreFocus = false;
let unmounted = false;
let openToken = 0;

function resolveTeleportTarget(): string | HTMLElement {
  if (typeof document === "undefined") return "body";
  const target = props.appendTo;
  if (!target || target === "body") return "body";
  if (typeof target === "string") {
    try {
      return document.querySelector(target) ? target : "body";
    } catch {
      return "body";
    }
  }
  return target.isConnected ? target : "body";
}

const teleportTarget = ref<string | HTMLElement>(resolveTeleportTarget());

const resolvedWidth = computed(() => {
  if (typeof props.width === "number") return `${props.width}px`;
  if (typeof props.width === "string" && /^\d+$/.test(props.width.trim())) return `${props.width.trim()}px`;
  return props.width;
});

const floatingStyle = computed<CSSProperties>(() => ({
  ...(resolvedWidth.value ? { width: resolvedWidth.value } : {}),
  ...props.popperStyle,
  top: `${position.value.top}px`,
  left: `${position.value.left}px`,
  transformOrigin: position.value.transformOrigin,
  zIndex: zIndex.value,
}));

function clearHoverTimer() {
  if (hoverCloseTimer !== undefined) {
    clearTimeout(hoverCloseTimer);
    hoverCloseTimer = undefined;
  }
}

function scheduleHoverClose() {
  clearHoverTimer();
  hoverCloseTimer = setTimeout(() => {
    hoverCloseTimer = undefined;
    if (props.trigger === "hover") setOpen(false);
  }, 120);
}

function findTriggerControl(): HTMLElement | null {
  if (isVirtual.value || !triggerRef.value) return null;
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
  next.setAttribute("aria-haspopup", props.panelRole || "true");
  next.setAttribute("aria-expanded", isOpen.value ? "true" : "false");
  if (isOpen.value) next.setAttribute("aria-controls", panelId);
  else next.removeAttribute("aria-controls");
}

function getAnchor(): FloatingAnchor | null {
  if (isVirtual.value) {
    const anchor = props.virtualRef ?? null;
    if (!anchor) return null;
    if (anchor instanceof Element && !anchor.isConnected) return null;
    return anchor;
  }
  const wrapper = triggerRef.value;
  if (!wrapper || !wrapper.isConnected) return null;
  if (wrapper.childElementCount === 1 && wrapper.firstElementChild) {
    return wrapper.firstElementChild;
  }
  return wrapper;
}

function restoreTriggerFocus() {
  if (isVirtual.value) return;
  const focusable = triggerRef.value?.querySelector<HTMLElement>(focusableTriggerSelector);
  (focusable ?? triggerRef.value)?.focus();
}

function handleOutsidePointerDown(event: PointerEvent) {
  if (props.trigger === "manual") return;
  const target = event.target as Node | null;
  if (!target) return;
  if (panelRef.value?.contains(target)) return;
  if (!isVirtual.value && triggerRef.value?.contains(target)) return;
  setOpen(false);
}

function handleOutsideContextMenu(event: MouseEvent) {
  if (props.trigger === "manual") return;
  const target = event.target as Node | null;
  if (!target) return;
  if (panelRef.value?.contains(target)) return;
  if (!isVirtual.value && triggerRef.value?.contains(target)) return;
  setOpen(false);
}

function bindDismissListeners() {
  if (props.trigger === "manual") return;
  if (!unregisterEsc) {
    unregisterEsc = registerEscDismiss(() => {
      setOpen(false, !isVirtual.value && props.trigger !== "hover");
    });
  }
  if (!outsideBound && typeof document !== "undefined") {
    document.addEventListener("pointerdown", handleOutsidePointerDown, true);
    document.addEventListener("contextmenu", handleOutsideContextMenu, true);
    outsideBound = true;
  }
}

function unbindDismissListeners() {
  unregisterEsc?.();
  unregisterEsc = undefined;
  if (outsideBound && typeof document !== "undefined") {
    document.removeEventListener("pointerdown", handleOutsidePointerDown, true);
    document.removeEventListener("contextmenu", handleOutsideContextMenu, true);
    outsideBound = false;
  }
}

function cleanupOverlay() {
  stopObserving?.();
  stopObserving = undefined;
  unbindDismissListeners();
  releaseZIndex?.();
  releaseZIndex = undefined;
}

function updatePosition() {
  if (unmounted || !isOpen.value) return;
  const anchor = getAnchor();
  if (!anchor) {
    hasValidAnchor.value = false;
    setOpen(false);
    deactivateOverlay();
    return;
  }
  if (!panelRef.value) return;
  const next = computeFloatingPosition(anchor, panelRef.value, {
    placement: props.placement,
    fallbackPlacements: props.fallbackPlacements,
    offset: props.offset,
  });
  position.value = {
    top: next.top,
    left: next.left,
    transformOrigin: next.transformOrigin,
  };
}

function bindObserver() {
  if (unmounted || !isOpen.value) return;
  stopObserving?.();
  stopObserving = undefined;
  const anchor = getAnchor();
  if (!anchor) {
    hasValidAnchor.value = false;
    setOpen(false);
    deactivateOverlay();
    return;
  }
  if (!panelRef.value) return;
  updatePosition();
  if (!props.lockPosition) {
    stopObserving = observeFloating(anchor, panelRef.value, updatePosition);
  }
}

async function activateOverlay() {
  if (unmounted || overlayActive) return;
  pendingRestoreFocus = false;
  if (!getAnchor()) {
    hasValidAnchor.value = false;
    setOpen(false);
    return;
  }
  hasValidAnchor.value = true;
  teleportTarget.value = resolveTeleportTarget();
  overlayActive = true;
  const token = ++openToken;
  const layer = acquireOverlayZIndex();
  zIndex.value = layer.zIndex;
  releaseZIndex = layer.release;
  bindDismissListeners();
  emit("show");
  await nextTick();
  if (unmounted || token !== openToken || !isOpen.value) return;
  bindObserver();
}

function deactivateOverlay() {
  hasValidAnchor.value = false;
  if (!overlayActive) return;
  overlayActive = false;
  openToken += 1;
  clearHoverTimer();
  cleanupOverlay();
  emit("hide");
  if (pendingRestoreFocus) {
    pendingRestoreFocus = false;
    restoreTriggerFocus();
  }
}

function setOpen(next: boolean, restoreFocus = false) {
  if (unmounted) return;
  if (next && (props.disabled || !getAnchor())) return;
  if (next === isOpen.value) return;
  if (next) teleportTarget.value = resolveTeleportTarget();
  if (!isControlled.value) internalOpen.value = next;
  pendingRestoreFocus = !next && restoreFocus;
  emit("update:visible", next);
  if (isControlled.value && pendingRestoreFocus) {
    void nextTick(() => {
      if (isOpen.value) pendingRestoreFocus = false;
    });
  }
}

function open() {
  clearHoverTimer();
  setOpen(true);
}

function close() {
  clearHoverTimer();
  setOpen(false);
}

function onTriggerClick(event: MouseEvent) {
  if (props.trigger !== "click" || props.disabled) return;
  const target = event.target as HTMLElement | null;
  if (target?.closest("[disabled], [aria-disabled='true']")) return;
  if (isOpen.value) setOpen(false);
  else setOpen(true);
}

function onTriggerMouseEnter() {
  if (props.trigger !== "hover" || props.disabled) return;
  if (findTriggerControl()?.matches("[disabled], [aria-disabled='true']")) return;
  clearHoverTimer();
  setOpen(true);
}

function onTriggerMouseLeave() {
  if (props.trigger !== "hover") return;
  scheduleHoverClose();
}

function onPanelMouseEnter() {
  if (props.trigger === "hover") clearHoverTimer();
}

function onPanelMouseLeave() {
  if (props.trigger === "hover") scheduleHoverClose();
}

watch(isOpen, next => {
  syncTriggerAria();
  if (next) void activateOverlay();
  else deactivateOverlay();
});

watch(
  () => props.disabled,
  disabled => {
    if (disabled) {
      pendingRestoreFocus = false;
      clearHoverTimer();
      if (isControlled.value && props.visible) emit("update:visible", false);
      internalOpen.value = false;
      deactivateOverlay();
    }
    syncTriggerAria();
  },
);

watch(
  () => props.trigger,
  () => {
    clearHoverTimer();
    if (!overlayActive) return;
    unbindDismissListeners();
    bindDismissListeners();
  },
);

watch(
  () => [props.appendTo, props.teleported],
  () => {
    teleportTarget.value = resolveTeleportTarget();
    if (isOpen.value) void nextTick(bindObserver);
  },
);

watch(
  () => [props.placement, props.fallbackPlacements, props.offset, props.width, props.lockPosition, props.virtualRef, isVirtual.value],
  () => {
    syncTriggerAria();
    if (!isOpen.value) return;
    if (!overlayActive) void activateOverlay();
    else void nextTick(bindObserver);
  },
);

watch(
  () => props.panelRole,
  () => {
    syncTriggerAria();
  },
);

onMounted(() => {
  syncTriggerAria();
  if (isOpen.value) void activateOverlay();
});

onUpdated(syncTriggerAria);

onBeforeUnmount(() => {
  unmounted = true;
  hasValidAnchor.value = false;
  openToken += 1;
  clearHoverTimer();
  cleanupOverlay();
  overlayActive = false;
  clearTriggerAria(ariaTarget);
  ariaTarget = null;
});

defineExpose({
  open,
  close,
  updatePosition,
});
</script>

<style scoped lang="scss">
.popoverTrigger {
  display: inline-flex;
  align-items: center;
}

.popoverSurface {
  position: fixed;
  box-sizing: border-box;
  max-width: calc(100vw - 24px);
  padding: var(--uiSpace12);
  border: none;
  border-radius: var(--uiRadiusLg);
  background: var(--uiGlassMenu);
  box-shadow: var(--uiShadowFloat);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontSans);
  outline: none;
}

.popoverTitle {
  margin-bottom: var(--uiSpace8);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBody);
  font-weight: 600;
  line-height: var(--uiLineBody);
}

// §9.2：从触发点 scale(0.96 → 1) + 淡入（Gentle），退出只淡出（效果弹簧）。
.popoverFade-enter-active {
  transition:
    opacity var(--uiDurationEffects) var(--uiEaseEffects),
    transform var(--uiDurationSpringGentle) var(--uiSpringGentle);
}

.popoverFade-leave-active {
  transition: opacity var(--uiDurationEffects) var(--uiEaseEffects);
}

.popoverFade-enter-from {
  opacity: 0;
  transform: scale(0.96);
}

// 思考强度滑块（thinkingSlider）自带表面与动效，保留它原来的入场曲线，不随本规范改动。
.popoverFade-enter-active.thinkingSliderPopper {
  transition:
    opacity var(--uiDurationBase) var(--uiEaseEnter),
    transform var(--uiDurationBase) var(--uiEaseEnter);
}

.popoverFade-leave-active.thinkingSliderPopper {
  transition: opacity var(--uiDurationFast) var(--uiEaseExit);
}

.popoverFade-enter-from.thinkingSliderPopper {
  opacity: 0;
  transform: scale(0.97);
}

.popoverFade-leave-to {
  opacity: 0;
}

@media (prefers-reduced-motion: reduce) {
  .popoverFade-enter-active,
  .popoverFade-leave-active {
    transition: none;
  }

  .popoverFade-enter-from {
    transform: none;
  }
}
</style>
