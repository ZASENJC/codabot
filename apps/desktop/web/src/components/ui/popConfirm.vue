<template>
  <span ref="triggerRef" class="popConfirmTrigger" @click="onTriggerClick">
    <slot name="reference" />
  </span>
  <Teleport to="body">
    <Transition name="popConfirmFade">
      <div
        v-if="open"
        ref="floatingRef"
        class="popConfirmSurface"
        role="alertdialog"
        aria-modal="false"
        :aria-labelledby="titleId"
        tabindex="-1"
        :style="floatingStyle">
        <p :id="titleId" class="popConfirmTitle">{{ title }}</p>
        <div class="popConfirmActions">
          <actionButton variant="secondary" size="compact" @click="onCancel">
            {{ cancelButtonText }}
          </actionButton>
          <actionButton :variant="resolvedConfirmVariant" size="compact" @click="onConfirm">
            <icon-alert-triangle v-if="resolvedConfirmVariant === 'danger'" :size="14" aria-hidden="true" />
            <span>{{ confirmButtonText }}</span>
          </actionButton>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, useId, watch } from "vue";
import { IconAlertTriangle } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import {
  acquireOverlayZIndex,
  computeFloatingPosition,
  observeFloating,
  registerEscDismiss,
  type FloatingPlacement,
} from "@/lib/floating";

const props = withDefaults(
  defineProps<{
    title: string;
    width?: number | string;
    confirmButtonText?: string;
    cancelButtonText?: string;
    confirmButtonType?: "primary" | "danger";
    tone?: "default" | "danger";
    confirmVariant?: "ink" | "brand" | "danger";
    placement?: FloatingPlacement;
    disabled?: boolean;
  }>(),
  {
    width: 240,
    confirmButtonText: "确定",
    cancelButtonText: "取消",
    confirmButtonType: "primary",
    tone: "default",
    confirmVariant: undefined,
    placement: "top",
    disabled: false,
  },
);

const resolvedConfirmVariant = computed<"ink" | "brand" | "danger">(() => {
  if (props.confirmVariant) return props.confirmVariant;
  if (props.tone === "danger" || props.confirmButtonType === "danger") return "danger";
  return "ink";
});

const emit = defineEmits<{
  confirm: [];
  cancel: [];
}>();

const titleId = useId();
const triggerRef = ref<HTMLElement | null>(null);
const floatingRef = ref<HTMLElement | null>(null);
const open = ref(false);
const position = ref({ top: 0, left: 0, transformOrigin: "bottom center" });
const zIndex = ref(2050);

let stopObserving: (() => void) | undefined;
let unregisterEsc: (() => void) | undefined;
let releaseZIndex: (() => void) | undefined;
let outsideBound = false;

const resolvedWidth = computed(() => {
  if (typeof props.width === "number") return `${props.width}px`;
  const trimmed = props.width.trim();
  return /^\d+$/.test(trimmed) ? `${trimmed}px` : trimmed;
});

const floatingStyle = computed(() => ({
  top: `${position.value.top}px`,
  left: `${position.value.left}px`,
  width: resolvedWidth.value,
  transformOrigin: position.value.transformOrigin,
  zIndex: zIndex.value,
}));

function restoreTriggerFocus() {
  const focusable = triggerRef.value?.querySelector<HTMLElement>(
    "button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex='-1'])",
  );
  (focusable ?? triggerRef.value)?.focus();
}

function handleOutsidePointerDown(event: PointerEvent) {
  const target = event.target as Node | null;
  if (!target) return;
  if (floatingRef.value?.contains(target) || triggerRef.value?.contains(target)) return;
  open.value = false;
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
    outsideBound = false;
  }
}

function updatePosition() {
  if (!triggerRef.value || !floatingRef.value) return;
  const next = computeFloatingPosition(triggerRef.value, floatingRef.value, {
    placement: props.placement,
    offset: 8,
  });
  position.value = {
    top: next.top,
    left: next.left,
    transformOrigin: next.transformOrigin,
  };
}

function onTriggerClick(event: MouseEvent) {
  if (props.disabled) return;
  const target = event.target as HTMLElement | null;
  if (target?.closest("[disabled], [aria-disabled='true']")) return;
  open.value = !open.value;
}

function onConfirm() {
  open.value = false;
  emit("confirm");
}

function onCancel() {
  open.value = false;
  emit("cancel");
}

watch(
  () => props.disabled,
  disabled => {
    if (disabled) open.value = false;
  },
);

watch(open, async visible => {
  if (!visible) {
    cleanupOverlay();
    return;
  }
  const layer = acquireOverlayZIndex();
  zIndex.value = layer.zIndex;
  releaseZIndex = layer.release;
  unregisterEsc = registerEscDismiss(() => {
    open.value = false;
    restoreTriggerFocus();
  });
  if (typeof document !== "undefined" && !outsideBound) {
    document.addEventListener("pointerdown", handleOutsidePointerDown, true);
    outsideBound = true;
  }
  await nextTick();
  if (!open.value || !triggerRef.value || !floatingRef.value) return;
  updatePosition();
  stopObserving = observeFloating(triggerRef.value, floatingRef.value, updatePosition);
});

watch([() => props.placement, () => props.width, () => props.title], () => {
  if (open.value) void nextTick(updatePosition);
});

onBeforeUnmount(() => {
  cleanupOverlay();
});
</script>

<style scoped lang="scss">
.popConfirmTrigger {
  display: inline-flex;
  align-items: center;
}

.popConfirmSurface {
  position: fixed;
  box-sizing: border-box;
  max-width: calc(100vw - 24px);
  padding: var(--uiSpace16);
  border: none;
  border-radius: var(--uiRadiusLg);
  background: var(--uiGlassMenu);
  box-shadow: var(--uiShadowFloat);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontSans);
  outline: none;

  .popConfirmTitle {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    overflow-wrap: anywhere;
  }

  .popConfirmActions {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: var(--uiSpace8);
    margin-top: var(--uiSpace12);
  }
}

// §9.2：从触发点 scale(0.96 → 1) + 淡入（Gentle），退出只淡出（效果弹簧）。
.popConfirmFade-enter-active {
  transition:
    opacity var(--uiDurationEffects) var(--uiEaseEffects),
    transform var(--uiDurationSpringGentle) var(--uiSpringGentle);
}

.popConfirmFade-leave-active {
  transition: opacity var(--uiDurationEffects) var(--uiEaseEffects);
}

.popConfirmFade-enter-from {
  opacity: 0;
  transform: scale(0.96);
}

.popConfirmFade-leave-to {
  opacity: 0;
}

@media (prefers-reduced-motion: reduce) {
  .popConfirmFade-enter-active,
  .popConfirmFade-leave-active {
    transition: none;
  }

  .popConfirmFade-enter-from {
    transform: none;
  }
}
</style>
