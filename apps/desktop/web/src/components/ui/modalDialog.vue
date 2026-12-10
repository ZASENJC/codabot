<template>
  <Teleport to="body">
    <Transition name="modalDialogFade" appear @afterEnter="onAfterEnter" @afterLeave="onAfterLeave">
      <div
        v-if="rendered"
        v-show="modelValue"
        class="modalDialogOverlay"
        :class="[modalClass, { alignTop: !alignCenter }]"
        data-modal-overlay
        :style="{ zIndex: overlayZIndex }"
        @pointerdown="onOverlayPointerDown"
        @pointercancel="onOverlayPointerCancel"
        @click="onOverlayClick">
        <div
          ref="panelRef"
          class="modalDialogPanel"
          :class="panelClass"
          :style="panelStyle"
          role="dialog"
          aria-modal="true"
          :aria-labelledby="hasTitle ? titleId : undefined"
          tabindex="-1"
          v-bind="panelAttrs"
          @keydown="onPanelKeydown">
          <div v-if="hasHeader" class="modalDialogHeader">
            <slot name="header" :titleId="titleId" titleClass="modalDialogTitle" :close="requestClose">
              <span v-if="title" :id="titleId" class="modalDialogTitle">{{ title }}</span>
            </slot>
            <button
              v-if="showClose"
              type="button"
              class="modalDialogClose"
              aria-label="关闭"
              @click="requestClose">
              <icon-x :size="16" aria-hidden="true" />
            </button>
          </div>
          <div class="modalDialogBody">
            <slot />
          </div>
          <div v-if="$slots.footer" class="modalDialogFooter">
            <slot name="footer" />
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<script lang="ts">
let scrollLockCount = 0;
let savedBodyOverflow = "";

function lockBodyScroll() {
  if (typeof document === "undefined") return;
  if (scrollLockCount === 0) {
    savedBodyOverflow = document.body.style.overflow;
    document.body.style.overflow = "hidden";
  }
  scrollLockCount += 1;
}

function unlockBodyScroll() {
  if (typeof document === "undefined" || scrollLockCount === 0) return;
  scrollLockCount -= 1;
  if (scrollLockCount === 0) {
    document.body.style.overflow = savedBodyOverflow;
  }
}
</script>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useAttrs, useId, useSlots, watch, type StyleValue } from "vue";
import { IconX } from "@tabler/icons-vue";
import { acquireOverlayZIndex, registerEscDismiss } from "@/lib/floating";

defineOptions({ inheritAttrs: false });

const props = withDefaults(defineProps<{
  modelValue: boolean;
  title?: string;
  width?: string;
  alignCenter?: boolean;
  destroyOnClose?: boolean;
  showClose?: boolean;
  closeOnClickModal?: boolean;
  closeOnPressEscape?: boolean;
  beforeClose?: (done: () => void) => void;
  modalClass?: string;
  dialogClass?: string | Record<string, boolean> | string[];
}>(), {
  width: "420px",
  alignCenter: true,
  destroyOnClose: false,
  showClose: true,
  closeOnClickModal: true,
  closeOnPressEscape: true,
});

const emit = defineEmits<{
  "update:modelValue": [value: boolean];
  open: [];
  opened: [];
  close: [];
  closed: [];
}>();

const attrs = useAttrs();
const slots = useSlots();
const titleId = useId();
const panelRef = ref<HTMLElement>();
const rendered = ref(props.modelValue);
const overlayZIndex = ref(0);

const hasTitle = computed(() => Boolean(slots.header || props.title));
const hasHeader = computed(() => Boolean(slots.header || props.title || props.showClose));
const panelClass = computed(() => [attrs.class, props.dialogClass]);
const panelStyle = computed<StyleValue>(() => [{ width: props.width }, attrs.style as StyleValue]);
const panelAttrs = computed(() => {
  const { class: _class, style: _style, ...rest } = attrs;
  return rest;
});

