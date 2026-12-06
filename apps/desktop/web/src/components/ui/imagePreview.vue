<template>
  <div
    ref="triggerRef"
    class="imagePreview"
    :class="[rootClass, { isPreviewable: canPreview }]"
    :style="rootStyle"
    v-bind="triggerAttrs"
    @click="handleTriggerClick"
    @keydown.enter.prevent="handleTriggerKeydown"
    @keydown.space.prevent="handleTriggerKeydown">
    <img
      v-if="src && !hasError"
      class="previewImage"
      :src="src"
      :alt="alt"
      :style="{ objectFit: fit }"
      @load="onLoad"
      @error="onError" />
    <div v-else class="previewError" role="img" :aria-label="alt || '图片加载失败'">
      <slot name="error">
        <icon-photo-off :size="20" aria-hidden="true" />
      </slot>
    </div>
  </div>
  <Teleport to="body">
    <div
      v-if="previewVisible"
      class="imageLightbox"
      role="dialog"
      aria-modal="true"
      aria-label="图片预览"
      :style="{ zIndex: overlayZIndex }"
      @click.self="closePreview">
      <button
        ref="closeButtonRef"
        type="button"
        class="lightboxClose"
        aria-label="关闭预览"
        @click="closePreview">
        <icon-x :size="20" aria-hidden="true" />
      </button>
      <button
        v-if="hasMultiple"
        type="button"
        class="lightboxNav lightboxPrev"
        aria-label="上一张"
        @click="showPrev">
        <icon-chevron-left :size="22" aria-hidden="true" />
      </button>
      <img
        class="lightboxImage"
        :src="currentSrc"
        :alt="alt || '预览图片'"
        @click.stop />
      <button
        v-if="hasMultiple"
        type="button"
        class="lightboxNav lightboxNext"
        aria-label="下一张"
        @click="showNext">
        <icon-chevron-right :size="22" aria-hidden="true" />
      </button>
      <div v-if="hasMultiple" class="lightboxCounter" aria-live="polite">
        {{ currentIndex + 1 }} / {{ previewList.length }}
      </div>
    </div>
  </Teleport>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, useAttrs, watch, type StyleValue } from "vue";
import { IconChevronLeft, IconChevronRight, IconPhotoOff, IconX } from "@tabler/icons-vue";
import { acquireOverlayZIndex, registerEscDismiss } from "@/lib/floating";

defineOptions({ inheritAttrs: false });

const props = withDefaults(defineProps<{
  src: string;
  alt?: string;
  fit?: "cover" | "contain" | "fill" | "none" | "scale-down";
  previewSrcList?: string[];
  initialIndex?: number;
}>(), {
  alt: "",
  fit: "cover",
  initialIndex: 0,
});

const attrs = useAttrs();
const rootClass = computed(() => attrs.class);
const rootStyle = computed(() => attrs.style as StyleValue);

const hasError = ref(false);
const previewVisible = ref(false);
const currentIndex = ref(0);
const overlayZIndex = ref(0);
const triggerRef = ref<HTMLElement>();
const closeButtonRef = ref<HTMLButtonElement>();

const previewList = computed(() => props.previewSrcList?.filter(Boolean) ?? []);
const canPreview = computed(() => previewList.value.length > 0);
const hasMultiple = computed(() => previewList.value.length > 1);
const currentSrc = computed(() => previewList.value[currentIndex.value] ?? "");

const triggerAttrs = computed(() => {
  const { class: _class, style: _style, ...rest } = attrs;
  if (canPreview.value) {
    if (rest.tabindex === undefined) rest.tabindex = 0;
    if (rest.role === undefined) rest.role = "button";
  }
  return rest;
});

let releaseZIndex: (() => void) | undefined;
let unregisterEsc: (() => void) | undefined;
let previousActiveElement: HTMLElement | null = null;

watch(() => props.src, () => {
  hasError.value = false;
});

watch(previewList, list => {
  if (!previewVisible.value) return;
  if (!list.length) {
    closePreview();
    return;
  }
  if (currentIndex.value >= list.length) {
    currentIndex.value = list.length - 1;
  }
});

function onLoad() {
  hasError.value = false;
}

function onError() {
  hasError.value = true;
}

function showPrev() {
  const total = previewList.value.length;
  if (total <= 1) return;
  currentIndex.value = (currentIndex.value - 1 + total) % total;
}

function showNext() {
  const total = previewList.value.length;
  if (total <= 1) return;
  currentIndex.value = (currentIndex.value + 1) % total;
}

function onLightboxKeydown(event: KeyboardEvent) {
  if (!previewVisible.value) return;
  if (event.key === "ArrowLeft") {
    event.preventDefault();
    showPrev();
  } else if (event.key === "ArrowRight") {
    event.preventDefault();
    showNext();
  }
}

