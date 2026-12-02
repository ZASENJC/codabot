<template>
  <div class="referenceItem" role="group" :title="title" :aria-label="title" @keydown.enter.self.stop.prevent="imageRef?.showPreview()" @keydown.space.self.stop.prevent="imageRef?.showPreview()">
    <el-image
      v-if="item.dataType === 'IMAGE' && previewUrl && !previewError"
      ref="imageRef"
      class="preview"
      :src="previewUrl"
      :previewSrcList="[previewUrl]"
      previewTeleported
      fit="cover"
      :alt="`预览引用 ${index}`"
      draggable="false"
      @click.stop
      @error="mediaError" />
    <video
      v-else-if="item.dataType === 'VIDEO' && previewUrl && !previewError"
      class="preview"
      :src="previewUrl"
      preload="auto"
      muted
      playsinline
      aria-hidden="true"
      @loadedmetadata="readDuration"
      @loadeddata="readVideoPreview"
      @error="mediaError" />
    <component v-else :is="itemIcon" class="typeIcon" :size="21" aria-hidden="true" />
    <el-button
      class="removeButton nodrag nopan"
      :icon="IconX"
      circle
      :aria-label="`删除引用 ${index}`"
      title="删除引用"
      @pointerdown.stop
      @mousedown.stop
      @dblclick.stop
      @click.stop="emit('remove')" />
    <span class="indexBadge" aria-hidden="true">{{ index }}</span>
    <div v-if="item.dataType === 'VIDEO' && previewUrl && !previewError" class="videoInfo" aria-hidden="true">
      <icon-player-play :size="12" />
      <span v-if="duration">{{ duration }}</span>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { ElButton, ElImage } from "element-plus";
import { IconX, IconFileText, IconPhoto, IconVideo, IconMusic, IconPlayerPlay } from "@tabler/icons-vue";
import { useNodeFiles } from "@coda/nodes-scaffold/workspaceFiles";
import type { NodeInputValue } from "@coda/nodes-scaffold/values";

const props = defineProps<{ item: NodeInputValue; index: number }>();
const emit = defineEmits<{ remove: []; preview: [url: string]; duration: [seconds: number] }>();
const imageRef = ref<InstanceType<typeof ElImage>>();
const previewError = ref("");
const duration = ref("");
const videoThumbnail = ref("");
const media = computed(() => props.item.value !== undefined && (props.item.dataType === "IMAGE" || props.item.dataType === "VIDEO") ? { ...props.item.value } : undefined);
const itemIcon = computed(() => props.item.dataType === "IMAGE" ? IconPhoto : props.item.dataType === "VIDEO" ? IconVideo : props.item.dataType === "AUDIO" ? IconMusic : IconFileText);
const title = computed(() => {
  const content = props.item.value === undefined ? "暂无内容" : props.item.dataType === "STRING" ? props.item.value : props.item.dataType === "FILE" ? props.item.value.url.split(/[\\/]/).pop() || "文件" : props.item.dataType === "VIDEO" ? "视频" : props.item.dataType === "AUDIO" ? "音频" : "图片";
  return `引用 ${props.index}：${content}${previewError.value ? `（${previewError.value}）` : ""}`;
});

watch(media, () => {
  previewError.value = "";
  duration.value = "";
  videoThumbnail.value = "";
});
const { useFileUrl } = useNodeFiles();
const previewUrl = useFileUrl(media, error => {
  previewError.value = error instanceof Error ? error.message : "读取引用文件失败";
});

watch([previewUrl, previewError, videoThumbnail], ([url, error, thumbnail]) => {
  emit("preview", error ? "" : props.item.dataType === "VIDEO" ? thumbnail : url);
}, { immediate: true });

function mediaError() {
  previewError.value = props.item.dataType === "VIDEO" ? "无法预览该视频" : "无法预览该图片";
}

function readVideoPreview(event: Event) {
  const video = event.currentTarget as HTMLVideoElement;
  if (video.currentSrc !== previewUrl.value || !video.videoWidth || !video.videoHeight) return;
  const canvas = document.createElement("canvas");
  const scale = 96 / Math.max(video.videoWidth, video.videoHeight);
  canvas.width = Math.max(1, Math.round(video.videoWidth * scale));
  canvas.height = Math.max(1, Math.round(video.videoHeight * scale));
  const context = canvas.getContext("2d");
  if (!context) return;
  context.drawImage(video, 0, 0, canvas.width, canvas.height);
  videoThumbnail.value = canvas.toDataURL("image/webp");
}

function readDuration(event: Event) {
  const seconds = (event.currentTarget as HTMLVideoElement).duration;
  if (!Number.isFinite(seconds) || seconds <= 0) return;
  const totalSeconds = Math.floor(seconds);
  duration.value = `${Math.floor(totalSeconds / 60)}:${String(totalSeconds % 60).padStart(2, "0")}`;
  emit("duration", Math.max(1, Math.round(seconds)));
}
</script>

<style lang="scss" scoped>
.referenceItem {
  position: relative;
  display: grid;
  place-items: center;
  flex-shrink: 0;
  box-sizing: border-box;
  width: 48px;
  height: 48px;
  overflow: hidden;
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  color: var(--uiTextSecondary);
  cursor: grab;
  user-select: none;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:active {
    cursor: grabbing;
  }

  &.referenceGhost {
    opacity: 0.35;
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
  }

  .preview {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .removeButton {
    position: absolute;
    top: 2px;
    right: 2px;
    width: 18px;
    height: 18px;
    padding: 0;
    margin: 0;
    border-radius: var(--uiRadiusFull);
  }

  .indexBadge {
    position: absolute;
    top: 2px;
    left: 2px;
    min-width: 14px;
    padding: 0 3px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    font-size: 9px;
    line-height: 14px;
    font-variant-numeric: tabular-nums;
    text-align: center;
  }

  .videoInfo {
    position: absolute;
    right: 0;
    bottom: 0;
    left: 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace2);
    padding: 2px 3px;
    background: color-mix(in oklch, var(--uiBgElevated) 85%, transparent);
    color: var(--uiTextPrimary);
    font-size: 9px;
    line-height: 12px;
    font-variant-numeric: tabular-nums;
  }
}
</style>
