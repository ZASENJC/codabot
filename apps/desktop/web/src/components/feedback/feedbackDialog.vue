<template>
  <modalDialog
    v-model="visible"
    class="feedbackDialog"
    :class="{ isSending: sending }"
    width="440px"
    alignCenter
    :closeOnClickModal="false"
    :closeOnPressEscape="!sending"
    :showClose="!sending"
    @closed="handleDialogClosed">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="brand"><icon-message-report aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">{{ error ? "报告给开发者" : "反馈" }}</span>
      <span class="dialogSubtitle">{{ error ? "说说刚才发生了什么，开发者会照着去修" : "遇到问题或有想法，都可以告诉开发者" }}</span>
    </template>
    <form
      ref="formRef"
      :class="{ isDraggingImages: draggingImages }"
      @submit.prevent="submit"
      @dragenter.prevent="onDragEnter"
      @dragover.prevent="onDragOver"
      @dragleave.prevent="onDragLeave"
      @drop.prevent="onDropImages">
      <p v-if="error" class="attachedError" :title="`${error.name}: ${error.message}`">
        <icon-bug :size="14" aria-hidden="true" />
        <span>已附上刚才的错误：{{ error.name }}: {{ error.message }}</span>
      </p>
      <formField label="发生了什么" required>
        <textInput
          v-model="description"
          type="textarea"
          autofocus
          :disabled="sending"
          :autosize="{ minRows: 3, maxRows: 8 }"
          :maxlength="maxLength"
          placeholder="比如：点了运行之后画布卡住，一直没有输出（可直接粘贴截图）" />
      </formField>
      <formField label="怎么触发的（选填）">
        <textInput
          v-model="steps"
          type="textarea"
          :disabled="sending"
          :autosize="{ minRows: 2, maxRows: 6 }"
          :maxlength="maxLength"
          placeholder="按顺序写下操作步骤，开发者能更快复现" />
      </formField>
      <formField :label="`截图或图片（选填，支持粘贴，${images.length}/${maxFeedbackImages}）`">
        <input
          ref="imageInput"
          type="file"
          accept="image/png,image/jpeg,image/webp,image/gif"
          multiple
          hidden
          :disabled="sending || images.length >= maxFeedbackImages"
          @change="onSelectImageFiles" />
        <div class="feedbackImageRow">
          <div v-for="(img, index) in images" :key="img.id" class="feedbackImageItem">
            <imagePreview
              class="feedbackImageThumb"
              :src="img.previewUrl"
              fit="cover"
              :previewSrcList="previewUrls"
              :initialIndex="index"
              :alt="`附图 ${index + 1}`" />
            <button
              type="button"
              class="removeImageBtn"
              :disabled="sending"
              :aria-label="`移除附图 ${index + 1}`"
              @click="removeImage(index)">
              <icon-x :size="12" aria-hidden="true" />
            </button>
          </div>
          <template v-if="images.length < maxFeedbackImages">
            <button
              type="button"
              class="imageActionBtn"
              :disabled="sending || processingImages"
              aria-label="添加本地图片"
              @click="imageInput?.click()">
              <icon-photo-plus :size="16" aria-hidden="true" />
              <span>添加图片</span>
            </button>
            <button
              v-if="!isMobile"
              type="button"
              class="imageActionBtn"
              :disabled="sending || processingImages"
              aria-label="从剪贴板粘贴图片"
              @click="pasteFromClipboard">
              <icon-clipboard :size="16" aria-hidden="true" />
              <span>粘贴图片</span>
            </button>
          </template>
        </div>
      </formField>
      <checkBox v-model="includeLogs" :disabled="sending">附带运行日志</checkBox>
      <details class="preview" @toggle="togglePreview">
        <summary>查看将发送的内容</summary>
        <pre v-if="preview">{{ formatFeedbackPreview(preview) }}</pre>
      </details>
      <p class="privacyNote">描述、步骤与报错摘要脱敏后将公开同步至 GitHub Issue；截图与运行日志仅留存后台排查，不含账号信息。</p>
      <inlineAlert v-if="failure" :title="failure" type="error" showIcon />
    </form>
    <!-- 提交时弹窗缩成卡片后显出的卡面；整个弹窗缩小一半，所以卡面用大一档的尺寸。 -->
    <div ref="face" class="sendFace" aria-hidden="true">
      <span class="faceIcon">
        <icon-circle-check v-if="sent" :size="48" />
        <icon-send v-else :size="48" />
      </span>
      <span class="faceText">{{ sent ? "已送达" : "正在发送…" }}</span>
    </div>
    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch :disabled="sending" @click="visible = false">取消</actionButton>
      <actionButton variant="ink" size="medium" compactTouch :loading="sending" :disabled="!description.trim() || processingImages" @click="submit">提交反馈</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { clientApi } from "@coda/contracts/clientApi";
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, useTemplateRef, watch } from "vue";
import { toast, type ToastHandle } from "@/components/ui/toast";
import { IconBug, IconCircleCheck, IconClipboard, IconMessageReport, IconPhotoPlus, IconSend, IconX } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import checkBox from "@/components/ui/checkBox.vue";
import formField from "@/components/ui/formField.vue";
import imagePreview from "@/components/ui/imagePreview.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import textInput from "@/components/ui/textInput.vue";
import { botDirectory, botRequest } from "@/components/bot/botState";
import { isStandaloneApp } from "@/lib/appProduct";
import { readClipboardFiles, readClipboardImage } from "@/lib/clipboard";
import { onFileDrop, type ShellFileDropEvent } from "@/lib/fileDrop";
import { isLinuxWindow, isMobile } from "@/lib/platform";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import { useWorkspaceStore } from "@/stores/workspace";
import {
  backendFeedbackLogs,
  buildFeedbackReport,
  closeFeedback,
  formatFeedbackPreview,
  loadBackendFeedbackLogs,
  markFeedbackDialogVisible,
  maxFeedbackImages,
  openFeedbackIssueUrl,
  prepareFeedbackImage,
  submitFeedback,
  type FeedbackError,
  type FeedbackReport,
  type PreparedFeedbackImage,
} from "@/lib/feedback";
import { foldIntoCard } from "./sendMotion";

