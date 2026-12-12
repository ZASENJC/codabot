<template>
  <nodeSkeleton
    v-bind="nodeProps"
    :running="uploading || opening"
    :topVisible="node.selected"
    topWidth="max-content"
    :fullscreenVisible="false"
    :style="{ width: `${340 * cardScale}px` }">
    <template #top>
      <el-card class="mediaToolbar" shadow="never" :bodyStyle="{ padding: '4px' }">
        <el-button
          :icon="IconExternalLink"
          :loading="opening"
          :disabled="!outputFile || uploading || missingFile"
          text
          title="在文件面板或默认应用中打开"
          aria-label="打开文件"
          @click.stop="openDocument">打开</el-button>
        <el-button
          :icon="IconTransfer"
          :loading="uploading"
          :disabled="opening || downloading"
          text
          title="替换文件"
          aria-label="替换文件"
          @click.stop="fileInput?.click()">替换文件</el-button>
        <el-button
          :icon="IconDownload"
          :loading="downloading"
          :disabled="!outputFile || uploading || missingFile"
          :aria-busy="downloading"
          text
          :title="downloading ? '正在保存…' : '下载'"
          aria-label="下载"
          @click.stop="downloadFile" />
      </el-card>
    </template>
    <div class="fileContent nopan">
      <div
        v-if="outputFile"
        class="fileCard"
        :class="{ missing: missingFile }"
        role="button"
        tabindex="0"
        :title="missingFile ? `${displayName}（本地文件不存在）` : `${displayName}（双击打开）`"
        :aria-label="missingFile ? `${displayName}，本地文件不存在` : `${displayName}，双击或按回车打开`"
        @dblclick.stop="openDocument"
        @keydown.enter.stop.prevent="openDocument">
        <div class="formatIconWrap" :class="{ hasThumb: Boolean(pdfThumbUrl) }" :data-tone="formatInfo.tone" aria-hidden="true">
          <img v-if="pdfThumbUrl" :src="pdfThumbUrl" class="pdfThumbImg" alt="" />
          <component :is="formatInfo.icon" v-else :size="28" :stroke="1.6" />
        </div>
        <div class="fileInfo">
          <div class="fileNameRow">
            <span class="fileName">{{ displayName }}</span>
            <span class="formatBadge" :data-tone="formatInfo.tone">{{ formatInfo.badge }}</span>
          </div>
          <div v-if="missingFile" class="missingNotice">文件不存在，请重新选择或替换</div>
          <div v-else class="fileMeta">
            <span>{{ formatInfo.kindLabel }}</span>
            <span v-if="formattedSize" class="metaDot" aria-hidden="true">·</span>
            <span v-if="formattedSize">{{ formattedSize }}</span>
            <span v-if="formattedModifiedAt" class="metaDot" aria-hidden="true">·</span>
            <span v-if="formattedModifiedAt">{{ formattedModifiedAt }}</span>
          </div>
        </div>
      </div>
      <input
        ref="fileInput"
        class="fileInput"
        type="file"
        :accept="documentAccept"
        aria-label="选择文档文件"
        :disabled="uploading || opening"
        @change="uploadFile" />
      <el-button
        v-if="!outputFile"
        class="uploadButton"
        text
        :loading="uploading"
        title="上传文档（Word、Excel、PDF、PPT、ODF、RTF、EPUB、CSV）"
        aria-label="上传文档"
        @dblclick.stop
        @click="fileInput?.click()">
        <span v-if="!uploading" class="uploadPlaceholder">
          <icon-upload :size="36" stroke="1.5" aria-hidden="true" />
          <span class="uploadHint">选择或拖入 Word / Excel / PDF / PPT 等文档</span>
        </span>
      </el-button>
    </div>
  </nodeSkeleton>
</template>

