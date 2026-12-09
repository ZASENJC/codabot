<template>
  <span class="workspaceMedia" v-bind="fileDataset(resolvedTarget)">
    <span v-if="error" class="mediaStatus mediaError" role="alert">{{ error }}</span>
    <span v-else-if="!url && size" class="mediaPlaceholder" :style="boxStyle(size)" role="status" aria-busy="true" aria-label="正在读取" />
    <span v-else-if="!url" class="mediaStatus" role="status" aria-busy="true">正在读取…</span>
    <chatImage
      v-else-if="kind === 'image'"
      :class="{ mediaReveal: reveal }"
      :style="boxStyle(size)"
      :src="url"
      :alt="name"
      :title="name"
      :directory="resolvedTarget?.directory ?? directory"
      :sourcePath="resolvedTarget?.path ?? path"
      @error="error = failedText" />
    <video v-else-if="kind === 'video'" :class="{ mediaReveal: reveal }" :style="boxStyle(size)" :src="url" :aria-label="name" controls playsinline preload="metadata" @error="error = failedText" />
    <audio v-else :src="url" :aria-label="name" controls preload="metadata" @error="error = failedText" />
  </span>
</template>

<script lang="ts">
type MediaSize = { width: number; height: number };
// 读过的图片、视频尺寸按目录与路径记下：虚拟列表把行滚出再滚回时重新挂载，先按原尺寸占位，行高不再先缩后撑。
// ACT: 只留最近 300 条，超出丢最早的；尺寸很小，不随文件改动失效（同路径换了文件时下次读完按新尺寸显示）。
const mediaSizes = new Map<string, MediaSize>();
const sizeLimit = 300;
const maxHeight = 360;

function rememberSize(key: string, size: MediaSize) {
  mediaSizes.delete(key);
  mediaSizes.set(key, size);
  if (mediaSizes.size > sizeLimit) mediaSizes.delete(mediaSizes.keys().next().value!);
}

// 在页面外先解码图片、读出视频的画面尺寸，再一次性按最终尺寸放进对话：不再“读取中 → 0 高 → 实际高度”连跳几次，
// 每跳一次都会触发贴底滚动与顶起动画，看起来就是卡顿；图片解码也不占插入那一帧。
async function measureMedia(url: string, kind: "image" | "video"): Promise<MediaSize | undefined> {
  if (kind === "image") {
    const image = new Image();
    image.src = url;
    await image.decode();
    return image.naturalWidth && image.naturalHeight ? { width: image.naturalWidth, height: image.naturalHeight } : undefined;
  }
  const video = document.createElement("video");
  video.preload = "metadata";
  video.muted = true;
  try {
    await new Promise<void>((resolve, reject) => {
      video.onloadedmetadata = () => resolve();
      video.onerror = () => reject(new Error("无法读取视频"));
      video.src = url;
    });
    return video.videoWidth && video.videoHeight ? { width: video.videoWidth, height: video.videoHeight } : undefined;
  } finally {
    video.removeAttribute("src");
    video.load();
  }
}

// 按比例算出显示尺寸：不超过容器宽、原始宽和 360px 高；高度由 aspect-ratio 推出，加载前后同一个盒子。
function boxStyle(size?: MediaSize) {
  if (!size) return undefined;
  return { aspectRatio: `${size.width} / ${size.height}`, width: `min(100%, ${size.width}px, ${maxHeight * size.width / size.height}px)` };
}
</script>

<script setup lang="ts">
import axios from "axios";
import { computed, ref, watch } from "vue";
import { mentionAssetType } from "@coda/contracts/agent/mentionSources";
import { useAgentScope } from "@/components/agent/scope";
import chatImage from "@/components/bot/chatImage.vue";
import { fileDataset, joinNativePath, resolveDialogFile, shouldTryFallbackFile, type ResolvedDialogFile } from "@/lib/codaFiles";
import useWorkspaceFiles from "@/lib/workspaceFiles";

