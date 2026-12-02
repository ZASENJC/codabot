<template>
  <img
    v-bind="$attrs"
    class="chatImage"
    :src="src"
    :alt="alt"
    :title="title"
    :referrerpolicy="referrerPolicy"
    :role="preview ? 'button' : undefined"
    :tabindex="preview ? 0 : undefined"
    :aria-haspopup="preview ? 'dialog' : undefined"
    loading="lazy"
    decoding="async"
    @load="onLoad"
    @error="loaded = false; emit('error', $event)"
    @click="openPreview"
    @keydown.enter.prevent="openPreview"
    @keydown.space.prevent="openPreview" />
  <teleport to="body">
    <dialog
      v-if="dialogOpen"
      ref="dialog"
      class="chatImagePreview"
      :class="{ isEntering: entering, isClosing: closing }"
      :aria-label="alt || title || '图片预览'"
      @keydown.esc.stop.prevent="closePreview"
      @cancel.prevent="closePreview"
      @close="onNativeClose">
      <div class="chatImageBackdrop" aria-hidden="true" @click="closePreview" />
      <button class="chatImageClose" type="button" aria-label="关闭图片预览" autofocus @click="closePreview">
        <icon-x :size="20" aria-hidden="true" />
      </button>
      <div
        ref="stage"
        class="chatImageStage"
        :class="{ canPan, dragging: isDragging }"
        @transitionend.self="onStageTransitionEnd"
        @wheel.prevent="wheelZoom"
        @pointerdown.prevent="beginDrag"
        @pointermove.prevent="moveDrag"
        @pointerup="endDrag"
        @pointercancel="endDrag"
        @pointerleave="endDrag"
        @click.self="closeFromStage"
        @touchstart="onTouchStart"
        @touchmove="onTouchMove"
        @touchend="onTouchEnd"
        @touchcancel="onTouchEnd">
        <div class="chatImageTransform" :class="{ gesturing: isDragging || isPinching }" :style="{ ...imageSize, ...transformStyle }">
          <img
            class="chatImageFull"
            :src="src"
            :alt="alt"
            :referrerpolicy="referrerPolicy"
            :style="{ transform: `scaleX(${flipX}) scaleY(${flipY}) rotate(${rotation}deg)` }"
            decoding="async"
            draggable="false" />
        </div>
      </div>
      <div class="chatImageControls" role="group" aria-label="图片控制">
        <button v-if="handleDownload && isControlEnabled('image.download')" type="button" aria-label="下载" title="下载" :disabled="downloading" :aria-busy="downloading" @click="download">
          <icon-download :size="18" aria-hidden="true" />
        </button>
        <template v-if="isControlEnabled('image.flip')">
          <button type="button" aria-label="水平翻转" title="水平翻转" @click="flipX *= -1"><icon-flip-horizontal :size="18" aria-hidden="true" /></button>
          <button type="button" aria-label="垂直翻转" title="垂直翻转" @click="flipY *= -1"><icon-flip-vertical :size="18" aria-hidden="true" /></button>
        </template>
        <template v-if="isControlEnabled('image.rotate')">
          <button type="button" aria-label="向左旋转" title="向左旋转" @click="rotateBy(-90)"><icon-rotate-2 :size="18" aria-hidden="true" /></button>
          <button type="button" aria-label="向右旋转" title="向右旋转" @click="rotateBy(90)"><icon-rotate-clockwise-2 :size="18" aria-hidden="true" /></button>
        </template>
        <button type="button" aria-label="放大" title="放大" @click="zoomIn"><icon-zoom-in :size="18" aria-hidden="true" /></button>
        <button type="button" aria-label="缩小" title="缩小" :disabled="!canPan" @click="stepZoomOut"><icon-zoom-out :size="18" aria-hidden="true" /></button>
        <select :value="zoom" aria-label="缩放比例，100% 适应窗口" @change="changeZoom">
          <option v-if="!zoomLevels.includes(zoom)" :value="zoom">{{ Math.round(zoom * 100) }}%</option>
          <option v-for="level in zoomLevels" :key="level" :value="level">{{ level * 100 }}%</option>
        </select>
      </div>
    </dialog>
  </teleport>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { IconDownload, IconFlipHorizontal, IconFlipVertical, IconRotate2, IconRotateClockwise2, IconX, IconZoomIn, IconZoomOut } from "@tabler/icons-vue";
import { useControls, useZoom, type ControlsConfig } from "vue-stream-markdown";
import { toast } from "@/components/ui/toast";
import { isMobile } from "@/lib/platform";
import { haptic } from "@/lib/haptics";
import { narrowScreen } from "@/lib/viewport";