// 反馈弹窗：从报错通知进入时附带那次错误，从用户菜单进入时不带。提交时弹窗缩成卡片，发送成功后滑出屏幕底部再关闭。
const props = defineProps<{ sessionId: number; error?: FeedbackError }>();
const maxLength = 4000;

const visible = ref(true);
const description = ref("");
const steps = ref("");
const includeLogs = ref(true);
const images = ref<PreparedFeedbackImage[]>([]);
const processingImages = ref(false);
const draggingImages = ref(false);
const sending = ref(false);
const sent = ref(false);
const failure = ref("");
const face = useTemplateRef<HTMLElement>("face");
const formRef = useTemplateRef<HTMLFormElement>("formRef");
const imageInput = useTemplateRef<HTMLInputElement>("imageInput");
const workspaceStore = useWorkspaceStore();
let dragDepth = 0;
let shellDropPaths: string[] = [];
let shellDragging = false;
let stopShellFileDrop: (() => void) | undefined;
let mounted = false;
let unmounted = false;
let pendingImageOps = 0;
let imageAppendQueue: Promise<void> = Promise.resolve();
let activeMotion: ReturnType<typeof foldIntoCard> = null;
const feedbackImageMimeTypes: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  webp: "image/webp",
  gif: "image/gif",
};
const maxLocalFeedbackImageBytes = 30 * 1024 * 1024;

const previewUrls = computed(() => images.value.map(item => item.previewUrl));
const build = () => buildFeedbackReport({
  description: description.value,
  steps: steps.value,
  includeLogs: includeLogs.value,
  error: props.error,
  images: images.value,
  backendLogs: backendFeedbackLogs.value,
});
// 打开时取一次后端最近的 error / warn，随「附带日志」一起提交。
void loadBackendFeedbackLogs();
// 展开预览时取一份快照，提交时发送的就是这份；之后新产生的日志不会悄悄混进去。表单改动时快照跟着刷新。
const preview = shallowRef<FeedbackReport>();

function togglePreview(event: Event) {
  preview.value = (event.target as HTMLDetailsElement).open ? build() : undefined;
}

watch([description, steps, includeLogs, images, backendFeedbackLogs, () => props.error], () => {
  if (preview.value) preview.value = build();
}, { deep: true });

watch(visible, next => {
  if (!mounted || unmounted) return;
  markFeedbackDialogVisible(props.sessionId, next);
}, { flush: "sync" });

function revokeAllImages() {
  for (const item of images.value) {
    URL.revokeObjectURL(item.previewUrl);
  }
  images.value = [];
}

function removeImage(index: number) {
  const removed = images.value[index];
  if (!removed) return;
  URL.revokeObjectURL(removed.previewUrl);
  images.value = images.value.filter((_, idx) => idx !== index);
}

