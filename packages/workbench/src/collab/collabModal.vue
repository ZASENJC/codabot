<template>
  <teleport to="body">
    <transition name="collabModalFade">
      <div
        v-if="modelValue"
        class="collabModalBackdrop"
        :style="{ zIndex: backdropZIndex }"
        role="presentation"
        @mousedown.self="onBackdropClick">
        <section
          ref="panelRef"
          class="collabModalPanel"
          :class="{ wide, bare }"
          :style="panelStyle"
          role="dialog"
          aria-modal="true"
          :aria-labelledby="titleId"
          tabindex="-1">
          <header v-if="!bare" class="collabModalHeader">
            <div class="collabModalTitleRow">
              <slot name="badge" />
              <h2 :id="titleId" class="collabModalTitle">{{ title }}</h2>
            </div>
            <button
              type="button"
              class="collabModalClose"
              aria-label="关闭弹窗"
              @click="close">
              <icon-x :size="16" aria-hidden="true" />
            </button>
          </header>
          <div class="collabModalBody">
            <slot />
          </div>
          <footer v-if="$slots.footer" class="collabModalFooter">
            <slot name="footer" />
          </footer>
        </section>
      </div>
    </transition>
  </teleport>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { IconX } from "@tabler/icons-vue";

const props = withDefaults(defineProps<{
  modelValue: boolean;
  title?: string;
  width?: string;
  wide?: boolean;
  bare?: boolean;
  closeOnBackdrop?: boolean;
}>(), {
  title: "",
  width: "520px",
  wide: false,
  bare: false,
  closeOnBackdrop: true,
});

const emit = defineEmits<{ "update:modelValue": [value: boolean]; close: [] }>();
const panelRef = ref<HTMLElement>();
const titleId = `collabModalTitle-${Math.random().toString(36).slice(2, 9)}`;
const backdropZIndex = ref(2050);

const panelStyle = computed(() => ({
  "--collabModalWidth": props.width,
}));

function computeBackdropZIndex() {
  if (typeof document === "undefined") return 2050;
  let highest = 2050;
  for (const el of document.querySelectorAll<HTMLElement>(".modalDialogOverlay, .collabModalBackdrop")) {
    const z = Number.parseInt(window.getComputedStyle(el).zIndex, 10);
    if (Number.isFinite(z) && z > highest) highest = z;
  }
  return highest;
}

function close() {
  emit("update:modelValue", false);
  emit("close");
}

function onBackdropClick() {
  if (props.closeOnBackdrop) close();
}

function hasOpenFloatingOverlay() {
  if (typeof document === "undefined") return false;
  for (const el of document.querySelectorAll<HTMLElement>(".dropdownMenuSurface, .popoverSurface, .selectPopper, .popConfirmSurface")) {
    if (window.getComputedStyle(el).display !== "none") return true;
  }
  return false;
}

function onKeydown(event: KeyboardEvent) {
  if (event.defaultPrevented || event.key !== "Escape" || !props.modelValue) return;
  // 浮层菜单/下拉优先响应 Esc，不直接关闭外层弹窗。
  if (hasOpenFloatingOverlay()) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  close();
}

watch(
  () => props.modelValue,
  async open => {
    if (open) {
      backdropZIndex.value = computeBackdropZIndex();
      window.addEventListener("keydown", onKeydown, true);
      await nextTick();
      panelRef.value?.focus({ preventScroll: true });
    } else {
      window.removeEventListener("keydown", onKeydown, true);
    }
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeydown, true);
});
</script>

<style scoped lang="scss">
.collabModalBackdrop {
  position: fixed;
  inset: 0;
  z-index: 2050;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: var(--uiSpace16);
  background: var(--uiScrim);
}

.collabModalPanel {
  display: flex;
  flex-direction: column;
  width: min(var(--collabModalWidth, 520px), calc(100vw - 32px));
  max-height: min(86vh, 780px);
  overflow: hidden;
  border-radius: var(--uiRadiusLg);
  background: var(--uiBgElevated);
  color: var(--uiTextPrimary);
  box-shadow: var(--uiSurfaceRim, 0 0 0 0 transparent), var(--uiShadowDialog);
  outline: none;

  &.wide {
    width: min(var(--collabModalWidth, 860px), calc(100vw - 32px));
  }

  &.bare .collabModalBody {
    padding: 0;
  }
}

.collabModalHeader {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
  padding: var(--uiSpace20) var(--uiSpace20) var(--uiSpace16);
}

.collabModalTitleRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace10);
  min-width: 0;
}

.collabModalTitle {
  margin: 0;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontTitle);
  font-weight: 600;
  line-height: var(--uiLineTitle);
  letter-spacing: -0.012em;
}

.collabModalClose {
  position: relative;
  display: grid;
  place-items: center;
  flex-shrink: 0;
  width: 28px;
  height: 28px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  cursor: pointer;
  touch-action: manipulation;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFillStrong);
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

.collabModalBody {
  flex: 1 1 auto;
  min-height: 0;
  overflow: auto;
  padding: 0 var(--uiSpace20) var(--uiSpace20);
}

.collabModalFooter {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: flex-end;
  gap: var(--uiSpace8);
  padding: var(--uiSpace16) var(--uiSpace20) var(--uiSpace20);
}

@media (max-width: 640px) {
  .collabModalBackdrop {
    align-items: flex-end;
    padding: 0;
  }

  .collabModalPanel {
    position: relative;
    width: 100%;
    max-height: 90dvh;
    padding-top: var(--uiSpace12);
    border-radius: var(--uiRadiusLg) var(--uiRadiusLg) 0 0;
    padding-bottom: env(safe-area-inset-bottom);

    &::before {
      content: "";
      position: absolute;
      top: var(--uiSpace8);
      left: 50%;
      width: 36px;
      height: 4px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillStrong);
      transform: translateX(-50%);
      pointer-events: none;
    }
  }

  .collabModalFooter {
    flex-direction: column-reverse;
    align-items: stretch;

    :deep(> .actionButton) {
      width: 100%;
      height: 40px;
    }
  }
}

.collabModalFade-enter-active {
  transition: opacity var(--uiDurationBase) var(--uiEaseOutExpo);
}
.collabModalFade-leave-active {
  transition: opacity var(--uiDurationFast) var(--uiEaseExit);
}
.collabModalFade-enter-from,
.collabModalFade-leave-to {
  opacity: 0;
}

@media (prefers-reduced-motion: reduce) {
  .collabModalClose,
  .collabModalFade-enter-active,
  .collabModalFade-leave-active {
    transition: none;
  }
}
</style>