<script setup lang="ts">
import { computed, inject, onScopeDispose, ref, watch, type Component } from "vue";
import {
  IconBook,
  IconDownload,
  IconExternalLink,
  IconFile,
  IconFileDescription,
  IconFileSpreadsheet,
  IconFileTypeCsv,
  IconFileTypeDoc,
  IconFileTypeDocx,
  IconFileTypePdf,
  IconFileTypePpt,
  IconFileTypeXls,
  IconPresentation,
  IconTransfer,
  IconUpload,
} from "@tabler/icons-vue";
import { ElButton, ElCard, ElMessage } from "element-plus";
import { documentAccept, getDocumentExtension, getDocumentMimeType } from "@coda/contracts/documentFormats";
import { nodeSkeleton, nodeTools, useNode, z, type NodeHandle } from "@coda/nodes-scaffold/runtime";

type FileTone = "pdf" | "word" | "excel" | "ppt" | "epub" | "neutral";
type FormatInfo = { icon: Component; badge: string; kindLabel: string; tone: FileTone };
type FileNodeData = { fileName?: string; fileSize?: number; fileModifiedAt?: number };

const maxFileBytes = 100 * 1024 * 1024;

defineOptions({
  inheritAttrs: false,
  icon: IconFileDescription,
  handles: [{ id: "out", type: "source", dataType: "FILE", label: "文件输出" }] satisfies NodeHandle[],
});

const { node, nodeProps, outputs, nodeEvent, files, cardScale, previewReady } = useNode({
  label: "文件",
});
const openWorkspaceFile = inject<((path: string) => Promise<void>) | undefined>("openWorkspaceFile", undefined);
const workspaceDirectory = inject<(() => string | undefined) | undefined>("workspaceDirectory", undefined);

const fileInput = ref<HTMLInputElement>();
const uploading = ref(false);
const opening = ref(false);
const downloading = ref(false);
const liveSize = ref<number>();
const liveModifiedAt = ref<number>();
const missingFile = ref(false);
const pdfThumbUrl = ref("");
const pendingRevokeTimers = new Map<number, string>();

const nodeData = computed(() => node.data as typeof node.data & FileNodeData);
const outputFile = computed(() => (outputs.value.out?.dataType === "FILE" ? outputs.value.out.value : undefined));
const displayName = computed(() => {
  const stored = nodeData.value.fileName?.trim();
  if (stored) return stored;
  return outputFile.value?.url.split(/[\\/]/).filter(Boolean).at(-1) || "未命名文件";
});
const fileExtension = computed(() => {
  const docExt = getDocumentExtension(displayName.value, outputFile.value?.mimeType);
  if (docExt) return docExt;
  return displayName.value.match(/\.([^.]+)$/)?.[1]?.toLowerCase()
    ?? outputFile.value?.url.match(/\.([^.]+)$/)?.[1]?.toLowerCase()
    ?? "";
});
const formatInfo = computed<FormatInfo>(() => resolveFormatInfo(fileExtension.value));
const resolvedSize = computed(() => liveSize.value ?? nodeData.value.fileSize);
const resolvedModifiedAt = computed(() => liveModifiedAt.value ?? nodeData.value.fileModifiedAt);
const formattedSize = computed(() => formatFileSize(resolvedSize.value));
const formattedModifiedAt = computed(() => formatModifiedTime(resolvedModifiedAt.value));

watch([() => outputFile.value?.url, previewReady], async ([url, ready], _previous, onCleanup) => {
  liveSize.value = undefined;
  liveModifiedAt.value = undefined;
  missingFile.value = false;
  if (!url || !ready) return;
  const workspaceFiles = files.getWorkspaceFiles();
  if (!workspaceFiles.stat) return;
  const controller = new AbortController();
  onCleanup(() => controller.abort());
  try {
    const info = await workspaceFiles.stat(url, controller.signal);
    if (controller.signal.aborted) return;
    liveSize.value = info.size;
    liveModifiedAt.value = info.modifiedAt;
    if (nodeData.value.fileSize !== info.size) nodeData.value.fileSize = info.size;
    if (info.modifiedAt !== undefined && nodeData.value.fileModifiedAt !== info.modifiedAt) {
      nodeData.value.fileModifiedAt = info.modifiedAt;
    }
  } catch (error) {
    if (controller.signal.aborted) return;
    const status = (error as { response?: { status?: number } })?.response?.status;
    if (status === 404) missingFile.value = true;
  }
}, { immediate: true });

