<template>
  <modalDialog :modelValue="Boolean(target)" :title="name" width="860px" @update:modelValue="(value: boolean) => { if (!value) emit('close', false); }">
    <div class="fileViewer">
      <div class="viewerMeta">
        <span class="metaPath" dir="ltr" :title="target?.path">{{ target?.path }}</span>
        <span v-if="infoText" class="metaInfo">{{ infoText }}</span>
        <button
          v-if="canRender"
          type="button"
          class="metaButton"
          :class="{ active: rendered }"
          :aria-pressed="rendered"
          aria-label="Markdown 预览"
          :title="rendered ? '显示源码' : 'Markdown 预览'"
          @click="toggleRendered">
          <icon-markdown :size="15" aria-hidden="true" />
        </button>
        <button
          v-if="imageEditor && remoteImageSrc"
          type="button"
          class="metaButton"
          aria-label="编辑图片"
          title="打开图片编辑器"
          @click="imageEditorOpen = true">
          <icon-edit :size="14" aria-hidden="true" />
        </button>
        <button type="button" class="metaButton" aria-label="下载到本机" title="下载到…" @click="target && emit('download', target.path)">
          <icon-download :size="14" aria-hidden="true" />
        </button>
        <button type="button" class="metaButton" aria-label="复制路径" title="复制路径" @click="copyPath">
          <icon-copy :size="14" aria-hidden="true" />
        </button>
        <button type="button" class="metaButton" aria-label="在远端文件中显示" title="在远端文件中显示" @click="reveal">
          <icon-folder-search :size="14" aria-hidden="true" />
        </button>
      </div>
      <p v-if="loading" class="viewerNote">正在读取…</p>
      <p v-else-if="error" class="viewerNote danger" role="alert">{{ error }}</p>
      <template v-else-if="data">
        <div v-if="rendered" ref="docRef" class="viewerDoc" @click.capture="onDocClick">
          <component :is="markdownView" :content="data.text ?? ''" :resolveImage="imageResolver" />
        </div>
        <div v-else-if="data.kind === 'text'" ref="scrollRef" class="viewerCode">
          <div class="codeInner">
            <pre class="codeGutter" aria-hidden="true">{{ gutterText }}</pre>
            <pre ref="textRef" class="codeText" dir="ltr">{{ data.text }}</pre>
            <div v-if="markTop !== undefined" class="lineMark" :style="{ top: `${markTop}px`, height: `${lineHeight}px` }" aria-hidden="true" />
          </div>
        </div>
        <div v-else-if="data.kind === 'image'" class="viewerImage">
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
        <div v-else class="viewerNote blocked">
          <span>{{ data.kind === "tooLarge" ? "图片超过 8 MiB，无法预览" : "二进制文件，无法预览" }}</span>
          <actionButton variant="secondary" size="small" @click="target && emit('download', target.path)">
            <icon-download :size="14" aria-hidden="true" />
            <span>下载到…</span>
          </actionButton>
        </div>
        <p v-if="lineBeyond" class="viewerNote">第 {{ target?.line }} 行不在预览范围内</p>
        <p v-else-if="data.truncated" class="viewerNote">仅显示前 1 MiB</p>
      </template>
    </div>
  </modalDialog>
  <component
    :is="imageEditor"
    v-if="imageEditor && remoteImageSrc"
    v-model:open="imageEditorOpen"
    :src="remoteImageSrc"
    :title="name"
    :allowAiEdit="false" />
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { IconCopy, IconDownload, IconEdit, IconFolderSearch, IconMarkdown } from "@tabler/icons-vue";
import type { HarnessRemoteFilePreview } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { errorMessage } from "../remoteApi";
import type { PathTarget } from "../linkResolver";
import { previewRemoteFile } from "./filesApi";
import { baseName, formatSize } from "./filesFormat";
import { requestFileReveal } from "./fileReveal";
import { createImageResolver, docLinkOf, isMarkdownDoc, markdownRendered, statDocPath } from "./markdownDoc";
import { useRemoteSession } from "../remoteSession";
import { openRemoteUrl } from "../openRemoteUrl";

// 远程终端与中栏远程会话里点开的文件：只读查看，带行号，按 `:行号` 定位并高亮该行；Markdown 文档可切换渲染预览与源码。
const props = defineProps<{ hostId: string; target: PathTarget | null }>();
// `revealed`：因「在远端文件中显示」而关闭，焦点交给文件栏。
// `navigate`：文档里点了另一个远端文件，换到它。`download`：下载到本机，目录与进度由打开它的一方处理。
const emit = defineEmits<{ close: [revealed: boolean]; navigate: [target: PathTarget]; download: [path: string] }>();