// 工作区里的图片、视频、音频：按扩展名选播放方式，文件经 useWorkspaceFiles 读取，path 为工作区相对路径。
const props = defineProps<{
  path: string;
  directory: string;
  fallbackDirectory?: string;
  fallbackPath?: string;
  absolutePath?: string;
}>();
const scope = useAgentScope();
const failedText = "无法预览此文件";
const url = ref("");
const error = ref("");
const size = ref<MediaSize>();
// 第一次打开时淡入；滚回来重新挂载、已按原尺寸占位的不再播放。
const reveal = ref(false);
const activeFile = ref<ResolvedDialogFile>();
const resolvedTarget = computed<ResolvedDialogFile | undefined>(() => {
  if (activeFile.value) return activeFile.value;
  if (props.absolutePath) {
    return {
      directory: props.directory,
      path: props.path,
      absolutePath: props.absolutePath,
      fallbackDirectory: props.fallbackDirectory,
      fallbackPath: props.fallbackPath,
    };
  }
  return resolveDialogFile(props.path, {
    directory: props.directory,
    workspace: scope.workspace?.(),
    storeId: scope.storeId?.(),
  }) ?? {
    directory: props.directory,
    path: props.path,
    absolutePath: joinNativePath(props.directory, props.path),
  };
});
const mimeType = computed(() => mentionAssetType(props.path).mimeType);
const kind = computed(() => mimeType.value.startsWith("image/") ? "image" : mimeType.value.startsWith("video/") ? "video" : "audio");
const name = computed(() => props.path.split(/[\\/]/).pop() || props.path);

watch(
  [
    () => props.directory,
    () => props.path,
    () => props.fallbackDirectory,
    () => props.fallbackPath,
    () => props.absolutePath ? undefined : scope.workspace?.(),
    () => props.absolutePath ? undefined : scope.storeId?.(),
    () => props.absolutePath,
  ],
  async ([directory, rawPath, propFallbackDir, propFallbackPath, scopeWorkspace, scopeStoreId, absolutePath], _previous, onCleanup) => {
    const inferred = absolutePath
      ? {
          directory,
          path: rawPath,
          absolutePath,
          fallbackDirectory: propFallbackDir,
          fallbackPath: propFallbackPath,
        }
      : (resolveDialogFile(rawPath, { directory, workspace: scopeWorkspace, storeId: scopeStoreId }) ?? {
          directory,
          path: rawPath,
          absolutePath: joinNativePath(directory, rawPath),
        });
    const key = JSON.stringify([inferred.directory, inferred.path]);
    const media = kind.value;
    url.value = "";
    error.value = "";
    activeFile.value = inferred;
    size.value = mediaSizes.get(key);
    reveal.value = !size.value;
    let cancelled = false;
    let release = () => {};
    onCleanup(() => { cancelled = true; release(); });
    const tryAcquire = async (targetDir: string, targetPath: string) => {
      const preview = useWorkspaceFiles(targetDir).acquireUrl(targetPath, mimeType.value);
      let handedOff = false;
      try {
        const resolved = await preview.url;
        if (cancelled) {
          preview.release();
          return undefined;
        }
        release = preview.release;
        handedOff = true;
        return resolved;
      } finally {
        if (!handedOff) preview.release();
      }
    };
    try {
      let resolved: string | undefined;
      try {
        resolved = await tryAcquire(inferred.directory, inferred.path);
      } catch (primaryErr) {
        if (shouldTryFallbackFile(primaryErr) && inferred.fallbackDirectory && inferred.fallbackPath) {
          try {
            resolved = await tryAcquire(inferred.fallbackDirectory, inferred.fallbackPath);
          } catch (fallbackErr) {
            throw axios.isAxiosError(fallbackErr) && fallbackErr.response?.status === 404 ? primaryErr : fallbackErr;
          }
          if (!cancelled) {
            activeFile.value = {
              directory: inferred.fallbackDirectory,
              path: inferred.fallbackPath,
              absolutePath: joinNativePath(inferred.fallbackDirectory, inferred.fallbackPath),
            };
          }
        } else {
          throw primaryErr;
        }
      }
      if (!resolved || cancelled) return;
      const measured = media === "audio" ? undefined : await measureMedia(resolved, media);
      if (cancelled) return;
      if (measured) rememberSize(key, measured);
      size.value = measured;
      url.value = resolved;
    } catch (cause) {
      if (!cancelled) error.value = axios.isAxiosError<{ message?: string }>(cause)
        ? cause.response?.data?.message || cause.message || failedText
        : failedText;
    }
  },
  { immediate: true },
);
</script>

<style scoped lang="scss">
.workspaceMedia {
  display: block;
  max-width: 100%;

  img,
  video,
  .mediaPlaceholder {
    display: block;
    max-width: 100%;
    max-height: 360px;
    border-radius: var(--uiRadiusMd);
  }

  .mediaPlaceholder { background: var(--uiFillSubtle); }

  // 只动透明度与缩放（合成层），不动布局；减弱动效时时长为 0。
  .mediaReveal { animation: mediaReveal var(--uiDurationSlow) var(--uiEaseOutExpo) both; }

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

@keyframes mediaReveal {
  from { opacity: 0; transform: scale(0.97); }
}
</style>