const thumbPreviewExts = new Set(["pdf", "pptx", "pptm", "ppsx", "ppsm", "potx", "ppt", "pps", "pot", "odp"]);

watch(
  [() => outputFile.value?.url, fileExtension, previewReady, missingFile],
  async ([url, ext, ready, missing], _previous, onCleanup) => {
    if (pdfThumbUrl.value) {
      URL.revokeObjectURL(pdfThumbUrl.value);
      pdfThumbUrl.value = "";
    }
    if (!url || !ready || missing || !thumbPreviewExts.has(ext)) return;
    const directory = workspaceDirectory?.();
    if (!directory) return;

    const controller = new AbortController();
    let sessionId = "";
    let cancelled = false;
    onCleanup(() => {
      cancelled = true;
      controller.abort();
      if (pdfThumbUrl.value) {
        URL.revokeObjectURL(pdfThumbUrl.value);
        pdfThumbUrl.value = "";
      }
    });

    try {
      const openResp = await fetch("/api/docs/open", {
        method: "POST",
        headers: { "content-type": "application/json", "x-coda-workspace": "1" },
        body: JSON.stringify({
          source: { kind: "workspaceFile", directory, path: url },
          preview: true,
        }),
        signal: controller.signal,
      });
      if (!openResp.ok) return;
      const openJson = (await openResp.json()) as { data?: { sessionId?: string } };
      sessionId = openJson.data?.sessionId ?? "";
      if (!sessionId || cancelled) return;

      const params = new URLSearchParams({
        sessionId,
        page: "1",
        zoom: "0.5",
        dpr: "1",
        tileX: "0",
        tileY: "0",
        preview: "1",
        format: "jpeg",
      });
      const tileResp = await fetch(`/api/docs/tile?${params.toString()}`, {
        headers: { "x-coda-workspace": "1" },
        signal: controller.signal,
      });
      if (!tileResp.ok || cancelled) return;
      const blob = await tileResp.blob();
      if (cancelled || blob.size === 0) return;
      pdfThumbUrl.value = URL.createObjectURL(blob);
    } catch {
      // 加密 PDF / 异常 PPT 或非原生环境静默回退到对应格式图标
    } finally {
      if (sessionId) {
        void fetch("/api/docs/close", {
          method: "POST",
          headers: { "content-type": "application/json", "x-coda-workspace": "1" },
          body: JSON.stringify({ sessionId, preview: true, force: true }),
        }).catch(() => {});
      }
    }
  },
  { immediate: true },
);

onScopeDispose(() => {
  if (pdfThumbUrl.value) {
    URL.revokeObjectURL(pdfThumbUrl.value);
    pdfThumbUrl.value = "";
  }
  for (const [timer, url] of pendingRevokeTimers) {
    window.clearTimeout(timer);
    URL.revokeObjectURL(url);
  }
  pendingRevokeTimers.clear();
});

nodeEvent.on("save", () => {
  if (uploading.value) throw new Error("文件上传中，请完成后再切换或刷新节点");
});

nodeEvent.on("delete", async () => {
  if (uploading.value) throw new Error("文件上传中，请稍后删除节点");
  uploading.value = true;
  try {
    await files.removeNodeFiles();
  } finally {
    uploading.value = false;
  }
});