defineOptions({ inheritAttrs: false });
const props = withDefaults(defineProps<{
  src?: string;
  alt?: string;
  title?: string;
  preview?: boolean;
  referrerPolicy?: ReferrerPolicy;
  controls?: ControlsConfig;
  handleDownload?: (url: string) => Promise<void>;
}>(), { preview: true });
const emit = defineEmits<{ load: [event: Event]; error: [event: Event] }>();
const dialog = ref<HTMLDialogElement>();
const dialogOpen = ref(false);
const entering = ref(false);
const closing = ref(false);
const stage = ref<HTMLDivElement>();
const loaded = ref(false);
const downloading = ref(false);
const isPinching = ref(false);
const naturalSize = ref({ width: 1, height: 1 });
const flipX = ref(1);
const flipY = ref(1);
const rotation = ref(0);
const minScale = 1;
const maxScale = 5;
const zoomLevels = [2, 1.5, 1];
const mobileView = computed(() => isMobile || narrowScreen.value);
const { isControlEnabled } = useControls({ controls: () => props.controls });
const { zoom, isDragging, transformStyle, zoomIn, zoomOut, resetZoom, setZoom, getState, setState, startDrag, onDrag, stopDrag, handleTouchStart, handleTouchMove, handleTouchEnd } = useZoom({ minZoom: minScale, maxZoom: maxScale });
const canPan = computed(() => zoom.value > minScale + 1e-3);
let dragStart = { x: 0, y: 0 };
let pointerDown = false;
let dragged = false;
let lastPinchDistance = 0;
let enterFrame = 0;
let closeTimer: ReturnType<typeof setTimeout> | undefined;
const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)");
const imageSize = computed(() => {
  const { width, height } = naturalSize.value;
  const rotated = Math.abs(rotation.value % 180) === 90;
  if (mobileView.value) {
    return {
      width: rotated ? `calc(100vw * ${width / height})` : "100vw",
      aspectRatio: `${width} / ${height}`,
    };
  }
  const widthLimit = rotated ? "var(--previewHeight)" : "var(--previewWidth)";
  const heightLimit = rotated ? "var(--previewWidth)" : "var(--previewHeight)";
  return { width: `min(${width}px, ${widthLimit}, calc(${heightLimit} * ${width / height}))`, aspectRatio: `${width} / ${height}` };
});

function onLoad(event: Event) {
  const image = event.target as HTMLImageElement;
  naturalSize.value = { width: image.naturalWidth, height: image.naturalHeight };
  loaded.value = true;
  emit("load", event);
}

function clearMotionTimers() {
  if (enterFrame) {
    cancelAnimationFrame(enterFrame);
    enterFrame = 0;
  }
  clearTimeout(closeTimer);
  closeTimer = undefined;
}

async function openPreview() {
  if (!props.preview || !loaded.value || !props.src) return;
  if (dialogOpen.value && !closing.value) return;
  clearMotionTimers();
  closing.value = false;
  entering.value = !reducedMotion.matches;
  dialogOpen.value = true;
  await nextTick();
  if (!dialogOpen.value || !dialog.value) return;
  if (!dialog.value.open) dialog.value.showModal();
  if (entering.value) {
    enterFrame = requestAnimationFrame(() => {
      enterFrame = requestAnimationFrame(() => {
        enterFrame = 0;
        entering.value = false;
      });
    });
  }
}

function finishClose() {
  clearMotionTimers();
  entering.value = false;
  closing.value = false;
  if (dialog.value?.open) dialog.value.close();
  dialogOpen.value = false;
  resetPreview();
}

function closePreview() {
  if (!dialogOpen.value || closing.value) return;
  stopDrag();
  isPinching.value = false;
  if (reducedMotion.matches) {
    finishClose();
    return;
  }
  clearMotionTimers();
  entering.value = false;
  closing.value = true;
  closeTimer = setTimeout(finishClose, 320);
}

function onStageTransitionEnd(event: TransitionEvent) {
  if (closing.value && event.propertyName === "transform") finishClose();
}

// 点图片外的空白处关闭预览；拖动松手不算点按。
function closeFromStage() {
  if (dragged) return;
  haptic("tap");
  closePreview();
}

function onNativeClose() {
  if (dialogOpen.value) finishClose();
}

function resetPreview() {
  pointerDown = false;
  stopDrag();
  resetZoom();
  isPinching.value = false;
  lastPinchDistance = 0;
  flipX.value = 1;
  flipY.value = 1;
  rotation.value = 0;
}

function rotateBy(delta: number) {
  rotation.value += delta;
  setState({ translateX: 0, translateY: 0 });
}