const focusableSelector = [
  "a[href]",
  "button:not(:disabled)",
  "input:not(:disabled):not([type='hidden'])",
  "select:not(:disabled)",
  "textarea:not(:disabled)",
  "[tabindex]:not([tabindex='-1'])",
].join(",");

// 覆盖桌面（140ms）与移动端（280ms）离场过渡；WebView 切后台或动画中断导致 transitionend 丢失时兜底收尾。
const leaveFallbackMs = 340;

let openActive = false;
let scrollLocked = false;
let overlayPointerDown = false;
let leaveFinished = false;
let leaveFallbackTimer: ReturnType<typeof setTimeout> | undefined;
let releaseZIndex: (() => void) | undefined;
let unregisterEsc: (() => void) | undefined;
let previousActiveElement: HTMLElement | null = null;

function getFocusableElements(container: HTMLElement): HTMLElement[] {
  return Array.from(container.querySelectorAll<HTMLElement>(focusableSelector)).filter(element => {
    if (element.hidden || element.closest("[inert]")) return false;
    return element.getClientRects().length > 0;
  });
}

function restorePreviousFocus() {
  const target = previousActiveElement;
  previousActiveElement = null;
  if (!target || !target.isConnected) return;
  const active = document.activeElement;
  if (!active || active === document.body || panelRef.value?.contains(active)) {
    target.focus({ preventScroll: true });
  }
}

function releaseOverlayZIndex() {
  releaseZIndex?.();
  releaseZIndex = undefined;
}

function clearLeaveFallback() {
  if (leaveFallbackTimer !== undefined) {
    clearTimeout(leaveFallbackTimer);
    leaveFallbackTimer = undefined;
  }
}

function finishLeave() {
  clearLeaveFallback();
  if (props.modelValue || leaveFinished) return;
  leaveFinished = true;
  releaseOverlayZIndex();
  if (props.destroyOnClose) rendered.value = false;
  emit("closed");
}

function scheduleLeaveFallback() {
  clearLeaveFallback();
  if (leaveFinished) return;
  leaveFallbackTimer = setTimeout(() => {
    leaveFallbackTimer = undefined;
    finishLeave();
  }, leaveFallbackMs);
}

function activate() {
  clearLeaveFallback();
  leaveFinished = false;
  if (openActive) return;
  openActive = true;
  rendered.value = true;
  previousActiveElement = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  releaseOverlayZIndex();
  const overlay = acquireOverlayZIndex();
  overlayZIndex.value = overlay.zIndex;
  releaseZIndex = overlay.release;
  unregisterEsc = registerEscDismiss(() => {
    if (props.closeOnPressEscape) requestClose();
  });
  if (!scrollLocked) {
    lockBodyScroll();
    scrollLocked = true;
  }
  emit("open");
  void nextTick(() => {
    if (!openActive) return;
    const panel = panelRef.value;
    if (panel && !panel.contains(document.activeElement)) {
      panel.focus({ preventScroll: true });
    }
  });
}

function deactivate(emitClose = true) {
  if (!openActive) return;
  openActive = false;
  overlayPointerDown = false;
  unregisterEsc?.();
  unregisterEsc = undefined;
  if (scrollLocked) {
    unlockBodyScroll();
    scrollLocked = false;
  }
  restorePreviousFocus();
  if (emitClose) emit("close");
}

function finishClose() {
  if (!openActive && !props.modelValue) return;
  emit("update:modelValue", false);
  deactivate(true);
}

function requestClose() {
  if (!openActive) return;
  if (props.beforeClose) {
    props.beforeClose(finishClose);
    return;
  }
  finishClose();
}

function onOverlayPointerDown(event: PointerEvent) {
  overlayPointerDown = event.target === event.currentTarget;
}

function onOverlayPointerCancel() {
  overlayPointerDown = false;
}

function onOverlayClick(event: MouseEvent) {
  const startedOnOverlay = overlayPointerDown;
  overlayPointerDown = false;
  if (!startedOnOverlay || event.target !== event.currentTarget || !props.closeOnClickModal) return;
  requestClose();
}

