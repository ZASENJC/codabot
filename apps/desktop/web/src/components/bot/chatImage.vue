<template>
  <img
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
  <dialog ref="dialog" class="chatImagePreview" :aria-label="alt || title || '图片预览'" @click.self="closePreview" @close="resetPreview">
    <button class="chatImageClose" type="button" aria-label="关闭图片预览" autofocus @click="closePreview">
      <icon-x :size="20" aria-hidden="true" />
    </button>
    <div
      ref="stage"
      class="chatImageStage"
      :class="{ dragging: isDragging }"
      @wheel.prevent="wheelZoom"
      @pointerdown.prevent="beginDrag"
      @pointermove.prevent="moveDrag"
      @pointerup="stopDrag"
      @pointercancel="stopDrag"
      @pointerleave="stopDrag"
      @click.self="!dragged && closePreview()"
      @touchstart="stage && handleTouchStart($event, stage)"
      @touchmove="stage && handleTouchMove($event, stage)"
      @touchend="handleTouchEnd">
      <div class="chatImageTransform" :style="{ ...imageSize, ...transformStyle }">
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
        <button type="button" aria-label="向左旋转" title="向左旋转" @click="rotation -= 90"><icon-rotate-2 :size="18" aria-hidden="true" /></button>
        <button type="button" aria-label="向右旋转" title="向右旋转" @click="rotation += 90"><icon-rotate-clockwise-2 :size="18" aria-hidden="true" /></button>
      </template>
      <button type="button" aria-label="放大" title="放大" @click="zoomIn"><icon-zoom-in :size="18" aria-hidden="true" /></button>
      <button type="button" aria-label="缩小" title="缩小" @click="zoomOut"><icon-zoom-out :size="18" aria-hidden="true" /></button>
      <select :value="zoom" aria-label="缩放比例，100% 适应窗口" @change="changeZoom">
        <option v-if="!zoomLevels.includes(zoom)" :value="zoom">{{ Math.round(zoom * 100) }}%</option>
        <option v-for="level in zoomLevels" :key="level" :value="level">{{ level * 100 }}%</option>
      </select>
    </div>
  </dialog>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { ElMessage } from "element-plus";
import { IconDownload, IconFlipHorizontal, IconFlipVertical, IconRotate2, IconRotateClockwise2, IconX, IconZoomIn, IconZoomOut } from "@tabler/icons-vue";
import { useControls, useZoom, type ControlsConfig } from "vue-stream-markdown";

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
const stage = ref<HTMLDivElement>();
const loaded = ref(false);
const downloading = ref(false);
const naturalSize = ref({ width: 1, height: 1 });
const flipX = ref(1);
const flipY = ref(1);
const rotation = ref(0);
const zoomLevels = [2, 1.5, 1, 0.75, 0.5];
const { isControlEnabled } = useControls({ controls: () => props.controls });
const { zoom, isDragging, transformStyle, zoomIn, zoomOut, resetZoom, setZoom, getState, setState, startDrag, onDrag, stopDrag, handleTouchStart, handleTouchMove, handleTouchEnd } = useZoom();
let dragStart = { x: 0, y: 0 };
let dragged = false;
const imageSize = computed(() => {
  const { width, height } = naturalSize.value;
  const rotated = Math.abs(rotation.value % 180) === 90;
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

function openPreview() {
  if (props.preview && loaded.value && props.src && dialog.value && !dialog.value.open) dialog.value.showModal();
}

function closePreview() {
  dialog.value?.close();
}

function resetPreview() {
  stopDrag();
  resetZoom();
  flipX.value = 1;
  flipY.value = 1;
  rotation.value = 0;
}

function changeZoom(event: Event) {
  const value = Number((event.target as HTMLSelectElement).value);
  if (value === 1) resetZoom();
  else setZoom(value);
}

function wheelZoom(event: WheelEvent) {
  if (!stage.value) return;
  const rect = stage.value.getBoundingClientRect();
  const previous = getState();
  const delta = event.deltaY * (event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? rect.height : 1);
  setZoom(previous.zoom * Math.exp(-delta * 0.002));
  const ratio = zoom.value / previous.zoom;
  const offsetX = event.clientX - rect.left - rect.width / 2;
  const offsetY = event.clientY - rect.top - rect.height / 2;
  setState({
    translateX: offsetX - (offsetX - previous.translateX) * ratio,
    translateY: offsetY - (offsetY - previous.translateY) * ratio,
  });
}

function beginDrag(event: PointerEvent) {
  if (event.button !== 0) return;
  dragged = false;
  dragStart = { x: event.clientX, y: event.clientY };
  startDrag(event);
}

function moveDrag(event: PointerEvent) {
  if (isDragging.value && Math.hypot(event.clientX - dragStart.x, event.clientY - dragStart.y) > 3) dragged = true;
  onDrag(event);
}

async function download() {
  if (!props.src || !props.handleDownload || downloading.value) return;
  downloading.value = true;
  try { await props.handleDownload(props.src); }
  catch (cause) { ElMessage.error(cause instanceof Error ? cause.message : "图片下载失败"); }
  finally { downloading.value = false; }
}

watch(() => props.src, () => {
  loaded.value = false;
  closePreview();
});
onBeforeUnmount(closePreview);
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

    &:focus-visible {
      outline: 2px solid var(--uiBrand);
      outline-offset: 2px;
    }
  }
}

.chatImagePreview {
  --previewWidth: min(88vw, calc(100vw - 48px));
  --previewHeight: min(calc(80dvh - 52px), calc(100dvh - 144px));
  width: 100vw;
  height: 100dvh;
  max-width: none;
  max-height: none;
  inset: 0;
  margin: 0;
  padding: 0;
  overflow: hidden;
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: transparent;

  &::backdrop { background: var(--uiScrim); }
  &[open] { animation: chatImageOpen var(--uiDurationFast) var(--uiEaseOutExpo); }

  .chatImageStage {
    display: flex;
    width: 100%;
    height: 100%;
    align-items: center;
    justify-content: center;
    overflow: visible;
    touch-action: none;
    cursor: grab;

    &.dragging { cursor: grabbing; }

    .chatImageTransform {
      flex: none;

      .chatImageFull {
        display: block;
        width: 100%;
        height: 100%;
        border-radius: var(--uiRadiusMd);
        object-fit: contain;
        user-select: none;
      }
    }
  }

  .chatImageControls {
    position: absolute;
    bottom: 24px;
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
    color: var(--uiTextPrimary);
    transform: translateX(-50%);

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
      &:focus-visible { outline: 2px solid var(--uiBrand); outline-offset: -2px; }
      &:disabled { color: var(--uiTextDisabled); cursor: wait; }
    }
  }

  .chatImageClose {
    position: absolute;
    z-index: 1;
    top: 24px;
    right: 24px;
    display: grid;
    width: 32px;
    height: 32px;
    place-items: center;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    cursor: pointer;

    &:hover { color: var(--uiBrandText); }
    &:focus-visible { outline: 2px solid var(--uiBrand); outline-offset: 2px; }
  }
}

@keyframes chatImageOpen {
  from { opacity: 0; }
  to { opacity: 1; }
}

@media (prefers-reduced-motion: reduce) {
  .chatImagePreview[open] { animation: none; }
}
</style>