nodeTools.register({
  name: "setFile",
  description: "选择工作区内已有的文档文件作为此节点的 FILE 输出，path 使用工作区相对路径",
  parameters: z.strictObject({
    path: z.string().min(1).max(4096),
    mimeType: z.string().regex(/^[^/\s]+\/[^/\s]+$/).optional(),
    fileName: z.string().min(1).max(255).optional(),
  }),
  async execute({ path, mimeType, fileName }, { signal }) {
    signal?.throwIfAborted();
    if (uploading.value || opening.value || downloading.value) throw new Error("文件处理中，请稍后重试");
    // 仅允许绑定 documentFormats.ts 列出的受支持文档扩展名，防止经伪造 mimeType 绑定非文档文件。
    const resolvedMime = getDocumentMimeType(path);
    if (!resolvedMime) throw new Error("暂不支持此文档格式，请提供受支持的文档路径");
    if (mimeType && mimeType.split(";")[0]?.trim().toLowerCase() !== resolvedMime) {
      const aliasMime = getDocumentMimeType("", mimeType);
      if (aliasMime !== resolvedMime) throw new Error("提供的 mimeType 与文档扩展名不匹配");
    }
    uploading.value = true;
    try {
      const workspaceFiles = files.getWorkspaceFiles();
      let size: number;
      let modifiedAt: number | undefined;
      if (workspaceFiles.stat) {
        const info = await workspaceFiles.stat(path, signal);
        size = info.size;
        modifiedAt = info.modifiedAt;
      } else {
        const content = await workspaceFiles.read(path);
        size = content.byteLength;
      }
      signal?.throwIfAborted();
      if (!size || size > maxFileBytes) throw new Error("文档文件不能为空且不能超过 100 MB");
      const name = fileName?.trim() || path.split(/[\\/]/).filter(Boolean).at(-1) || path;
      outputs.value.out = { dataType: "FILE", value: { url: path, mimeType: resolvedMime } };
      nodeData.value.fileName = name;
      nodeData.value.fileSize = size;
      nodeData.value.fileModifiedAt = modifiedAt;
      if (!node.data.label || node.data.label === "文件") node.data.label = name;
      return outputs.value.out;
    } finally {
      uploading.value = false;
    }
  },
});

async function uploadFile(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file || uploading.value || opening.value || downloading.value) return;
  const mimeType = getDocumentMimeType(file.name, file.type);
  if (!mimeType) return void ElMessage.error("请选择受支持的文档文件（Word、Excel、PDF、PPT、ODF、RTF、EPUB 或 CSV）");
  if (!file.size || file.size > maxFileBytes) return void ElMessage.error("文档文件不能为空且不能超过 100 MB");
  uploading.value = true;
  try {
    const url = await files.uploadFile(file);
    // ACT: 复制节点可能仍引用旧文档，替换输出不删除共享文件。
    outputs.value.out = { dataType: "FILE", value: { url, mimeType } };
    nodeData.value.fileName = file.name;
    nodeData.value.fileSize = file.size;
    nodeData.value.fileModifiedAt = file.lastModified || Date.now();
    if (!node.data.label || node.data.label === "文件") node.data.label = file.name;
  } catch (error) {
    showError(error, "文件上传失败");
  } finally {
    uploading.value = false;
  }
}

async function openDocument() {
  const current = outputFile.value;
  if (!current || opening.value || uploading.value) return;
  if (missingFile.value) return void ElMessage.error("本地文件不存在，请先替换文件");
  opening.value = true;
  try {
    if (openWorkspaceFile) {
      await openWorkspaceFile(current.url);
      return;
    }
    const openFile = files.getWorkspaceFiles().openFile;
    if (!openFile) throw new Error("当前环境暂不支持打开文件");
    await openFile(current.url);
  } catch (error) {
    if (error instanceof Error && error.message === "已取消选择打开方式") return;
    showError(error, "文件打开失败");
  } finally {
    opening.value = false;
  }
}