function onPanelKeydown(event: KeyboardEvent) {
  if (event.key !== "Tab" || event.ctrlKey || event.metaKey || event.altKey) return;
  const panel = panelRef.value;
  if (!panel) return;
  const focusables = getFocusableElements(panel);
  if (!focusables.length) {
    event.preventDefault();
    panel.focus({ preventScroll: true });
    return;
  }
  const first = focusables[0]!;
  const last = focusables[focusables.length - 1]!;
  const active = document.activeElement;
  if (event.shiftKey) {
    if (active === first || active === panel || !panel.contains(active)) {
      event.preventDefault();
      last.focus();
    }
    return;
  }
  if (active === last || !panel.contains(active)) {
    event.preventDefault();
    first.focus();
  }
}

function onAfterEnter() {
  if (props.modelValue) emit("opened");
}

function onAfterLeave() {
  finishLeave();
}

watch(() => props.modelValue, (visible, previous) => {
  if (visible) {
    activate();
    return;
  }
  deactivate(true);
  if (previous) scheduleLeaveFallback();
});

onMounted(() => {
  if (props.modelValue) activate();
});

onBeforeUnmount(() => {
  clearLeaveFallback();
  leaveFinished = true;
  deactivate(true);
  releaseOverlayZIndex();
});

defineExpose({ close: requestClose });
</script>

<style lang="scss">
@use "./interaction" as *;

.modalDialogOverlay {
  position: fixed;
  inset: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  box-sizing: border-box;
  padding: 16px;
  overflow: auto;
  background: var(--uiScrim);

  &.alignTop {
    align-items: flex-start;
  }
}

.modalDialogPanel {
  position: relative;
  box-sizing: border-box;
  max-width: calc(100vw - 32px);
  border: none;
  // 设计规范 §11.3：对话框圆角 xl 28、内边距 24、Modal 阴影。
  border-radius: var(--uiRadiusXl);
  padding: var(--uiSpace24);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowModal);
  color: var(--uiTextPrimary);
  outline: none;
}

.modalDialogHeader {
  padding: 0 0 12px;
  -webkit-user-select: none;
  user-select: none;
}

.modalDialogTitle {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontTitle);
  line-height: var(--uiLineTitle);
  font-weight: 600;
  letter-spacing: -0.012em;
  font-variation-settings: "ROND" var(--uiRondTitle);
}

.modalDialogBody {
  color: var(--uiTextPrimary);
}

.modalDialogClose {
  position: absolute;
  top: 18px;
  right: 18px;
  display: grid;
  place-items: center;
  width: var(--uiControlSm);
  height: var(--uiControlSm);
  padding: 0;
  border: none;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  cursor: pointer;
  touch-action: manipulation;
  transition: color var(--uiDurationFast) var(--uiEaseStandard);

  @include stateLayer;

  &:hover,
  &:focus-visible {
    outline: none;
    color: var(--uiTextPrimary);
  }

  @media (max-width: 640px), (hover: none) and (pointer: coarse) {
    &::before {
      content: "";
      position: absolute;
      top: 50%;
      left: 50%;
      width: 44px;
      height: 44px;
      transform: translate(-50%, -50%);
    }
  }
}

.modalDialogFade-enter-active {
  transition: opacity var(--uiDurationSlow) var(--uiEaseEnter);

  .modalDialogPanel {
    transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);
  }
}

.modalDialogFade-leave-active {
  transition: opacity var(--modalDialogTransitionDuration, var(--uiDurationFast)) var(--uiEaseExit);
  pointer-events: none;
}

.modalDialogFade-enter-from {
  opacity: 0;

  .modalDialogPanel {
    transform: scale(0.97);
  }
}

.modalDialogFade-leave-to {
  opacity: 0;
}

@media (prefers-reduced-motion: reduce) {
  .modalDialogClose {
    transition: none;
  }

  .modalDialogFade-enter-active,
  .modalDialogFade-leave-active {
    transition: none;

    .modalDialogPanel {
      transition: none;
    }
  }

  .modalDialogFade-enter-from .modalDialogPanel {
    transform: none;
  }
}
</style>