function appendImageBlobs(blobs: readonly Blob[]): Promise<boolean> {
  if (!blobs.length || sending.value || unmounted) return Promise.resolve(false);
  pendingImageOps += 1;
  processingImages.value = true;
  const task = imageAppendQueue.then(async () => {
    if (unmounted || sending.value || !visible.value) return false;
    const remaining = maxFeedbackImages - images.value.length;
    if (remaining <= 0) {
      toast.warning(`最多可添加 ${maxFeedbackImages} 张图片`);
      return false;
    }
    const selected = blobs.slice(0, remaining);
    if (blobs.length > remaining) {
      toast.warning(`最多可添加 ${maxFeedbackImages} 张图片，已取前 ${remaining} 张`);
    }
    let added = 0;
    for (const blob of selected) {
      if (unmounted || sending.value || !visible.value || images.value.length >= maxFeedbackImages) break;
      try {
        const prepared = await prepareFeedbackImage(blob);
        if (unmounted || sending.value || !visible.value || images.value.length >= maxFeedbackImages) {
          URL.revokeObjectURL(prepared.previewUrl);
          break;
        }
        images.value = [...images.value, prepared];
        added += 1;
      } catch (err) {
        if (!unmounted) toast.error(err instanceof Error ? err.message : "读取图片失败");
      }
    }
    return added > 0;
  });
  imageAppendQueue = task.then(() => {}, () => {});
  return task.finally(() => {
    pendingImageOps = Math.max(0, pendingImageOps - 1);
    if (pendingImageOps === 0) processingImages.value = false;
  });
}

function onSelectImageFiles(event: Event) {
  const input = event.target as HTMLInputElement;
  const files = Array.from(input.files ?? []).filter(file => file.type.startsWith("image/"));
  input.value = "";
  if (files.length) void appendImageBlobs(files);
}

function extractClipboardImages(data: DataTransfer | null): File[] {
  if (!data) return [];
  const collected: File[] = [];
  for (const item of Array.from(data.items ?? [])) {
    if (item.kind === "file" && item.type.startsWith("image/")) {
      const file = item.getAsFile();
      if (file) collected.push(file);
    }
  }
  if (!collected.length) {
    for (const file of Array.from(data.files ?? [])) {
      if (file.type.startsWith("image/")) collected.push(file);
    }
  }
  return collected;
}

async function readNativeClipboardImages(): Promise<Blob[]> {
  try {
    const files = (await readClipboardFiles()).filter(file => file.type.startsWith("image/"));
    if (files.length) return files;
  } catch {
    // 继续尝试读取剪贴板位图
  }
  const imageBlob = await readClipboardImage();
  return imageBlob ? [imageBlob] : [];
}

async function pasteFromClipboard() {
  if (sending.value || processingImages.value) return;
  try {
    const blobs = await readNativeClipboardImages();
    if (!blobs.length) {
      toast.info("剪贴板里没有图片");
      return;
    }
    await appendImageBlobs(blobs);
  } catch (err) {
    toast.error(err instanceof Error ? err.message : "读取剪贴板图片失败，请直接使用快捷键粘贴");
  }
}

function onWindowPaste(event: ClipboardEvent) {
  if (!visible.value || sending.value) return;
  const directFiles = extractClipboardImages(event.clipboardData);
  if (directFiles.length) {
    event.preventDefault();
    event.stopPropagation();
    void appendImageBlobs(directFiles);
    return;
  }
  const plainText = event.clipboardData?.getData("text/plain") ?? "";
  if (!plainText) {
    void readNativeClipboardImages()
      .then(blobs => { if (blobs.length) void appendImageBlobs(blobs); })
      .catch(() => {});
  }
}

function hasDraggedFiles(event: DragEvent): boolean {
  return Boolean(event.dataTransfer?.types.includes("Files"));
}

function onDragEnter(event: DragEvent) {
  if (!hasDraggedFiles(event) || sending.value) return;
  dragDepth += 1;
  draggingImages.value = true;
}

function onDragOver(event: DragEvent) {
  if (!hasDraggedFiles(event) || sending.value) return;
  if (event.dataTransfer) event.dataTransfer.dropEffect = "copy";
  draggingImages.value = true;
}

function onDragLeave() {
  dragDepth = Math.max(0, dragDepth - 1);
  if (dragDepth === 0 && !shellDragging) draggingImages.value = false;
}

function onDropImages(event: DragEvent) {
  dragDepth = 0;
  shellDragging = false;
  draggingImages.value = false;
  if (sending.value) return;
  const files = Array.from(event.dataTransfer?.files ?? []).filter(file => file.type.startsWith("image/"));
  if (files.length) void appendImageBlobs(files);
}

