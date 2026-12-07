<template>
  <span
    ref="triggerRef"
    class="tooltipTrigger"
    :aria-describedby="open ? tooltipId : undefined"
    @mouseenter="onTriggerEnter"
    @mouseleave="onTriggerLeave"
    @focusin="onFocusIn"
    @focusout="onFocusOut">
    <slot />
  </span>
  <Teleport to="body">
    <Transition name="tooltipFade">
      <div
        v-if="open"
        :id="tooltipId"
        ref="floatingRef"
        class="tooltipSurface"
        :class="{ nonEnterable: !enterable }"
        role="tooltip"
        :style="floatingStyle"
        @mouseenter="onFloatingEnter"
        @mouseleave="onFloatingLeave">
        <slot name="content">{{ content }}</slot>
      </div>
    </Transition>
  </Teleport>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, useId, useSlots, watch } from "vue";
import {
  acquireOverlayZIndex,
  computeFloatingPosition,
  observeFloating,
  registerEscDismiss,
  type FloatingPlacement,
} from "@/lib/floating";

const props = withDefaults(
  defineProps<{
    content?: string;
    placement?: FloatingPlacement;
    disabled?: boolean;
    showAfter?: number;
    enterable?: boolean;
    offset?: number;
  }>(),
  {
    content: "",
    placement: "top",
    disabled: false,
    showAfter: 400,
    enterable: true,
    offset: 6,
  },
);

const slots = useSlots();
const tooltipId = useId();
const triggerRef = ref<HTMLElement | null>(null);
const floatingRef = ref<HTMLElement | null>(null);
const open = ref(false);
const position = ref({ top: 0, left: 0, transformOrigin: "bottom center" });
const zIndex = ref(2050);

let openTimer: ReturnType<typeof setTimeout> | undefined;
let closeTimer: ReturnType<typeof setTimeout> | undefined;
let stopObserving: (() => void) | undefined;
let unregisterEsc: (() => void) | undefined;
let releaseZIndex: (() => void) | undefined;

const hasContent = computed(() => Boolean(slots.content || props.content?.trim()));
const floatingStyle = computed(() => ({
  top: `${position.value.top}px`,
  left: `${position.value.left}px`,
  transformOrigin: position.value.transformOrigin,
  zIndex: zIndex.value,
}));

function clearTimers() {
  if (openTimer !== undefined) {
    clearTimeout(openTimer);
    openTimer = undefined;
  }
  if (closeTimer !== undefined) {
    clearTimeout(closeTimer);
    closeTimer = undefined;
  }
}

function cleanupOverlay() {
  stopObserving?.();
  stopObserving = undefined;
  unregisterEsc?.();
  unregisterEsc = undefined;
  releaseZIndex?.();
  releaseZIndex = undefined;
}

function closeNow() {
  clearTimers();
  open.value = false;
}

function updatePosition() {
  if (!triggerRef.value || !floatingRef.value) return;
  const next = computeFloatingPosition(triggerRef.value, floatingRef.value, {
    placement: props.placement,
    offset: props.offset,
  });
  position.value = {
    top: next.top,
    left: next.left,
    transformOrigin: next.transformOrigin,
  };
}

function onTriggerEnter() {
  clearTimers();
  if (props.disabled || !hasContent.value) return;
  if (props.showAfter > 0) {
    openTimer = setTimeout(() => {
      openTimer = undefined;
      if (!props.disabled && hasContent.value) open.value = true;
    }, props.showAfter);
  } else {
    open.value = true;
  }
}

function onTriggerLeave() {
  clearTimers();
  if (!open.value) return;
  if (props.enterable) {
    closeTimer = setTimeout(() => {
      closeTimer = undefined;
      open.value = false;
    }, 80);
  } else {
    open.value = false;
  }
}

function onFloatingEnter() {
  if (!props.enterable) return;
  if (closeTimer !== undefined) {
    clearTimeout(closeTimer);
    closeTimer = undefined;
  }
}

function onFloatingLeave() {
  if (!props.enterable) return;
  onTriggerLeave();
}

function onFocusIn() {
  clearTimers();
  if (props.disabled || !hasContent.value) return;
  open.value = true;
}

function onFocusOut(event: FocusEvent) {
  const nextTarget = event.relatedTarget as Node | null;
  if (nextTarget && (triggerRef.value?.contains(nextTarget) || floatingRef.value?.contains(nextTarget))) return;
  closeNow();
}

watch([() => props.disabled, hasContent], ([disabled, available]) => {
  if (disabled || !available) closeNow();
});

watch(open, async visible => {
  if (!visible) {
    cleanupOverlay();
    return;
  }
  const layer = acquireOverlayZIndex();
  zIndex.value = layer.zIndex;
  releaseZIndex = layer.release;
  unregisterEsc = registerEscDismiss(() => closeNow());
  await nextTick();
  if (!open.value || !triggerRef.value || !floatingRef.value) return;
  updatePosition();
  stopObserving = observeFloating(triggerRef.value, floatingRef.value, updatePosition);
});

watch([() => props.placement, () => props.offset, () => props.content], () => {
  if (open.value) void nextTick(updatePosition);
});

onBeforeUnmount(() => {
  clearTimers();
  cleanupOverlay();
});
</script>

<style scoped lang="scss">
.tooltipTrigger {
  display: inline-flex;
  align-items: center;
  max-width: 100%;
  vertical-align: middle;
}

.tooltipSurface {
  position: fixed;
  box-sizing: border-box;
  max-width: min(280px, calc(100vw - 24px));
  padding: var(--uiSpace6) var(--uiSpace10);
  border: none;
  // 设计规范 §11.3（D67）：反色面、无阴影，12/16 500。
  border-radius: var(--uiRadiusSm);
  background: var(--uiInverseSurface);
  color: var(--uiInverseText);
  font-family: var(--uiFontSans);
  font-size: var(--uiFontLabel);
  font-weight: 500;
  line-height: var(--uiLineLabel);
  overflow-wrap: anywhere;
  -webkit-user-select: none;
  user-select: none;

  &.nonEnterable {
    pointer-events: none;
  }
}

.tooltipFade-enter-active {
  transition:
    opacity var(--uiDurationEffects) var(--uiEaseEffects),
    transform var(--uiDurationSpringGentle) var(--uiSpringGentle);
}

.tooltipFade-leave-active {
  transition: opacity var(--uiDurationEffects) var(--uiEaseEffects);
}

.tooltipFade-enter-from {
  opacity: 0;
  transform: scale(0.96);
}

.tooltipFade-leave-to {
  opacity: 0;
}

@media (prefers-reduced-motion: reduce) {
  .tooltipFade-enter-active,
  .tooltipFade-leave-active {
    transition: none;
  }

  .tooltipFade-enter-from {
    transform: none;
  }
}
</style>
