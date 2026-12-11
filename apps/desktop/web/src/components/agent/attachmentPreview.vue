<template>
  <div class="thumbnailItem" :class="{ fileAttachment: !isMedia }" v-bind="fileDataset(attachmentFile)">
    <template v-if="isText">
      <button class="textAttachmentButton" type="button" :title="attachment.name" :aria-label="`预览 ${attachment.name}`" @click="textPreviewVisible = true">
        <icon-file-text :size="18" />
        <span>{{ attachment.name }}</span>
      </button>
      <actionButton v-if="restorable" class="restoreAttachment" compactTouch :disabled="disabled" @click="emit('restore')">还原到输入框</actionButton>
    </template>
    <button
      v-else-if="attachment.mimeType.startsWith('image/')"
      class="thumbnailImage"
      type="button"
      :title="attachment.name"
      :aria-label="`打开并编辑 ${attachment.name}`"
      :disabled="!thumbnailUrl"
      @click="imageEditorOpen = true">
      <img v-if="thumbnailUrl && !imageError" class="attachmentThumbImg" :src="thumbnailUrl" :alt="attachment.name" @error="imageError = true" />
      <icon-photo v-else :size="20" aria-hidden="true" />
    </button>
    <button v-else-if="attachment.mimeType.startsWith('video/')" class="thumbnailButton" type="button" :title="attachment.name" :aria-label="`预览 ${attachment.name}`" :disabled="!thumbnailUrl" @click="videoPreviewVisible = true">
      <video v-if="thumbnailUrl" :src="thumbnailUrl" preload="metadata" muted playsinline aria-hidden="true" />
      <icon-video class="videoIcon" :size="16" />
    </button>
    <button v-else-if="attachment.mimeType.startsWith('audio/')" class="thumbnailButton" type="button" :title="attachment.name" :aria-label="`播放 ${attachment.name}`" :disabled="!thumbnailUrl" @click="audioPreviewVisible = true">
      <icon-music :size="18" aria-hidden="true" />
    </button>
    <button
      v-else-if="canPreviewDoc"
      class="textAttachmentButton"
      type="button"
      :title="attachment.name"
      :aria-label="`预览 ${attachment.name}`"
      @click="openDocPreview">
      <icon-file-text :size="18" />
      <span>{{ attachment.name }}</span>
    </button>
    <div v-else class="fileAttachmentCard" :title="attachment.name"><icon-file-text :size="18" /><span>{{ attachment.name }}</span></div>
    <actionButton v-if="removable" class="removeAttachment" variant="secondary" iconOnly compactTouch :disabled="disabled" :aria-label="`移除 ${attachment.name}`" title="移除附件" @click="emit('remove')"><icon-x :size="10" aria-hidden="true" /></actionButton>
    <modalDialog v-model="videoPreviewVisible" width="600px" alignCenter destroyOnClose>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="info"><icon-video /></span>
        <span :id="titleId" :class="titleClass">{{ attachment.name }}</span>
      </template>
      <video v-if="videoPreviewVisible" class="videoPreview" :src="thumbnailUrl" controls playsinline preload="metadata" />
    </modalDialog>
    <modalDialog v-model="audioPreviewVisible" width="420px" alignCenter destroyOnClose>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="info"><icon-music /></span>
        <span :id="titleId" :class="titleClass">{{ attachment.name }}</span>
      </template>
      <audio v-if="audioPreviewVisible" class="audioPreview" :src="thumbnailUrl" :aria-label="attachment.name" controls preload="metadata" />
    </modalDialog>
    <modalDialog v-model="textPreviewVisible" width="520px" alignCenter destroyOnClose>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge"><icon-file-text /></span>
        <span :id="titleId" :class="titleClass">{{ attachment.name }}</span>
      </template>
      <p v-if="textLoading || textError" class="dialogMessage" :role="textError ? 'alert' : 'status'">{{ textLoading ? '正在读取…' : textError }}</p>
      <pre v-else class="textPreview">{{ textContent }}</pre>
    </modalDialog>
    <imageEditor
      v-if="attachment.mimeType.startsWith('image/') && thumbnailUrl"
      v-model:open="imageEditorOpen"
      :src="thumbnailUrl"
      :alt="attachment.name"
      :title="attachment.name"
      :directory="effectiveDirectory"
      :sourcePath="attachment.file ? undefined : attachment.path"
      :mimeType="attachment.mimeType" />
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useRoute } from "vue-router";
import { IconFileText, IconMusic, IconPhoto, IconVideo, IconX } from "@tabler/icons-vue";
import { fileDataset, joinNativePath, type ResolvedDialogFile } from "@/lib/codaFiles";
import { canPreviewDocumentInDrawer } from "@/lib/docPreview";
import { useAgentScope } from "@/components/agent/scope";
import actionButton from "@/components/ui/actionButton.vue";
import imageEditor from "@/components/ui/imageEditor/index.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import type { AgentAttachment } from "./types";
import { readTextAttachment } from "./textAttachments";