async function downloadFile() {
  const current = outputFile.value;
  if (!current || downloading.value || uploading.value || missingFile.value) return;
  downloading.value = true;
  let handledByHost = false;
  try {
    const content = await files.getWorkspaceFiles().read(current.url);
    const url = URL.createObjectURL(new Blob([content], { type: current.mimeType }));
    const link = document.createElement("a");
    link.href = url;
    link.download = displayName.value;
    link.addEventListener("downloadstate", (event: Event) => {
      const busy = Boolean((event as CustomEvent<boolean>).detail);
      handledByHost = true;
      downloading.value = busy;
      if (!busy) URL.revokeObjectURL(url);
    });
    document.body.append(link);
    link.click();
    link.remove();
    if (!handledByHost) {
      const timer = window.setTimeout(() => {
        pendingRevokeTimers.delete(timer);
        URL.revokeObjectURL(url);
      }, 60_000);
      pendingRevokeTimers.set(timer, url);
    }
  } catch (error) {
    showError(error, "文件下载失败");
  } finally {
    if (!handledByHost) downloading.value = false;
  }
}

function resolveFormatInfo(ext: string): FormatInfo {
  const normalized = ext.toLowerCase();
  if (normalized === "pdf") {
    return { icon: IconFileTypePdf, badge: "PDF", kindLabel: "PDF 文档", tone: "pdf" };
  }
  if (["doc", "docx", "docm", "dotx"].includes(normalized)) {
    return {
      icon: normalized === "doc" ? IconFileTypeDoc : IconFileTypeDocx,
      badge: normalized.toUpperCase(),
      kindLabel: "Word 文档",
      tone: "word",
    };
  }
  if (normalized === "odt" || normalized === "rtf") {
    return {
      icon: IconFileDescription,
      badge: normalized.toUpperCase(),
      kindLabel: normalized === "odt" ? "OpenDocument 文档" : "RTF 文档",
      tone: "word",
    };
  }
  if (normalized === "csv") {
    return { icon: IconFileTypeCsv, badge: "CSV", kindLabel: "CSV 表格", tone: "excel" };
  }
  if (["xls", "xlsx", "xlsm", "xlsb", "xltx", "ods"].includes(normalized)) {
    return {
      icon: normalized === "xls" ? IconFileTypeXls : IconFileSpreadsheet,
      badge: normalized.toUpperCase(),
      kindLabel: normalized === "ods" ? "OpenDocument 表格" : "Excel 表格",
      tone: "excel",
    };
  }
  if (["ppt", "pps", "pot", "pptx", "pptm", "ppsx", "ppsm", "potx", "odp"].includes(normalized)) {
    return {
      icon: normalized === "odp" ? IconPresentation : IconFileTypePpt,
      badge: normalized.toUpperCase(),
      kindLabel: normalized === "odp" ? "OpenDocument 演示" : "PowerPoint 演示",
      tone: "ppt",
    };
  }
  if (normalized === "epub") {
    return { icon: IconBook, badge: "EPUB", kindLabel: "EPUB 电子书", tone: "epub" };
  }
  return {
    icon: IconFile,
    badge: (normalized || "FILE").toUpperCase().slice(0, 6),
    kindLabel: "文档文件",
    tone: "neutral",
  };
}

function formatFileSize(bytes?: number) {
  if (bytes === undefined || !Number.isFinite(bytes) || bytes < 0) return "";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB"];
  let value = bytes / 1024;
  let index = 0;
  while (value >= 1024 && index < units.length - 1) {
    value /= 1024;
    index++;
  }
  return `${value >= 100 ? value.toFixed(0) : value.toFixed(1)} ${units[index]}`;
}