const { toast, remote, components: { modalDialog, actionButton, markdownView, imageEditor } } = useHost();
const session = useRemoteSession();

const data = ref<HarnessRemoteFilePreview>();
const imageEditorOpen = ref(false);
const remoteImageSrc = computed(() =>
  data.value?.kind === "image" ? `data:${data.value.mime};base64,${data.value.dataBase64}` : "",
);
const loading = ref(false);
const error = ref("");
const scrollRef = ref<HTMLElement>();
const docRef = ref<HTMLElement>();
// 打开时的显示方式：带行号跳过来的看源码（才能定位那一行），其余沿用上次的选择。
const showRendered = ref(true);
const canRender = computed(() => Boolean(markdownView && props.target && data.value?.kind === "text" && isMarkdownDoc(props.target.path, data.value.text ?? "")));
const rendered = computed(() => canRender.value && showRendered.value);
const imageResolver = computed(() => (props.target ? createImageResolver(props.hostId, props.target.path) : undefined));
const textRef = ref<HTMLElement>();
const lineHeight = ref(20);
let loadSeq = 0;
// 对话框入场时内容可能还没有布局（高度为 0），定位要等滚动框有了尺寸再做。
let pendingScroll = false;
let sizeObserver: ResizeObserver | undefined;

const name = computed(() => (props.target ? baseName(props.target.path) : ""));
const lineCount = computed(() => (data.value?.kind === "text" ? (data.value.text ?? "").split("\n").length : 0));
const gutterText = computed(() => Array.from({ length: lineCount.value }, (_, index) => index + 1).join("\n"));
const lineBeyond = computed(() => Boolean(data.value?.kind === "text" && props.target?.line && props.target.line > lineCount.value));
const markTop = computed(() => {
  const line = props.target?.line;
  if (!line || data.value?.kind !== "text" || line > lineCount.value) return undefined;
  return (line - 1) * lineHeight.value;
});
const infoText = computed(() => {
  const parts: string[] = [];
  if (data.value) parts.push(formatSize(data.value.size));
  if (props.target?.line) parts.push(`第 ${props.target.line} 行${props.target.column ? `，第 ${props.target.column} 列` : ""}`);
  return parts.join(" · ");
});

watch(() => props.target, target => {
  data.value = undefined;
  error.value = "";
  imageEditorOpen.value = false;
  showRendered.value = !target?.line && markdownRendered.value;
  if (target) void load(target);
}, { immediate: true });

async function load(target: PathTarget) {
  const seq = ++loadSeq;
  loading.value = true;
  try {
    const result = await previewRemoteFile(props.hostId, target.path);
    if (seq !== loadSeq) return;
    data.value = result;
    pendingScroll = true;
  } catch (failure) {
    if (seq === loadSeq) error.value = errorMessage(failure, "读取远端文件失败");
  } finally {
    if (seq === loadSeq) loading.value = false;
  }
  // 「正在读取…」撤下后滚动框才渲染出来：此时先试一次，滚动框还没有尺寸（对话框入场中）就交给尺寸监听。
  if (seq !== loadSeq) return;
  await nextTick();
  scrollToLine();
}

// 目标行放在可视区上方三分之一处。
function scrollToLine() {
  const text = textRef.value;
  const box = scrollRef.value;
  if (!pendingScroll || !text || !box?.clientHeight) return;
  pendingScroll = false;
  const measured = parseFloat(getComputedStyle(text).lineHeight);
  if (Number.isFinite(measured) && measured > 0) lineHeight.value = measured;
  if (markTop.value !== undefined) box.scrollTop = Math.max(0, markTop.value - box.clientHeight / 3);
}

watch(scrollRef, box => {
  sizeObserver?.disconnect();
  sizeObserver = undefined;
  if (!box) return;
  sizeObserver = new ResizeObserver(() => scrollToLine());
  sizeObserver.observe(box);
});

onBeforeUnmount(() => sizeObserver?.disconnect());

function toggleRendered() {
  showRendered.value = !showRendered.value;
  markdownRendered.value = showRendered.value;
  // 切回源码时按目标行重新定位
  if (!showRendered.value) pendingScroll = true;
}

