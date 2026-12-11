<template>
  <span class="markdownImageHost" v-bind="fileDataset(resolvedFile)" @error.capture="onImageError">
    <component v-if="error" :is="UI.ErrorComponent" variant="image" :message="error" />
    <component v-else :is="COMPONENT_RENDERERS.image" :key="directory + image.node.url" v-bind="image" :node="resolvedNode" />
  </span>
</template>

<script setup lang="ts">
import { computed, provide, ref, watch } from "vue";
import axios from "axios";
import { COMPONENT_RENDERERS, UI, useContext, type ImageNodeRendererProps } from "vue-stream-markdown";
import { useAgentScope } from "@/components/agent/scope";
import { imageEditorContextKey } from "@/components/ui/imageEditor/editorContext";
import {
  fileDataset,
  isAncestorDirectory,
  isDirectoryReadError,
  joinNativePath,
  parseMarkdownLink,
  resolveDialogFile,
  shouldTryFallbackFile,
  type ResolvedDialogFile,
} from "@/lib/codaFiles";
import useWorkspaceFiles from "@/lib/workspaceFiles";

const props = defineProps<{
  image: ImageNodeRendererProps;
  directory: string;
  workspace?: string;
  storeId?: string;
  streaming?: boolean;
  generatedImage?: string;
}>();
const scope = useAgentScope();
const imageUrl = ref("");
const loading = ref(false);
const error = ref("");
const resolvedFile = ref<ResolvedDialogFile>();
const retryCount = ref(0);
const remoteImage = computed(() => /^(?:https?:)?\/\//i.test(props.image.node.url));
const localLink = computed(() => {
  if (remoteImage.value) return undefined;
  const parsed = parseMarkdownLink(props.image.node.url);
  return parsed.kind === "local" ? parsed.path : undefined;
});
const workspaceImage = computed(() => remoteImage.value || Boolean(localLink.value));
const resolvedNode = computed(() => workspaceImage.value
  ? { ...props.image.node, url: imageUrl.value, loading: !!props.image.node.loading || loading.value }
  : props.image.node);
const { parsedNodes, provideContext } = useContext();
// ACT: 落盘图片按单张预览；多图切换需集中维护解析后的地址，避免重新请求原网址或相对路径。
provideContext({ parsedNodes: computed(() => workspaceImage.value ? [resolvedNode.value] : parsedNodes.value) });
provide(imageEditorContextKey, {
  directory: computed(() => resolvedFile.value?.directory ?? props.directory),
  sourcePath: computed(() => resolvedFile.value?.path),
});

function onImageError(event: Event) {
  if (event.target instanceof HTMLImageElement && imageUrl.value && !loading.value) {
    error.value = "无法预览此图片";
  }
}

watch(
  () => Boolean(props.streaming),
  (isStreaming, wasStreaming) => {
    if (wasStreaming && !isStreaming && error.value) retryCount.value++;
  },
);

watch(
  [
    () => props.directory,
    () => props.image.node.url,
    () => Boolean(props.image.node.loading),
    () => props.workspace ?? (props.storeId !== undefined ? undefined : scope.workspace?.()),
    () => props.storeId ?? scope.storeId?.(),
    () => props.generatedImage,
    retryCount,
  ],
  async ([directory, url, nodeLoading, activeWorkspace, activeStoreId, generatedImage], _previous, onCleanup) => {
    imageUrl.value = "";
    loading.value = false;
    error.value = "";
    resolvedFile.value = undefined;
    if (!workspaceImage.value || nodeLoading) return;
    loading.value = true;
    let cancelled = false;
    let release = () => {};
    onCleanup(() => { cancelled = true; release(); });
    const tryAcquire = async (targetDir: string, targetPath: string, mime?: string) => {
      const preview = useWorkspaceFiles(targetDir).acquireUrl(targetPath, mime);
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
    const acquireTarget = async (target: ResolvedDialogFile) => {
      try {
        const primaryUrl = await tryAcquire(target.directory, target.path);
        return primaryUrl ? { url: primaryUrl, file: target } : undefined;
      } catch (primaryErr) {
        if (shouldTryFallbackFile(primaryErr) && target.fallbackDirectory && target.fallbackPath) {
          try {
            const fallbackUrl = await tryAcquire(target.fallbackDirectory, target.fallbackPath);
            return fallbackUrl
              ? {
                  url: fallbackUrl,
                  file: {
                    directory: target.fallbackDirectory,
                    path: target.fallbackPath,
                    absolutePath: joinNativePath(target.fallbackDirectory, target.fallbackPath),
                  },
                }
              : undefined;
          } catch (fallbackErr) {
            throw axios.isAxiosError(fallbackErr) && fallbackErr.response?.status === 404 ? primaryErr : fallbackErr;
          }
        }
        throw primaryErr;
      }
    };
    try {
      if (remoteImage.value) {
        const files = useWorkspaceFiles(directory);
        const saved = await files.importImage(url.startsWith("//") ? `https:${url}` : url);
        if (cancelled) return;
        const resolvedUrl = await tryAcquire(directory, saved.path, saved.mimeType);
        if (!cancelled && resolvedUrl) {
          imageUrl.value = resolvedUrl;
          resolvedFile.value = {
            directory,
            path: saved.path,
            absolutePath: joinNativePath(directory, saved.path),
          };
        }
        return;
      }
      const localPath = localLink.value;
      if (!localPath) return;
      const context = {
        directory,
        workspace: activeWorkspace,
        storeId: activeStoreId,
      };
      const resolveGeneratedFallback = (failedDirectory?: string) => {
        if (!generatedImage) return undefined;
        const candidate = resolveDialogFile(generatedImage, context);
        if (!candidate) return undefined;
        if (!failedDirectory) {
          const cleanTrimmed = localPath.trim().replace(/[\\/]+$/, "");
          return /^(?:\.|~|~[\\/]\.coda)$/i.test(cleanTrimmed) || isAncestorDirectory(localPath, candidate.absolutePath)
            ? candidate
            : undefined;
        }
        return isAncestorDirectory(failedDirectory, candidate.absolutePath) ? candidate : undefined;
      };
      const target = resolveDialogFile(localPath, context);
      if (!target) {
        const fallbackCandidate = resolveGeneratedFallback();
        if (!fallbackCandidate) throw new Error("无法解析图片路径");
        const recovered = await acquireTarget(fallbackCandidate);
        if (!cancelled && recovered) {
          imageUrl.value = recovered.url;
          resolvedFile.value = recovered.file;
        }
        return;
      }
      try {
        const resolved = await acquireTarget(target);
        if (!cancelled && resolved) {
          imageUrl.value = resolved.url;
          resolvedFile.value = resolved.file;
        }
      } catch (primaryErr) {
        if (isDirectoryReadError(primaryErr)) {
          const fallbackCandidate = resolveGeneratedFallback(target.absolutePath);
          if (fallbackCandidate) {
            const recovered = await acquireTarget(fallbackCandidate);
            if (!cancelled && recovered) {
              imageUrl.value = recovered.url;
              resolvedFile.value = recovered.file;
              return;
            }
          }
        }
        throw primaryErr;
      }
    } catch (cause) {
      if (!cancelled) error.value = axios.isAxiosError<{ message?: string }>(cause)
        ? cause.response?.data?.message || cause.message || "图片保存或读取失败"
        : cause instanceof Error ? cause.message : "图片保存或读取失败";
    } finally {
      if (!cancelled) loading.value = false;
    }
  },
  { immediate: true },
);
</script>
