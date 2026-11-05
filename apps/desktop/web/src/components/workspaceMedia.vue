<template>
  <span class="workspaceMedia">
    <span v-if="error" class="mediaStatus mediaError" role="alert">{{ error }}</span>
    <span v-else-if="!url" class="mediaStatus" role="status" aria-busy="true">正在读取…</span>
    <img v-else-if="mimeType.startsWith('image/')" :src="url" :alt="name" @error="error = failedText" />
    <video v-else-if="mimeType.startsWith('video/')" :src="url" :aria-label="name" controls playsinline preload="metadata" @error="error = failedText" />
    <audio v-else :src="url" :aria-label="name" controls preload="metadata" @error="error = failedText" />
  </span>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { mentionAssetType } from "@coda/contracts/agent/mentionSources";
import useWorkspaceFiles from "@/lib/workspaceFiles";

// 工作区里的图片、视频、音频：按扩展名选播放方式，文件经 useWorkspaceFiles 读取，path 为工作区相对路径。
const props = defineProps<{ path: string; directory: string }>();
const failedText = "无法预览此文件";
const url = ref("");
const error = ref("");
const mimeType = computed(() => mentionAssetType(props.path).mimeType);
const name = computed(() => props.path.split("/").pop() || props.path);

watch([() => props.directory, () => props.path] as const, async ([directory, path], _previous, onCleanup) => {
  url.value = "";
  error.value = "";
  let cancelled = false;
  let release = () => {};
  onCleanup(() => { cancelled = true; release(); });
  try {
    const preview = useWorkspaceFiles(directory).acquireUrl(path, mimeType.value);
    release = preview.release;
    const resolved = await preview.url;
    if (!cancelled) url.value = resolved;
  } catch {
    if (!cancelled) error.value = failedText;
  }
}, { immediate: true });
</script>

<style scoped lang="scss">
.workspaceMedia {
  display: block;
  max-width: 100%;

  img,
  video {
    display: block;
    max-width: 100%;
    max-height: 360px;
    border-radius: var(--uiRadiusMd);
  }

  audio {
    display: block;
    width: min(360px, 100%);
  }

  .mediaStatus {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
  }

  .mediaError { color: var(--uiDangerText); }
}
</style>