// 文档里的链接：页内锚点滚到对应标题；网址在本机浏览器打开（远端本机的先转发端口）；远端文件换到它，目录在「文件」视图打开。
async function onDocClick(event: MouseEvent) {
  const anchor = (event.target as Element | null)?.closest?.("a[href]");
  if (!anchor || !props.target) return;
  event.preventDefault();
  event.stopPropagation();
  const link = docLinkOf(props.target.path, anchor.getAttribute("href") ?? "");
  try {
    if (link.kind === "anchor") scrollToHeading(link.id);
    else if (link.kind === "url") await openRemoteUrl(session, remote.openExternal, props.hostId, link.url);
    else if (link.kind === "path") {
      const hit = await statDocPath(props.hostId, link.path);
      if (!hit) toast.warning(`远端没有找到 ${link.path}`);
      else if (hit.kind === "file") emit("navigate", { path: hit.path, kind: "file" });
      else {
        requestFileReveal({ hostId: props.hostId, path: hit.path, kind: "dir" });
        emit("close", true);
      }
    }
  } catch (failure) {
    toast.error(errorMessage(failure, "打开链接失败"));
  }
}

// 标题的锚点按 GitHub 的写法比对（小写、去标点、空格换连字符），渲染器自己给了 id 的优先。
const slugOf = (text: string) => text.trim().toLowerCase().replace(/[^\p{L}\p{N}\s_-]/gu, "").replace(/\s/gu, "-");
function scrollToHeading(id: string) {
  const root = docRef.value;
  if (!root) return;
  const byId = [...root.querySelectorAll("[id]")].find(element => element.id === id);
  const heading = byId ?? [...root.querySelectorAll("h1, h2, h3, h4, h5, h6")].find(element => slugOf(element.textContent ?? "") === slugOf(id));
  heading?.scrollIntoView({ block: "start" });
}

async function copyPath() {
  if (!props.target) return;
  try {
    await navigator.clipboard.writeText(props.target.path);
    toast.success("已复制路径");
  } catch {
    toast.error("复制失败");
  }
}

function reveal() {
  if (!props.target) return;
  requestFileReveal({ hostId: props.hostId, path: props.target.path, kind: "file" });
  emit("close", true);
}
</script>

<style lang="scss" scoped>
.fileViewer {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-width: 0;
}

.viewerMeta {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
}

.metaPath {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  color: var(--uiTextSecondary);
  font-family: var(--uiFontMono);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.metaInfo {
  flex-shrink: 0;
  color: var(--uiTextTertiary);
}

.metaButton {
  display: grid;
  flex-shrink: 0;
  place-items: center;
  width: 22px;
  height: 22px;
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

.viewerDoc {
  height: min(62vh, 560px);
  padding: var(--uiSpace8) var(--uiSpace16);
  overflow: auto;
  overscroll-behavior: contain;
  border-radius: var(--uiRadiusSm);
  background: var(--uiBgCanvas);
}

.viewerCode {
  height: min(62vh, 560px);
  overflow: auto;
  overscroll-behavior: contain;
  border-radius: var(--uiRadiusSm);
  background: var(--uiBgCanvas);
}

.codeInner {
  position: relative;
  display: flex;
  min-width: max-content;
  min-height: 100%;
}

.codeGutter,
.codeText {
  margin: 0;
  padding: var(--uiSpace6) 0;
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineMono);
  white-space: pre;
  tab-size: 4;
}

// 行号随横向滚动固定在左侧。
.codeGutter {
  position: sticky;
  left: 0;
  z-index: 1;
  min-width: 44px;
  padding-right: var(--uiSpace10);
  padding-left: var(--uiSpace8);
  background: var(--uiBgCanvas);
  color: var(--uiTextTertiary);
  text-align: right;
  user-select: none;
}

.codeText {
  padding-right: var(--uiSpace12);
  color: var(--uiTextPrimary);
}

// 目标行：压在行号与正文之上的淡色横带，不挡选择与复制。
.lineMark {
  position: absolute;
  right: 0;
  left: 0;
  z-index: 2;
  margin-top: var(--uiSpace6);
  background: color-mix(in srgb, var(--uiBrandText) 14%, transparent);
  pointer-events: none;
}

.viewerImage {
  display: grid;
  max-height: min(62vh, 560px);
  place-items: center;
  overflow: auto;

  img {
    max-width: 100%;
    max-height: min(62vh, 560px);
    object-fit: contain;

    &.isEditable {
      cursor: zoom-in;
    }
  }
}

.viewerNote {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);

  &.danger {
    color: var(--uiDangerText);
  }

  &.blocked {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace12);
    padding: var(--uiSpace32) 0;
  }
}
</style>