const props = defineProps<{ attachment: AgentAttachment; directory?: string; removable?: boolean; restorable?: boolean; disabled?: boolean }>();
const emit = defineEmits<{ remove: []; restore: [] }>();
const scope = useAgentScope();
const effectiveDirectory = computed(() => props.directory ?? scope.directory());
const attachmentFile = computed<ResolvedDialogFile | undefined>(() =>
  !props.attachment.file && props.directory && props.attachment.path
    ? {
        directory: props.directory,
        path: props.attachment.path,
        absolutePath: joinNativePath(props.directory, props.attachment.path),
      }
    : undefined,
);
const isText = computed(() => props.attachment.mimeType === "text/plain");
const isMedia = computed(() => /^(image|video|audio)\//.test(props.attachment.mimeType));
const canPreviewDoc = computed(() =>
  Boolean(attachmentFile.value && scope.previewDocument && canPreviewDocumentInDrawer(props.attachment.name || props.attachment.path)),
);
function openDocPreview() {
  if (attachmentFile.value) scope.previewDocument?.(attachmentFile.value);
}
const textPreviewVisible = ref(false);
const textContent = ref("");
const textLoading = ref(false);
const textError = ref("");
const imageEditorOpen = ref(false);
const imageError = ref(false);
const videoPreviewVisible = ref(false);
const audioPreviewVisible = ref(false);
const thumbnailUrl = ref("");
const route = useRoute();
watch(() => route.fullPath, () => {
  imageEditorOpen.value = false;
  videoPreviewVisible.value = false;
  audioPreviewVisible.value = false;
  textPreviewVisible.value = false;
});

watch(() => [props.directory, props.attachment.file, props.attachment.path, props.attachment.mimeType] as const, async ([directory, file, path, mimeType], _previous, onCleanup) => {
  imageEditorOpen.value = false;
  imageError.value = false;
  videoPreviewVisible.value = false;
  audioPreviewVisible.value = false;
  thumbnailUrl.value = "";
  if (!/^(image|video|audio)\//.test(mimeType)) return;
  let cancelled = false;
  let release = () => {};
  onCleanup(() => { cancelled = true; release(); });
  try {
    if (file) {
      const url = URL.createObjectURL(file);
      release = () => URL.revokeObjectURL(url);
      thumbnailUrl.value = url;
    } else if (directory) {
      const preview = useWorkspaceFiles(directory).acquireUrl(path, mimeType);
      release = preview.release;
      const url = await preview.url;
      if (!cancelled) thumbnailUrl.value = url;
    }
  } catch {
    if (!cancelled) thumbnailUrl.value = "";
  }
}, { immediate: true });

watch([textPreviewVisible, () => props.attachment, () => props.directory], async ([visible, attachment, directory], _previous, onCleanup) => {
  textContent.value = "";
  textError.value = "";
  textLoading.value = false;
  if (!visible || attachment.mimeType !== "text/plain") return;
  let cancelled = false;
  onCleanup(() => { cancelled = true; });
  textLoading.value = true;
  try {
    const text = await readTextAttachment(attachment, directory);
    if (!cancelled) textContent.value = text;
  } catch {
    if (!cancelled) textError.value = "无法读取文本附件，请重试";
  } finally {
    if (!cancelled) textLoading.value = false;
  }
});
</script>

<style scoped lang="scss">
.thumbnailItem {
  position: relative;
  flex-shrink: 0;
  width: 38px;
  height: 38px;

  &.fileAttachment {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    width: min(160px, 100%);
    height: auto;
    padding: var(--uiSpace6) var(--uiSpace8);
    box-sizing: border-box;
    border: none;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    box-shadow: none;

    .textAttachmentButton,
    .fileAttachmentCard {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      width: 100%;
      padding: 0;
      border: none;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontLabel);
      &.textAttachmentButton {
        cursor: pointer;
        &:focus-visible { outline: none; background: var(--uiFocusPlate); }
      }

      svg { flex-shrink: 0; color: var(--uiBrandText); }
      span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    }

    .restoreAttachment { height: 20px; margin: 2px 0 0 24px; padding: 0; font-size: var(--uiFontCaption); }
  }

  .thumbnailButton,
  .thumbnailImage {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 100%;
    height: 100%;
    padding: 0;
    overflow: hidden;
    border: none;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    box-shadow: none;
    color: var(--uiTextSecondary);
    cursor: pointer;

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }

    .attachmentThumbImg,
    video {
      width: 100%;
      height: 100%;
      object-fit: cover;
    }

    .videoIcon {
      position: absolute;
      right: 3px;
      bottom: 3px;
      color: var(--uiBgFixedWhite);
      filter: drop-shadow(0 1px 2px var(--uiScrimStrong));
    }
  }

  .removeAttachment.actionButton {
    position: absolute;
    top: -5px;
    right: -5px;
    width: 16px;
    height: 16px;
    margin: 0;
    padding: 0;
    opacity: 0;
    pointer-events: none;
  }

  &:hover .removeAttachment.actionButton,
  &:focus-within .removeAttachment.actionButton {
    opacity: 1;
    pointer-events: auto;
  }

  &:hover .removeAttachment.actionButton:disabled,
  &:focus-within .removeAttachment.actionButton:disabled {
    opacity: 0.4;
  }

}

.videoPreview {
  display: block;
  width: 100%;
  max-height: 60vh;
  border-radius: var(--uiRadiusMd);
}

.audioPreview {
  display: block;
  width: 100%;
}

.textPreview {
  margin: 0;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  font: inherit;
}
</style>
