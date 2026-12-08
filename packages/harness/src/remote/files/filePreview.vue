<template>
  <section class="filePreview" aria-label="文件预览">
    <header class="previewHead">
      <span class="previewName" :title="path">{{ name }}</span>
      <span v-if="data" class="previewMeta">{{ formatSize(data.size) }}</span>
      <button
        v-if="canRender"
        type="button"
        class="previewClose"
        :class="{ active: rendered }"
        :aria-pressed="rendered"
        aria-label="Markdown 预览"
        :title="rendered ? '显示源码' : 'Markdown 预览'"
        @click="toggleRendered">
        <icon-markdown :size="13" aria-hidden="true" />
      </button>
      <button
        v-if="imageEditor && remoteImageSrc"
        type="button"
        class="previewClose"
        aria-label="编辑图片"
        title="打开图片编辑器"
        @click="imageEditorOpen = true">
        <icon-edit :size="13" aria-hidden="true" />
      </button>
      <button type="button" class="previewClose" aria-label="关闭预览" @click="emit('close')">
        <icon-x :size="13" aria-hidden="true" />
      </button>
    </header>
    <p v-if="loading" class="previewNote">正在读取…</p>
    <p v-else-if="error" class="previewNote danger" role="alert">{{ error }}</p>
    <template v-else-if="data">
      <div v-if="rendered" ref="docRef" class="previewDoc" @click.capture="onDocClick">
        <component :is="markdownView" :content="data.text ?? ''" :resolveImage="imageResolver" />
      </div>
      <pre v-else-if="data.kind === 'text'" class="previewText" dir="ltr">{{ data.text }}</pre>
      <div v-else-if="data.kind === 'image'" class="previewImage">
        <img
          :src="remoteImageSrc"
          :alt="name"
          :role="imageEditor ? 'button' : undefined"
          :tabindex="imageEditor ? 0 : undefined"
          :title="imageEditor ? '点击打开图片编辑器' : name"
          :class="{ isEditable: Boolean(imageEditor) }"
          @click="imageEditor && (imageEditorOpen = true)"
          @keydown.enter.prevent="imageEditor && (imageEditorOpen = true)"
          @keydown.space.prevent="imageEditor && (imageEditorOpen = true)" />
      </div>
      <p v-else class="previewNote">{{ data.kind === "tooLarge" ? "图片超过 8 MiB，无法预览，可右键下载" : "二进制文件，无法预览" }}</p>
      <p v-if="data.truncated" class="previewNote">仅显示前 1 MiB</p>
    </template>
    <component
      :is="imageEditor"
      v-if="imageEditor && remoteImageSrc"
      v-model:open="imageEditorOpen"
      :src="remoteImageSrc"
      :title="name"
      :allowAiEdit="false" />
  </section>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { IconEdit, IconMarkdown, IconX } from "@tabler/icons-vue";
import type { HarnessRemoteFilePreview } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { errorMessage } from "../remoteApi";
import { useRemoteSession } from "../remoteSession";
import { openRemoteUrl } from "../openRemoteUrl";
import { baseName, formatSize } from "./filesFormat";
import { createImageResolver, docLinkOf, isMarkdownDoc, markdownRendered, statDocPath } from "./markdownDoc";

const props = defineProps<{ hostId: string; path: string; data?: HarnessRemoteFilePreview; loading: boolean; error: string }>();
// `open`：文档里点了另一个远端文件或目录，由文件栏进入并选中。
const emit = defineEmits<{ close: []; open: [path: string, kind: "file" | "dir"] }>();
const { toast, remote, components: { markdownView, imageEditor } } = useHost();
const session = useRemoteSession();
const name = computed(() => baseName(props.path));
const imageEditorOpen = ref(false);
const remoteImageSrc = computed(() =>
  props.data?.kind === "image" ? `data:${props.data.mime};base64,${props.data.dataBase64}` : "",
);

// Markdown 文档默认渲染，可切回源码；选择与预览框共用、本次运行内沿用。
const docRef = ref<HTMLElement>();
const canRender = computed(() => Boolean(markdownView && props.data?.kind === "text" && isMarkdownDoc(props.path, props.data.text ?? "")));
const rendered = computed(() => canRender.value && markdownRendered.value);
const imageResolver = computed(() => createImageResolver(props.hostId, props.path));

function toggleRendered() {
  markdownRendered.value = !markdownRendered.value;
}

async function onDocClick(event: MouseEvent) {
  const anchor = (event.target as Element | null)?.closest?.("a[href]");
  if (!anchor) return;
  event.preventDefault();
  event.stopPropagation();
  const link = docLinkOf(props.path, anchor.getAttribute("href") ?? "");
  try {
    if (link.kind === "anchor") {
      const slug = (text: string) => text.trim().toLowerCase().replace(/[^\p{L}\p{N}\s_-]/gu, "").replace(/\s/gu, "-");
      const root = docRef.value;
      const target = root && ([...root.querySelectorAll("[id]")].find(element => element.id === link.id)
        ?? [...root.querySelectorAll("h1, h2, h3, h4, h5, h6")].find(element => slug(element.textContent ?? "") === slug(link.id)));
      target?.scrollIntoView({ block: "start" });
    } else if (link.kind === "url") await openRemoteUrl(session, remote.openExternal, props.hostId, link.url);
    else if (link.kind === "path") {
      const hit = await statDocPath(props.hostId, link.path);
      if (hit) emit("open", hit.path, hit.kind);
      else toast.warning(`远端没有找到 ${link.path}`);
    }
  } catch (failure) {
    toast.error(errorMessage(failure, "打开链接失败"));
  }
}
</script>

<style lang="scss" scoped>
.filePreview {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  min-height: 0;
  padding: var(--uiSpace6) var(--uiSpace8);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .previewHead {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace8);
    font-size: var(--uiFontCaption);
  }

  .previewName {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    color: var(--uiTextPrimary);
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .previewMeta {
    color: var(--uiTextTertiary);
  }

  .previewClose {
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;

    &:hover {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }

    &.active {
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
    }
  }

  .previewDoc {
    flex: 1;
    min-height: 0;
    overflow: auto;
    font-size: var(--uiFontBodySm);
  }

  .previewText {
    flex: 1;
    min-height: 0;
    margin: 0;
    overflow: auto;
    color: var(--uiTextPrimary);
    font-family: var(--uiFontMono, ui-monospace, monospace);
    font-size: var(--uiFontCaption);
    line-height: 1.5;
    white-space: pre;
  }

  .previewImage {
    display: grid;
    flex: 1;
    min-height: 0;
    place-items: center;
    overflow: auto;

    img {
      max-width: 100%;
      max-height: 100%;
      object-fit: contain;

      &.isEditable {
        cursor: zoom-in;
      }
    }
  }

  .previewNote {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);

    &.danger {
      color: var(--uiDangerText);
    }
  }
}
</style>