function settleShrink(previous: { zoom: number; translateX: number; translateY: number }, targetZoom: number) {
  const nextZoom = Math.min(maxScale, Math.max(minScale, targetZoom));
  if (nextZoom <= minScale + 1e-3) {
    setState({ zoom: minScale, translateX: 0, translateY: 0 });
    return;
  }
  if (nextZoom < previous.zoom && previous.zoom > minScale) {
    const ratio = (nextZoom - minScale) / (previous.zoom - minScale);
    setState({ zoom: nextZoom, translateX: previous.translateX * ratio, translateY: previous.translateY * ratio });
  }
}

function stepZoomOut() {
  const previous = getState();
  zoomOut();
  settleShrink(previous, zoom.value);
}

function changeZoom(event: Event) {
  const value = Number((event.target as HTMLSelectElement).value);
  const previous = getState();
  if (value <= minScale) resetZoom();
  else if (value < previous.zoom) settleShrink(previous, value);
  else setZoom(Math.min(maxScale, value));
}

function wheelZoom(event: WheelEvent) {
  if (!stage.value) return;
  const rect = stage.value.getBoundingClientRect();
  const previous = getState();
  const delta = event.deltaY * (event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? rect.height : 1);
  const nextZoom = previous.zoom * Math.exp(-delta * 0.002);
  if (delta > 0) {
    settleShrink(previous, nextZoom);
    return;
  }
  setZoom(nextZoom);
  const ratio = zoom.value / previous.zoom;
  const offsetX = event.clientX - rect.left - rect.width / 2;
  const offsetY = event.clientY - rect.top - rect.height / 2;
  setState({
    translateX: offsetX - (offsetX - previous.translateX) * ratio,
    translateY: offsetY - (offsetY - previous.translateY) * ratio,
  });
}

function touchDistance(touches: TouchList) {
  if (touches.length < 2) return 0;
  const first = touches[0]!;
  const second = touches[1]!;
  return Math.hypot(second.clientX - first.clientX, second.clientY - first.clientY);
}

function beginDrag(event: PointerEvent) {
  if (event.button !== 0) return;
  pointerDown = true;
  dragged = false;
  dragStart = { x: event.clientX, y: event.clientY };
  if (!canPan.value) return;
  startDrag(event);
}

function moveDrag(event: PointerEvent) {
  if (pointerDown && Math.hypot(event.clientX - dragStart.x, event.clientY - dragStart.y) > 3) dragged = true;
  if (!canPan.value) {
    stopDrag();
    return;
  }
  onDrag(event);
}

function endDrag() {
  pointerDown = false;
  stopDrag();
}

function onTouchStart(event: TouchEvent) {
  if (event.touches.length >= 2) {
    stopDrag();
    isPinching.value = true;
    lastPinchDistance = touchDistance(event.touches);
  }
  if (stage.value) handleTouchStart(event, stage.value);
}

function onTouchMove(event: TouchEvent) {
  if (!stage.value) return;
  const previous = getState();
  handleTouchMove(event, stage.value);
  if (event.touches.length >= 2) {
    isPinching.value = true;
    const distance = touchDistance(event.touches);
    const shrinking = (lastPinchDistance > 0 && distance < lastPinchDistance) || zoom.value < previous.zoom;
    lastPinchDistance = distance;
    if (zoom.value <= minScale + 1e-3) {
      setState({ zoom: minScale, translateX: 0, translateY: 0 });
      handleTouchStart(event, stage.value);
    } else if (shrinking) {
      settleShrink(previous, zoom.value);
      handleTouchStart(event, stage.value);
    }
  }
}

function onTouchEnd(event: TouchEvent) {
  handleTouchEnd(event);
  if (event.touches.length < 2) {
    isPinching.value = false;
    lastPinchDistance = 0;
    stopDrag();
    if (!canPan.value) setState({ zoom: minScale, translateX: 0, translateY: 0 });
  }
}

async function download() {
  if (!props.src || !props.handleDownload || downloading.value) return;
  downloading.value = true;
  try { await props.handleDownload(props.src); }
  catch (cause) { toast.error(cause instanceof Error ? cause.message : "图片下载失败"); }
  finally { downloading.value = false; }
}

watch(() => props.src, () => {
  loaded.value = false;
  finishClose();
});
onBeforeUnmount(finishClose);
</script>

<style scoped lang="scss">
.chatImage {
  display: block;
  max-width: 100%;
  height: auto;
  border-radius: var(--uiRadiusMd);
  object-fit: contain;

  &[role="button"] {
    cursor: zoom-in;
    transition: opacity var(--uiDurationFast) var(--uiEaseStandard);

    &:focus-visible {
      outline: none;
      opacity: 0.86;
    }
  }
}