function formatModifiedTime(timestamp?: number) {
  if (timestamp === undefined || !Number.isFinite(timestamp) || timestamp <= 0) return "";
  const date = new Date(timestamp);
  if (Number.isNaN(date.getTime())) return "";
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}/${pad(date.getMonth() + 1)}/${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

function showError(error: unknown, fallback: string) {
  const message = (error as { response?: { data?: { message?: string } } })?.response?.data?.message;
  ElMessage.error(message || (error instanceof Error ? error.message : fallback));
}
</script>

<style scoped lang="scss">
.fileContent {
  position: relative;
  flex: 1;
  min-height: calc(108px * var(--nodeCardScale, 1));
  display: flex;
  align-items: center;

  .fileCard {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 14px 12px;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    cursor: pointer;
    transition: background-color 0.15s ease;

    &:hover,
    &:focus-visible {
      background: var(--uiFillDefault);
      outline: none;
    }

    &.missing {
      background: var(--uiDangerTint);
    }

    .formatIconWrap {
      flex-shrink: 0;
      width: 48px;
      height: 48px;
      border-radius: var(--uiRadiusSm);
      display: flex;
      align-items: center;
      justify-content: center;
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      overflow: hidden;

      &.hasThumb {
        background: var(--uiBgElevated);
        border: 1px solid var(--uiBorderSubtle);
      }

      .pdfThumbImg {
        width: 100%;
        height: 100%;
        object-fit: cover;
        object-position: top center;
        display: block;
      }

      &[data-tone="pdf"] {
        background: var(--uiDangerTint);
        color: var(--uiDangerIcon);
      }

      &[data-tone="word"] {
        background: var(--uiBrandTint);
        color: var(--uiBrand);
      }

      &[data-tone="excel"] {
        background: var(--uiSuccessTint);
        color: var(--uiSuccessIcon);
      }

      &[data-tone="ppt"] {
        background: var(--uiWarningTint);
        color: var(--uiWarningIcon);
      }

      &[data-tone="epub"] {
        background: var(--uiInfoTint);
        color: var(--uiInfoIcon);
      }
    }

    .fileInfo {
      min-width: 0;
      flex: 1;
      display: flex;
      flex-direction: column;
      gap: 6px;

      .fileNameRow {
        display: flex;
        align-items: center;
        gap: 6px;
        min-width: 0;

        .fileName {
          flex: 1;
          min-width: 0;
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
          font-size: 13px;
          font-weight: 500;
          color: var(--uiTextPrimary);
        }

        .formatBadge {
          flex-shrink: 0;
          padding: 1px 6px;
          border-radius: var(--uiRadiusFull);
          font-size: 10px;
          font-weight: 600;
          letter-spacing: 0.02em;
          line-height: 16px;
          background: var(--uiFillDefault);
          color: var(--uiTextSecondary);

          &[data-tone="pdf"] {
            background: var(--uiDangerTint);
            color: var(--uiDangerText);
          }

          &[data-tone="word"] {
            background: var(--uiBrandTint);
            color: var(--uiBrandText);
          }

          &[data-tone="excel"] {
            background: var(--uiSuccessTint);
            color: var(--uiSuccessText);
          }

          &[data-tone="ppt"] {
            background: var(--uiWarningTint);
            color: var(--uiWarningText);
          }

          &[data-tone="epub"] {
            background: var(--uiInfoTint);
            color: var(--uiInfoText);
          }
        }
      }

      .fileMeta {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: 4px;
        font-size: 11px;
        color: var(--uiTextTertiary);

        .metaDot {
          opacity: 0.6;
        }
      }

      .missingNotice {
        font-size: 11px;
        color: var(--uiDangerText);
      }
    }
  }

  .fileInput {
    display: none;
  }

  .uploadButton {
    width: 100%;
    height: 100%;
    min-height: calc(108px * var(--nodeCardScale, 1));
    padding: 12px;
    border-radius: var(--uiRadiusSm);
    color: var(--uiTextTertiary);

    &:hover {
      color: var(--uiBrandText);
    }

    .uploadPlaceholder {
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: 8px;

      .uploadHint {
        font-size: 12px;
        line-height: 1.4;
        white-space: normal;
        text-align: center;
      }
    }
  }
}
</style>
