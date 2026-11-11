<template>
  <span class="markdownImageHost" v-bind="fileDataset(resolvedFile)">
    <component v-if="error" :is="UI.ErrorComponent" variant="image" :message="error" />
    <component v-else :is="COMPONENT_RENDERERS.image" :key="directory + image.node.url" v-bind="image" :node="resolvedNode" />
  </span>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import axios from "axios";
import { COMPONENT_RENDERERS, UI, useContext, type ImageNodeRendererProps } from "vue-stream-markdown";
import { useAgentScope } from "@/components/agent/scope";
import { fileDataset, joinNativePath, parseMarkdownLink, resolveDialogFile, type ResolvedDialogFile } from "@/lib/codaFiles";
import useWorkspaceFiles from "@/lib/workspaceFiles";

const props = defineProps<{ image: ImageNodeRendererProps; directory: string; workspace?: string; storeId?: string }>();
const scope = useAgentScope();
const imageUrl = ref("");
const loading = ref(false);
const error = ref("");
const resolvedFile = ref<ResolvedDialogFile>();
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

watch(
  [
    () => props.directory,
    () => props.image.node.url,
    () => Boolean(props.image.node.loading),
    () => props.workspace ?? scope.workspace?.(),
    () => props.storeId ?? scope.storeId?.(),
  ],
  async ([directory, url, streaming, activeWorkspace, activeStoreId], _previous, onCleanup) => {
    imageUrl.value = "";
    loading.value = false;
    error.value = "";
    resolvedFile.value = undefined;
    if (!workspaceImage.value || streaming) return;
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
      const target = resolveDialogFile(localPath, {
        directory,
        workspace: activeWorkspace,
        storeId: activeStoreId,
      });
      if (!target) throw new Error("无法解析图片路径");
      try {
        const resolvedUrl = await tryAcquire(target.directory, target.path);
        if (!cancelled && resolvedUrl) {
          imageUrl.value = resolvedUrl;
          resolvedFile.value = target;
        }
      } catch (primaryErr) {
        if (
          axios.isAxiosError(primaryErr)
          && primaryErr.response?.status === 404
          && target.fallbackDirectory
          && target.fallbackPath
        ) {
          const fallbackUrl = await tryAcquire(target.fallbackDirectory, target.fallbackPath);
          if (!cancelled && fallbackUrl) {
            imageUrl.value = fallbackUrl;
            resolvedFile.value = {
              directory: target.fallbackDirectory,
              path: target.fallbackPath,
              absolutePath: joinNativePath(target.fallbackDirectory, target.fallbackPath),
            };
          }
        } else {
          throw primaryErr;
        }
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
