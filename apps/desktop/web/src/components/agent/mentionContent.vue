<template>
  <span class="mentionContent"><template v-for="(part, index) in parts" :key="index"><tooltipHint v-if="part.mention" :content="sourceLabel(part.mention)"><button class="mentionTag" type="button" :aria-label="`预览 ${mentionName(part.mention)}`" @click="preview(part.mention.id)"><mentionThumbnail v-if="mentionThumbnailProps(part.mention).thumbnail" class="inlineMentionThumbnail" v-bind="mentionThumbnailProps(part.mention)" :directory="directory"><icon-at :size="13" /></mentionThumbnail><icon-at v-else :size="13" /><span class="mentionLabel">{{ mentionName(part.mention) }}</span></button></tooltipHint><template v-else>{{ part.text }}</template></template></span>
  <modalDialog v-model="previewVisible" width="520px" alignCenter destroyOnClose>
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge"><icon-at /></span>
      <span :id="titleId" :class="titleClass">{{ selected?.label || "提及内容" }}</span>
      <span v-if="selected" class="dialogSubtitle">{{ sourceLabel(selected) }}</span>
    </template>
    <div v-if="selected" class="mentionPreview">
      <p v-if="loading || error" class="dialogMessage" :role="error ? 'alert' : 'status'">{{ loading ? '正在读取…' : error }}</p>
      <img v-else-if="previewUrl && ['IMAGE', 'MASK'].includes(selected.dataType)" :src="previewUrl" :alt="selected.label" @error="error = '无法预览该图片'" />
      <video v-else-if="previewUrl && selected.dataType === 'VIDEO'" :src="previewUrl" controls playsinline preload="metadata" @error="error = '无法预览该视频'" />
      <audio v-else-if="previewUrl && selected.dataType === 'AUDIO'" :src="previewUrl" controls preload="metadata" @error="error = '无法预览该音频'" />
      <p v-else-if="selected.dataType === 'FILE'" class="fileName"><icon-file :size="20" />{{ selected.label }}</p>
      <template v-else>
        <pre>{{ textValue.slice(0, 12000) }}</pre>
        <p v-if="textValue.length > 12000" class="truncateNotice">…（预览已截取，发送保留完整内容）</p>
      </template>
    </div>
    <template v-if="selected && removable" #footer>
      <actionButton variant="danger" size="medium" compactTouch @click="removeSelected">
        <icon-trash :size="18" aria-hidden="true" />
        <span>移除此引用</span>
      </actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import axios from "axios";
import { IconAt, IconFile, IconTrash } from "@tabler/icons-vue";
import type { AgentMention } from "@coda/contracts/agent/types";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import tooltipHint from "@/components/ui/tooltipHint.vue";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import { mentionName, mentionParts, mentionThumbnailProps } from "./mentionText";
import mentionThumbnail from "./mentionThumbnail.vue";

const props = defineProps<{ content?: string; mentions?: AgentMention[]; directory?: string; removable?: boolean }>();
const emit = defineEmits<{ remove: [id: string] }>();
const parts = computed(() => mentionParts(props.content ?? "", props.mentions));
const previewVisible = ref(false);
const selectedId = ref("");
const selected = computed(() => props.mentions?.find(mention => mention.id === selectedId.value));
const previewUrl = ref("");
const loading = ref(false);
const error = ref("");
const textValue = computed(() => {
  const value = selected.value?.value;
  return typeof value === "string" ? value : JSON.stringify(value, null, 2) ?? "";
});

function sourceLabel(mention: AgentMention) {
  return mention.source.kind === "asset" ? `全局素材 / ${mention.source.path}`
    : `${mention.source.canvasName} / ${mention.source.nodeName} / ${mention.source.outputName}（${mention.source.nodeId}）`;
}

function preview(id: string) {
  selectedId.value = id;
  previewVisible.value = true;
}

function removeSelected() {
  emit("remove", selectedId.value);
  previewVisible.value = false;
}

watch([previewVisible, selected, () => props.directory], async ([visible, mention, directory], _old, onCleanup) => {
  previewUrl.value = "";
  error.value = "";
  loading.value = false;
  if (!visible || !mention || !["IMAGE", "MASK", "VIDEO", "AUDIO"].includes(mention.dataType)) return;
  const value = mention.value as { url?: string; mimeType?: string } | null;
  let release = () => {};
  const controller = new AbortController();
  onCleanup(() => { controller.abort(); release(); });
  loading.value = true;
  try {
    if (mention.source.kind === "asset" && mentionThumbnailProps(mention).globalAsset) {
      const { data } = await axios.get<Blob>("/api/assets/read", { params: { path: mention.source.path }, responseType: "blob", signal: controller.signal });
      controller.signal.throwIfAborted();
      previewUrl.value = URL.createObjectURL(data);
      const url = previewUrl.value;
      release = () => URL.revokeObjectURL(url);
    } else if (directory && value?.url) {
      const preview = useWorkspaceFiles(directory).acquireUrl(value.url, value.mimeType);
      release = preview.release;
      const url = await preview.url;
      if (!controller.signal.aborted) previewUrl.value = url;
    } else throw new Error("引用文件不存在");
  } catch (cause) {
    if (!controller.signal.aborted) error.value = axios.isAxiosError(cause) ? cause.response?.data?.message || "无法读取引用文件，文件可能已被删除" : cause instanceof Error ? cause.message : "无法读取引用";
  } finally {
    if (!controller.signal.aborted) loading.value = false;
  }
});

defineExpose({ preview });
</script>

<style scoped lang="scss">
.mentionContent {
  white-space: pre-wrap;
  overflow-wrap: anywhere;

  .mentionTag {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    max-width: 100%;
    margin: 1px 2px;
    padding: 1px 5px;
    border: none;
    border-radius: var(--uiRadiusSm);
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
    font: inherit;
    text-align: left;
    vertical-align: middle;
    overflow-wrap: anywhere;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover,
    &:focus-visible {
      outline: none;
      background: var(--uiBrandTintStrong);
    }

    svg { flex-shrink: 0; }
    .inlineMentionThumbnail { width: 24px; height: 24px; border-radius: var(--uiRadiusSm); }
    .mentionLabel { min-width: 0; }
  }
}

.mentionPreview {
  img, video { display: block; max-width: 100%; max-height: 60vh; margin: auto; border-radius: var(--uiRadiusMd); }
  audio { width: 100%; }
  pre { margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; font: inherit; }
  .truncateNotice { margin: var(--uiSpace8) 0 0; color: var(--uiTextSecondary); font-size: var(--uiFontLabel); }
  .fileName { display: flex; align-items: center; justify-content: center; gap: var(--uiSpace8); margin: 0; }
}
</style>
