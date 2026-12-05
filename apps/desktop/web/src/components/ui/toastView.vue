<template>
  <TransitionGroup name="toastList" tag="div" class="toastContainer" aria-relevant="additions removals">
    <template v-for="item in items">
      <archiveToast
        v-if="item.kind === 'archive' && item.archive"
        :key="item.id"
        :id="item.id"
        :config="item.archive"
        :onClose="onClose" />
      <div
        v-else
        :key="item.id"
        class="toastItem"
        :class="[item.type, item.customClass, { hasTitle: !!item.title, isClickable: !!item.onClick }]"
        :role="item.polite || (item.type !== 'error' && item.type !== 'warning') ? 'status' : 'alert'"
        :aria-live="item.polite || (item.type !== 'error' && item.type !== 'warning') ? 'polite' : 'assertive'"
        @mouseenter="onPause(item.id, 'hover')"
        @mouseleave="onResume(item.id, 'hover')"
        @focusin="onPause(item.id, 'focus')"
        @focusout="onFocusOut(item.id, $event)"
        @keydown.esc.stop="item.showClose && onClose(item.id)">
        <component :is="statusIcons[item.type]" class="toastIcon" :size="16" aria-hidden="true" />
        <div
          v-if="item.title || item.onClick"
          class="toastBody"
          :class="{ isClickable: !!item.onClick }"
          :role="item.onClick ? 'button' : undefined"
          :tabindex="item.onClick ? 0 : undefined"
          @click="onItemClick(item)"
          @keydown.enter.prevent="onItemClick(item)"
          @keydown.space.prevent="onItemClick(item)">
          <div v-if="item.title" class="toastTitle">{{ item.title }}</div>
          <div v-if="item.message" class="toastMessage">{{ item.message }}</div>
        </div>
        <span v-else class="toastMessage">{{ item.message }}</span>
        <button
          v-if="item.showClose"
          type="button"
          class="toastCloseButton"
          :aria-label="closeLabel"
          @click="onClose(item.id)">
          <icon-x :size="14" aria-hidden="true" />
        </button>
      </div>
    </template>
  </TransitionGroup>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconAlertCircle, IconAlertTriangle, IconCircleCheck, IconInfoCircle, IconX } from "@tabler/icons-vue";
import { translate } from "@coda/i18n/vue";
import archiveToast from "./archiveToast.vue";
import type { ToastItem, ToastPauseSource, ToastType } from "./toast";

const props = defineProps<{
  items: ToastItem[];
  onClose: (id: number) => void;
  onPause: (id: number, source: ToastPauseSource) => void;
  onResume: (id: number, source: ToastPauseSource) => void;
}>();

function onFocusOut(id: number, event: FocusEvent) {
  const currentTarget = event.currentTarget as HTMLElement | null;
  const relatedTarget = event.relatedTarget as Node | null;
  if (currentTarget && relatedTarget && currentTarget.contains(relatedTarget)) return;
  props.onResume(id, "focus");
}

function onItemClick(item: ToastItem) {
  item.onClick?.();
}

const statusIcons: Record<ToastType, typeof IconInfoCircle> = {
  error: IconAlertCircle,
  warning: IconAlertTriangle,
  success: IconCircleCheck,
  info: IconInfoCircle,
};

const closeLabel = computed(() => translate("关闭"));
</script>

<style scoped lang="scss">
.toastContainer {
  position: fixed;
  top: calc(max(var(--windowInsetTop, 0px), env(safe-area-inset-top, 0px)) + 16px);
  left: 50%;
  z-index: var(--uiZNotification);
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--uiSpace8);
  width: max-content;
  max-width: calc(100vw - 24px);
  transform: translateX(-50%);
  pointer-events: none;
}

.toastItem {
  display: inline-flex;
  align-items: flex-start;
  gap: var(--uiSpace8);
  box-sizing: border-box;
  max-width: min(460px, calc(100vw - 24px));
  padding: 10px 14px;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
  color: var(--uiTextSecondary);
  font-family: var(--uiFontSans);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  pointer-events: auto;

  &.error {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);

    .toastIcon {
      color: var(--uiDangerIcon);
    }
  }

  &.warning {
    background: var(--uiWarningTint);
    color: var(--uiWarningText);

    .toastIcon {
      color: var(--uiWarningIcon);
    }
  }

  &.success {
    background: var(--uiSuccessTint);
    color: var(--uiSuccessText);

    .toastIcon {
      color: var(--uiSuccessIcon);
    }
  }

  &.info {
    background: var(--uiInfoTint);
    color: var(--uiInfoText);

    .toastIcon {
      color: var(--uiInfoIcon);
    }
  }

  &.isClickable {
    min-height: 44px;
    align-items: center;
  }

  .toastIcon {
    flex-shrink: 0;
    margin-top: 2px;
  }

  .toastBody {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 2px;
    min-width: 0;

    &.isClickable {
      margin: -2px -4px;
      padding: 2px 4px;
      cursor: pointer;
      border-radius: var(--uiRadiusSm);
      touch-action: manipulation;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:focus-visible {
        outline: none;
        background: var(--uiFillDefault);
      }
    }

    .toastTitle {
      font-size: var(--uiFontBody);
      font-weight: 600;
      line-height: var(--uiLineTitleSm);
    }

    .toastMessage {
      white-space: pre-line;
    }
  }

  .toastMessage {
    flex: 1;
    min-width: 0;
    word-break: break-word;
    overflow-wrap: anywhere;
  }

  .toastCloseButton {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    width: var(--uiSpace24);
    height: var(--uiSpace24);
    margin: -2px -6px -2px 0;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: currentColor;
    cursor: pointer;
    touch-action: manipulation;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover {
      background: var(--uiFillDefault);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFillStrong);
    }

    &:active {
      background: var(--uiFillStrong);
    }

    @media (max-width: 640px), (hover: none) and (pointer: coarse) {
      &::before {
        position: absolute;
        top: 50%;
        left: 50%;
        width: max(100%, 44px);
        height: max(100%, 44px);
        transform: translate(-50%, -50%);
        content: "";
      }
    }
  }
}

.toastList-enter-active {
  transition:
    opacity var(--uiDurationBase) var(--uiEaseOutExpo),
    transform var(--uiDurationSpringGentle) var(--uiSpringGentle);

  &.error {
    transition:
      opacity var(--uiDurationBase) var(--uiEaseOutExpo),
      transform var(--uiDurationSpringPlayful) var(--uiSpringPlayful);
  }
}

.toastList-leave-active {
  transition:
    opacity var(--uiDurationFast) var(--uiEaseExit),
    transform var(--uiDurationFast) var(--uiEaseExit);
}

.toastList-move {
  transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle);
}

.toastList-enter-from,
.toastList-leave-to {
  opacity: 0;
  transform: translate3d(0, -12px, 0);
}

@media (prefers-reduced-motion: reduce) {
  .toastItem .toastBody.isClickable,
  .toastItem .toastCloseButton,
  .toastList-enter-active,
  .toastList-leave-active,
  .toastList-move {
    transition: none;
  }

  .toastList-enter-from,
  .toastList-leave-to {
    transform: none;
  }
}
</style>