.chatImagePreview {
  --previewWidth: min(88vw, calc(100vw - 48px));
  --previewHeight: min(calc(80dvh - 52px), calc(100dvh - 144px - env(safe-area-inset-top) - env(safe-area-inset-bottom)));
  position: fixed;
  inset: 0;
  width: 100vw;
  height: 100dvh;
  max-width: none;
  max-height: none;
  margin: 0;
  padding: 0;
  overflow: hidden;
  border: 0;
  border-radius: 0;
  background: transparent;

  &::backdrop { background: transparent; }

  .chatImageBackdrop {
    position: absolute;
    inset: 0;
    // 大图背后压暗并模糊：遮罩之外再降低亮度，看清图片本身。
    background: var(--uiScrimStrong);
    -webkit-backdrop-filter: blur(24px) saturate(120%) brightness(0.6);
    backdrop-filter: blur(24px) saturate(120%) brightness(0.6);
    transition: opacity var(--uiDurationSlow) var(--uiEaseOutExpo);
  }

  .chatImageStage {
    position: relative;
    z-index: 1;
    display: flex;
    width: 100%;
    height: 100%;
    align-items: center;
    justify-content: center;
    overflow: visible;
    touch-action: none;
    cursor: default;
    transition: opacity var(--uiDurationSlow) var(--uiEaseOutExpo), transform var(--uiDurationSlow) var(--uiEaseOutExpo);

    &.canPan { cursor: grab; }
    &.dragging { cursor: grabbing; }

    .chatImageTransform {
      flex: none;
      transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);

      &.gesturing { transition: none; }

      .chatImageFull {
        display: block;
        width: 100%;
        height: 100%;
        border-radius: 0;
        object-fit: contain;
        user-select: none;
        transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);
      }
    }
  }

  .chatImageControls {
    position: absolute;
    z-index: 2;
    bottom: max(24px, calc(env(safe-area-inset-bottom) + 12px));
    left: 50%;
    display: flex;
    width: fit-content;
    max-width: var(--previewWidth);
    height: 44px;
    box-sizing: border-box;
    align-items: center;
    gap: 2px;
    margin: 0;
    padding: 4px;
    overflow-x: auto;
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
    color: var(--uiTextPrimary);
    transform: translateX(-50%);
    transition: opacity var(--uiDurationSlow) var(--uiEaseOutExpo), transform var(--uiDurationSlow) var(--uiEaseOutExpo);

    button, select {
      display: grid;
      flex: none;
      height: 32px;
      place-items: center;
      padding: 0 8px;
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: inherit;
      font: inherit;
      cursor: pointer;

      &:hover { background: var(--uiFillDefault); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
      &:disabled { color: var(--uiTextDisabled); cursor: wait; }
    }
  }

  .chatImageClose {
    position: absolute;
    z-index: 2;
    top: max(16px, calc(max(var(--windowInsetTop), env(safe-area-inset-top)) + 8px));
    right: max(16px, calc(env(safe-area-inset-right) + 8px));
    display: grid;
    width: 40px;
    height: 40px;
    place-items: center;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
    color: var(--uiTextPrimary);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), opacity var(--uiDurationSlow) var(--uiEaseOutExpo), transform var(--uiDurationSlow) var(--uiEaseOutExpo);

    &:hover { background: var(--uiFillDefault); color: var(--uiBrandText); }
    &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiBrandText); }
  }

  &.isEntering,
  &.isClosing {
    pointer-events: none;
    .chatImageBackdrop { opacity: 0; }
  }

  &.isEntering {
    .chatImageStage { opacity: 0; transform: scale(0.92); }
    .chatImageClose { opacity: 0; transform: scale(0.88); }
    .chatImageControls { opacity: 0; transform: translate(-50%, 10px); }
  }

  &.isClosing {
    // 浮窗统一向下退出；退出用 Exit 曲线先慢后快，遮罩逐渐变亮，不会在开头一下子从暗跳到亮。
    .chatImageBackdrop, .chatImageStage, .chatImageClose, .chatImageControls { transition-timing-function: var(--uiEaseExit); }
    .chatImageStage { opacity: 0; transform: translate3d(0, 100%, 0); }
    .chatImageClose { opacity: 0; transform: translate3d(0, 100vh, 0); }
    .chatImageControls { opacity: 0; transform: translate3d(-50%, 100vh, 0); }
  }
}

@media (prefers-reduced-motion: reduce) {
  .chatImagePreview .chatImageBackdrop,
  .chatImagePreview .chatImageStage,
  .chatImagePreview .chatImageClose,
  .chatImagePreview .chatImageControls,
  .chatImagePreview .chatImageStage .chatImageTransform,
  .chatImagePreview .chatImageStage .chatImageTransform .chatImageFull {
    transition: none;
  }
}

@media (prefers-reduced-transparency: reduce) {
  .chatImagePreview .chatImageBackdrop {
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
  }
}
</style>