function hitFeedbackForm(event: ShellFileDropEvent): boolean {
  const form = formRef.value;
  if (!form || !visible.value || sending.value || unmounted) return false;
  const host = form.closest<HTMLElement>(".modalDialogPanel") ?? form;
  const ratio = window.devicePixelRatio || 1;
  const hit = document.elementFromPoint(event.x / ratio, event.y / ratio);
  return Boolean(hit && host.contains(hit));
}

async function resolveDropDirectory(): Promise<string | undefined> {
  if (botDirectory.value) return botDirectory.value;
  if (!isStandaloneApp) {
    try {
      const state = await botRequest<{ directory: string }>("get", clientApi.botState.path);
      if (state.directory) {
        botDirectory.value = state.directory;
        return state.directory;
      }
    } catch {
      // 兜底使用当前工作区目录
    }
  }
  return workspaceStore.project?.directory;
}

async function importShellDroppedImages(paths: string[]) {
  const candidates = paths.flatMap(source => {
    const name = source.split(/[\\/]/).filter(Boolean).pop() ?? source;
    const ext = name.includes(".") ? name.split(".").pop()!.toLowerCase() : "";
    const mimeType = feedbackImageMimeTypes[ext];
    return mimeType ? [{ source, name, ext, mimeType }] : [];
  });
  if (!candidates.length) {
    toast.warning("仅支持拖入 PNG、JPEG、WebP 或 GIF 图片");
    return;
  }
  const remaining = maxFeedbackImages - images.value.length;
  if (remaining <= 0) {
    toast.warning(`最多可添加 ${maxFeedbackImages} 张图片`);
    return;
  }
  const selected = candidates.slice(0, remaining);
  if (candidates.length > remaining) {
    toast.warning(`最多可添加 ${maxFeedbackImages} 张图片，已取前 ${remaining} 张`);
  }
  const dir = await resolveDropDirectory();
  if (unmounted || sending.value || !visible.value) return;
  if (!dir) {
    toast.warning("当前工作区未就绪，请点击「添加图片」选择文件");
    return;
  }
  const filesApi = useWorkspaceFiles(dir);
  const loaded: File[] = [];
  for (const item of selected) {
    if (unmounted || sending.value || !visible.value) break;
    const tempDir = `codaDropTmp-${crypto.randomUUID()}`;
    let created = false;
    try {
      await filesApi.mkdir(tempDir);
      created = true;
      const copied = await filesApi.importLocal(item.source, `${tempDir}/${crypto.randomUUID()}.${item.ext}`);
      if (!copied.size || copied.size > maxLocalFeedbackImageBytes) {
        toast.warning(`${item.name} 不能为空且不能超过 30 MB`);
        continue;
      }
      const bytes = await filesApi.read(copied.path);
      if (unmounted || sending.value || !visible.value) break;
      loaded.push(new File([bytes], item.name, { type: item.mimeType }));
    } catch (err) {
      if (!unmounted) toast.error(err instanceof Error ? err.message : `读取 ${item.name} 失败`);
    } finally {
      if (created) await filesApi.remove(tempDir, true).catch(() => {});
    }
  }
  if (loaded.length && !unmounted && !sending.value && visible.value) {
    await appendImageBlobs(loaded);
  }
}

function handleShellFileDrop(event: ShellFileDropEvent) {
  if (event.phase === "enter") shellDropPaths = event.paths;
  if (event.phase === "leave") {
    shellDropPaths = [];
    shellDragging = false;
    if (dragDepth === 0) draggingImages.value = false;
    return;
  }
  const inside = hitFeedbackForm(event);
  if (event.phase === "enter" || event.phase === "over") {
    shellDragging = inside;
    if (inside) draggingImages.value = true;
    else if (dragDepth === 0) draggingImages.value = false;
    return;
  }
  const paths = event.paths.length ? event.paths : shellDropPaths;
  shellDropPaths = [];
  shellDragging = false;
  if (dragDepth === 0) draggingImages.value = false;
  if (!inside || !paths.length) return;
  void importShellDroppedImages(paths);
}

function handleDialogClosed() {
  markFeedbackDialogVisible(props.sessionId, false);
  revokeAllImages();
  closeFeedback(props.sessionId);
}

onMounted(() => {
  mounted = true;
  markFeedbackDialogVisible(props.sessionId, visible.value);
  window.addEventListener("paste", onWindowPaste, true);
  if (isLinuxWindow) {
    stopShellFileDrop = onFileDrop(handleShellFileDrop);
  }
});