function cleanupOverlay() {
  window.removeEventListener("keydown", onLightboxKeydown);
  unregisterEsc?.();
  unregisterEsc = undefined;
  releaseZIndex?.();
  releaseZIndex = undefined;
}

function openPreview() {
  if (previewVisible.value || !canPreview.value) return;
  const list = previewList.value;
  currentIndex.value = Math.min(Math.max(0, props.initialIndex), list.length - 1);
  previousActiveElement = document.activeElement instanceof HTMLElement ? document.activeElement : triggerRef.value ?? null;
  const overlay = acquireOverlayZIndex();
  overlayZIndex.value = overlay.zIndex;
  releaseZIndex = overlay.release;
  unregisterEsc = registerEscDismiss(closePreview);
  window.addEventListener("keydown", onLightboxKeydown);
  previewVisible.value = true;
  void nextTick(() => {
    closeButtonRef.value?.focus();
  });
}

function closePreview() {
  if (!previewVisible.value) return;
  previewVisible.value = false;
  cleanupOverlay();
  const target = previousActiveElement;
  previousActiveElement = null;
  void nextTick(() => {
    if (target && target.isConnected) {
      target.focus();
    } else {
      triggerRef.value?.focus();
    }
  });
}

function handleTriggerClick() {
  if (canPreview.value) openPreview();
}

function handleTriggerKeydown() {
  if (canPreview.value) openPreview();
}

onBeforeUnmount(() => {
  if (previewVisible.value) {
    previewVisible.value = false;
    cleanupOverlay();
    previousActiveElement = null;
  }
});

defineExpose({ openPreview, closePreview });
</script>

<style scoped lang="scss">
.imagePreview {
  position: relative;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  overflow: hidden;

  &.isPreviewable {
    cursor: zoom-in;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    .previewImage {
      transition: filter var(--uiDurationFast) var(--uiEaseStandard);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);

      .previewImage {
        filter: brightness(0.92);
      }
    }
  }

  .previewImage {
    display: block;
    width: 100%;
    height: 100%;
  }

  .previewError {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 100%;
    height: 100%;
    background: var(--uiFillDefault);
    color: var(--uiTextTertiary);
  }

  @media (prefers-reduced-motion: reduce) {
    &.isPreviewable,
    &.isPreviewable .previewImage {
      transition: none;
    }
  }
}

.imageLightbox {
  position: fixed;
  inset: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: var(--uiSpace24);
  background: var(--uiScrimStrong);
  -webkit-backdrop-filter: blur(12px);
  backdrop-filter: blur(12px);

  @media (prefers-reduced-transparency: reduce) {
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
  }

  .lightboxClose,
  .lightboxNav {
    position: fixed;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 44px;
    height: 44px;
    padding: 0;
    border: 0;
    // 灯箱底恒为深色遮罩，按钮与计数固定白字，不随主题与品牌色变化。
    border-radius: var(--uiRadiusFull);
    background: var(--uiScrimStrong);
    color: var(--uiBgFixedWhite);
    cursor: pointer;
    touch-action: manipulation;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover {
      background: color-mix(in srgb, var(--uiBgFixedWhite) var(--uiStateHover), var(--uiScrimStrong));
    }

    &:focus-visible {
      outline: none;
      background: color-mix(in srgb, var(--uiBrand) 40%, var(--uiScrimStrong));
    }
  }

  .lightboxClose {
    top: var(--uiSpace16);
    right: var(--uiSpace16);
  }

  .lightboxNav {
    top: 50%;
    transform: translateY(-50%);
  }

  .lightboxPrev {
    left: var(--uiSpace16);
  }

  .lightboxNext {
    right: var(--uiSpace16);
  }

  .lightboxImage {
    display: block;
    max-width: min(90vw, 1280px);
    max-height: 85vh;
    object-fit: contain;
    border-radius: var(--uiRadiusMd);
    box-shadow: var(--uiShadowModal);
    -webkit-user-select: none;
    user-select: none;
  }

  .lightboxCounter {
    position: fixed;
    bottom: var(--uiSpace20);
    left: 50%;
    transform: translateX(-50%);
    padding: var(--uiSpace4) var(--uiSpace12);
    border-radius: var(--uiRadiusFull);
    background: var(--uiScrimStrong);
    color: var(--uiBgFixedWhite);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    font-variant-numeric: tabular-nums;
    -webkit-user-select: none;
    user-select: none;
  }

  @media (prefers-reduced-motion: reduce) {
    .lightboxClose,
    .lightboxNav {
      transition: none;
    }
  }
}
</style>