onBeforeUnmount(() => {
  unmounted = true;
  stopShellFileDrop?.();
  stopShellFileDrop = undefined;
  activeMotion?.restore();
  activeMotion = null;
  window.removeEventListener("paste", onWindowPaste, true);
  revokeAllImages();
  markFeedbackDialogVisible(props.sessionId, false);
  closeFeedback(props.sessionId);
});

async function jumpToIssue(url: string) {
  const status = await openFeedbackIssueUrl(url);
  if (status === "copied") toast.info("已复制 GitHub Issue 链接，请在浏览器中粘贴打开");
  else if (status === "blocked") toast.info(`请在浏览器中打开：${url}`);
}

async function submit() {
  if (sending.value || processingImages.value || !description.value.trim()) return;
  sending.value = true;
  failure.value = "";
  const report = preview.value ?? build();
  const motion = foldIntoCard(face.value?.closest<HTMLElement>(".modalDialogPanel"), face.value);
  activeMotion = motion;
  try {
    const [result] = await Promise.allSettled([submitFeedback(report), motion?.folded]);
    if (unmounted) return;
    if (result.status === "rejected") {
      try {
        await motion?.unfold();
      } catch {
        motion?.restore();
      }
      if (activeMotion === motion) activeMotion = null;
      if (!unmounted) {
        failure.value = result.reason instanceof Error ? result.reason.message : "反馈没有发出，请稍后重试";
      }
      return;
    }
    const { issueNumber, issueUrl } = result.value;
    sent.value = true;
    try {
      await motion?.slideOut();
    } catch {
      motion?.restore();
    }
    if (!unmounted) visible.value = false;
    if (issueUrl) {
      let handle: ToastHandle | undefined;
      const suffix = issueNumber ? ` #${issueNumber}` : "";
      handle = toast.success({
        title: `反馈已同步至 GitHub Issue${suffix}`,
        message: `点击查看：${issueUrl}`,
        duration: 12_000,
        showClose: true,
        onClick: () => {
          handle?.close();
          void jumpToIssue(issueUrl);
        },
      });
    } else {
      toast.success("反馈已收到");
    }
  } finally {
    sending.value = false;
  }
}
</script>

<style scoped lang="scss">
.isDraggingImages {
  border-radius: var(--uiRadiusMd);
  outline: 2px dashed var(--uiBrand);
  outline-offset: 6px;
}

.attachedError {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  margin: 0 0 var(--uiSpace16);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  > svg { flex-shrink: 0; color: var(--uiDangerIcon); }
  > span { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
}

.feedbackImageRow {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;

  .feedbackImageItem {
    position: relative;
    width: 64px;
    height: 64px;
    border-radius: var(--uiRadiusSm);
    overflow: hidden;
    background: var(--uiFillSubtle);

    .feedbackImageThumb {
      display: block;
      width: 100%;
      height: 100%;
      cursor: zoom-in;
    }

    .removeImageBtn {
      position: absolute;
      top: 4px;
      right: 4px;
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 18px;
      height: 18px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiScrimStrong);
      color: var(--uiBgFixedWhite);
      cursor: pointer;
      transition: transform var(--uiDurationInstant) var(--uiEaseStandard);

      &:hover:not(:disabled),
      &:focus-visible {
        outline: none;
        transform: scale(1.08);
      }
    }
  }

  .imageActionBtn {
    display: inline-flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 4px;
    min-width: 76px;
    height: 64px;
    padding: 0 var(--uiSpace12);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);
    font: inherit;
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(:disabled),
    &:focus-visible {
      outline: none;
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
    }

    &:disabled {
      opacity: 0.45;
      cursor: not-allowed;
    }
  }
}

.preview {
  margin-top: var(--uiSpace8);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  summary {
    width: fit-content;
    border-radius: var(--uiRadiusSm);
    cursor: pointer;

    &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  }

  pre {
    max-height: 200px;
    margin: var(--uiSpace8) 0 0;
    padding: var(--uiSpace12);
    overflow: auto;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontLabel);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }
}

.privacyNote {
  margin: var(--uiSpace12) 0 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.inlineAlert { margin-top: var(--uiSpace12); }

// 卡面盖住整个弹窗（定位到 .modalDialogPanel），平时透明且不响应指针，由 sendMotion 淡入。
.sendFace {
  position: absolute;
  inset: 0;
  z-index: 2;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace24);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: none;
  opacity: 0;
  pointer-events: none;

  .faceIcon {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 112px;
    height: 112px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrandTint);
    color: var(--uiBrandFill);
  }

  .faceText {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontDisplay);
    font-weight: 600;
    line-height: var(--uiLineDisplay);
  }
}
</style>
