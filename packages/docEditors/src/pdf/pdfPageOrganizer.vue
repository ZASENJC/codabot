<template>
  <div ref="organizerRef" class="pdfOrganizer">
    <div class="organizerTabs" role="tablist">
      <button
        type="button"
        class="tabBtn"
        role="tab"
        :aria-selected="activeTab === 'pages'"
        :class="{ active: activeTab === 'pages' }"
        @click="activeTab = 'pages'"
      >
        页面 ({{ pages.length }})
      </button>
      <button
        type="button"
        class="tabBtn"
        role="tab"
        :aria-selected="activeTab === 'outline'"
        :class="{ active: activeTab === 'outline' }"
        @click="activeTab = 'outline'"
      >
        大纲
      </button>
      <button
        type="button"
        class="tabBtn"
        role="tab"
        :aria-selected="activeTab === 'annotations'"
        :class="{ active: activeTab === 'annotations' }"
        @click="activeTab = 'annotations'"
      >
        批注
      </button>
      <button
        type="button"
        class="tabBtn"
        role="tab"
        :aria-selected="activeTab === 'meta'"
        :class="{ active: activeTab === 'meta' }"
        @click="activeTab = 'meta'"
      >
        属性
      </button>
    </div>

    <!-- 1. 页面缩略图与组织 -->
    <div v-if="activeTab === 'pages'" class="tabBody pagesTab">
      <div v-if="!readOnly" class="pageActionsBar">
        <div class="actionRow">
          <button
            type="button"
            class="miniBtn"
            :disabled="!targetPages.length"
            title="逆时针旋转 90°"
            @click="emit('rotatePages', targetPages, -90)"
          >
            ↺ 90°
          </button>
          <button
            type="button"
            class="miniBtn"
            :disabled="!targetPages.length"
            title="顺时针旋转 90°"
            @click="emit('rotatePages', targetPages, 90)"
          >
            ↻ 90°
          </button>
          <button
            type="button"
            class="miniBtn danger"
            :disabled="!canDeleteSelected"
            title="删除选中页（至少保留 1 页）"
            @click="onDeleteSelected"
          >
            删除
          </button>
        </div>

        <label class="deleteModeRow">
          <input v-model="fastDeleteMode" type="checkbox" />
          <span>快速增量删除</span>
        </label>
        <p v-if="fastDeleteMode" class="fastDeleteWarn" role="note">
          删除的页面内容仍留在文件中；如需彻底物理移除请取消勾选（默认整份重写）。
        </p>

        <div class="actionRow">
          <button
            type="button"
            class="miniBtn"
            :disabled="!targetPages.length"
            title="将选中页面提取为独立新 PDF"
            @click="openCrossFilePanel('extract')"
          >
            提取
          </button>
          <button
            type="button"
            class="miniBtn"
            :disabled="pages.length < 2"
            title="按页码区间拆分为多份 PDF"
            @click="openCrossFilePanel('split')"
          >
            拆分
          </button>
          <button
            type="button"
            class="miniBtn"
            title="合并工作区内另一份 PDF"
            @click="openCrossFilePanel('merge')"
          >
            合并
          </button>
        </div>

        <!-- 跨文件提取 / 拆分 / 合并轻量面板 -->
        <div v-if="crossFileMode" class="crossFileBox" @keydown.stop>
          <div class="crossHeader">
            <span>{{ crossFileTitle }}</span>
            <button type="button" class="closeMini" @click="crossFileMode = null">×</button>
          </div>
          <template v-if="crossFileMode === 'extract'">
            <div class="crossHint">将提取页码：{{ targetPages.join(", ") }}</div>
            <input
              v-model="extractTargetPath"
              type="text"
              class="crossInput"
              placeholder="工作区目标路径（留空则直接下载）"
            />
            <button type="button" class="miniBtn primary" @click="submitExtract">执行提取</button>
          </template>
          <template v-else-if="crossFileMode === 'split'">
            <div class="crossHint">按分号分隔多组页码，如：1-2; 3-5</div>
            <input
              v-model="splitRangesInput"
              type="text"
              class="crossInput"
              placeholder="1-2; 3-4"
            />
            <input
              v-model="splitPrefixPath"
              type="text"
              class="crossInput"
              placeholder="输出路径前缀（如 splits/part）"
            />
            <button type="button" class="miniBtn primary" @click="submitSplit">执行拆分</button>
          </template>
          <template v-else-if="crossFileMode === 'merge'">
            <div class="crossHint">输入要追加到当前 PDF 末尾的工作区 PDF 相对路径：</div>
            <input
              v-model="mergeSourcePath"
              type="text"
              class="crossInput"
              placeholder="例如：docs/appendix.pdf"
            />
            <input
              v-model="mergeTargetPath"
              type="text"
              class="crossInput"
              placeholder="合并后目标路径（留空则直接下载）"
            />
            <button
              type="button"
              class="miniBtn primary"
              :disabled="!mergeSourcePath.trim()"
              @click="submitMerge"
            >
              执行合并
            </button>
          </template>
        </div>
      </div>

      <div class="thumbList">
        <div
          v-for="(meta, idx) in pages"
          :key="meta.page"
          class="thumbCard"
          :class="{
            active: meta.page === currentPage,
            selected: selectedPages.includes(meta.page),
            dragOver: dragOverIndex === idx,
          }"
          :draggable="!readOnly"
          @click="emit('selectPage', meta.page)"
          @dragstart="onDragStart(idx, $event)"
          @dragover.prevent="dragOverIndex = idx"
          @dragleave="onDragLeave(idx)"
          @drop.prevent="onDrop(idx)"
          @dragend="onDragEnd"
        >
          <div class="thumbTopRow">
            <input
              v-if="!readOnly"
              type="checkbox"
              class="pageCheck"
              :checked="selectedPages.includes(meta.page)"
              :aria-label="`选择第 ${meta.page} 页`"
              @click.stop
              @change="toggleSelectPage(meta.page)"
            />
            <span class="thumbLabel">第 {{ meta.label || meta.page }} 页</span>
            <span v-if="meta.rotation" class="rotBadge">{{ meta.rotation }}°</span>
          </div>
          <div class="thumbFrame">
            <img v-if="thumbUrls[meta.page]" :src="thumbUrls[meta.page]" :alt="`第 ${meta.page} 页`" />
            <span v-else class="thumbPlaceholder">{{ meta.label || meta.page }}</span>
          </div>
        </div>
      </div>
    </div>

    <!-- 2. 书签大纲查看与编辑 -->
    <div v-else-if="activeTab === 'outline'" class="tabBody outlineTab">
      <div v-if="!readOnly" class="outlineAddRow" @keydown.stop>
        <input
          v-model="newBookmarkTitle"
          type="text"
          class="crossInput"
          :placeholder="`为第 ${currentPage} 页添加书签…`"
          @keydown="onBookmarkInputKeydown"
        />
        <button
          type="button"
          class="miniBtn primary"
          :disabled="!newBookmarkTitle.trim()"
          @click="addBookmarkForCurrentPage"
        >
          +书签
        </button>
      </div>
      <div v-if="!flatOutline.length" class="emptyHint">当前文档暂无书签大纲</div>
      <div
        v-for="(item, idx) in flatOutline"
        :key="idx"
        class="outlineItemRow"
        :class="{ active: item.page === currentPage }"
        :style="{ paddingLeft: `${8 + item.depth * 14}px` }"
      >
        <button
          type="button"
          class="outlineJumpBtn"
          :disabled="!item.page"
          @click="item.page && emit('selectPage', item.page)"
        >
          <span class="outlineTitle">{{ item.title }}</span>
          <span v-if="item.page" class="outlinePage">{{ item.page }}</span>
        </button>
        <button
          v-if="!readOnly && item.depth === 0"
          type="button"
          class="outlineDelBtn"
          title="删除此书签"
          @click="removeTopOutline(item.topIndex)"
        >
          ×
        </button>
      </div>
    </div>

    <!-- 3. 批注与表单概览 -->
    <div v-else-if="activeTab === 'annotations'" class="tabBody annotTab">
      <div class="sectionTitle">当前页批注 ({{ currentPageAnnots.length }})</div>
      <div v-if="!currentPageAnnots.length" class="emptyHint">第 {{ currentPage }} 页暂无批注</div>
      <div v-for="annot in currentPageAnnots" :key="annot.id" class="annotRow">
        <div class="annotMain">
          <span class="annotType">{{ annot.subtype }}</span>
          <span class="annotText">{{ annot.contents || "（无文字说明）" }}</span>
        </div>
        <button
          v-if="!readOnly"
          type="button"
          class="miniBtn danger"
          @click="emit('deleteAnnot', currentPage, annot.id)"
        >
          删
        </button>
      </div>

      <div class="sectionTitle">当前页表单字段 ({{ currentPageForms.length }})</div>
      <div v-if="!currentPageForms.length" class="emptyHint">第 {{ currentPage }} 页无 AcroForm 表单项</div>
      <div v-for="field in currentPageForms" :key="field.fieldId" class="formItemRow">
        <span class="formName">{{ field.name }}</span>
        <span class="formVal">{{ field.value || "（空）" }}</span>
      </div>

      <div v-if="!readOnly && currentPageForms.length" class="flattenBox">
        <button
          type="button"
          class="miniBtn danger fullWidth"
          @click="confirmFlatten = !confirmFlatten"
        >
          展平表单（固化为只读画面）
        </button>
        <div v-if="confirmFlatten" class="flattenConfirm">
          <p>展平后表单字段将变为不可编辑的静态画面，确认执行？</p>
          <div class="actionRow">
            <button type="button" class="miniBtn" @click="confirmFlatten = false">取消</button>
            <button type="button" class="miniBtn danger" @click="submitFlattenForms">确认展平</button>
          </div>
        </div>
      </div>
    </div>

    <!-- 4. 元数据与数字签名状态 -->
    <div v-else class="tabBody metaTab" @keydown.stop>
      <div v-if="signatureSummary?.hasSignatures" class="sigCard" role="status">
        <div class="sigHeader">检测到 {{ signatureSummary.signatureCount }} 处数字签名</div>
        <div class="sigDetail">
          {{ signatureSummary.warning || "保存增量编辑可能触发签名变更提示；本软件不做签名签署与加密学验签。" }}
        </div>
      </div>

      <div class="metaField">
        <label>标题</label>
        <input v-model="metaDraft.title" type="text" class="crossInput" :disabled="readOnly" />
      </div>
      <div class="metaField">
        <label>作者</label>
        <input v-model="metaDraft.author" type="text" class="crossInput" :disabled="readOnly" />
      </div>
      <div class="metaField">
        <label>主题</label>
        <input v-model="metaDraft.subject" type="text" class="crossInput" :disabled="readOnly" />
      </div>
      <div class="metaField">
        <label>关键词</label>
        <input v-model="metaDraft.keywords" type="text" class="crossInput" :disabled="readOnly" />
      </div>
      <button
        v-if="!readOnly"
        type="button"
        class="miniBtn primary fullWidth"
        @click="submitMeta"
      >
        应用元数据修改
      </button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { createImeGuard } from "../core/index";
import { useDocHost } from "../host";
import type {
  DocProps,
  PdfAnnotation,
  PdfFormField,
  PdfOutlineNode,
  PdfPageMeta,
  PdfPageOverlay,
  PdfSignatureSummary,
} from "../types";

const props = defineProps<{
  sessionId: string;
  renderRevision: string;
  readOnly: boolean;
  pages: PdfPageMeta[];
  outline: PdfOutlineNode[];
  currentPage: number;
  currentOverlay: PdfPageOverlay | null;
  docProps: DocProps;
  signatureSummary: PdfSignatureSummary | null;
}>();

const emit = defineEmits<{
  selectPage: [page: number];
  rotatePages: [pages: number[], deltaDegrees: number];
  reorderPages: [newOrder: number[]];
  deletePages: [pages: number[], mode: "rewrite" | "fast"];
  extractPages: [pages: number[], targetPath: string];
  splitPages: [ranges: number[][], targetPaths: string[]];
  mergePdf: [sourcePath: string, targetPath: string];
  updateOutline: [items: PdfOutlineNode[]];
  deleteAnnot: [page: number, annotId: string];
  flattenForms: [];
  updateMeta: [patch: { title?: string; author?: string; subject?: string; keywords?: string }];
}>();

const host = useDocHost();
const organizerRef = ref<HTMLElement | null>(null);
const imeGuard = createImeGuard();
let detachIme: (() => void) | undefined;
const activeTab = ref<"pages" | "outline" | "annotations" | "meta">("pages");
const selectedPages = ref<number[]>([]);
const fastDeleteMode = ref(false);
const dragFromIndex = ref(-1);
const dragOverIndex = ref(-1);

const crossFileMode = ref<"extract" | "split" | "merge" | null>(null);
const extractTargetPath = ref("");
const splitRangesInput = ref("");
const splitPrefixPath = ref("");
const mergeSourcePath = ref("");
const mergeTargetPath = ref("");

const newBookmarkTitle = ref("");
const confirmFlatten = ref(false);

const metaDraft = reactive({
  title: "",
  author: "",
  subject: "",
  keywords: "",
});

const thumbUrls = reactive<Record<number, string>>({});
let loadAbort: AbortController | null = null;

const targetPages = computed(() =>
  selectedPages.value.length ? [...selectedPages.value].sort((a, b) => a - b) : [props.currentPage],
);

const canDeleteSelected = computed(
  () => targetPages.value.length > 0 && targetPages.value.length < props.pages.length,
);

const crossFileTitle = computed(() => {
  if (crossFileMode.value === "extract") return "提取页面为独立 PDF";
  if (crossFileMode.value === "split") return "拆分 PDF 到工作区";
  return "合并工作区 PDF";
});

const currentPageAnnots = computed<PdfAnnotation[]>(() => props.currentOverlay?.annotations ?? []);
const currentPageForms = computed<PdfFormField[]>(() => props.currentOverlay?.formFields ?? []);

interface FlatOutlineItem {
  title: string;
  page?: number | null;
  depth: number;
  topIndex: number;
}

const flatOutline = computed<FlatOutlineItem[]>(() => {
  const out: FlatOutlineItem[] = [];
  const walk = (nodes: PdfOutlineNode[], depth: number, topIdx: number) => {
    nodes.forEach((node, idx) => {
      const effectiveTop = depth === 0 ? idx : topIdx;
      out.push({ title: node.title, page: node.page, depth: Math.min(depth, 5), topIndex: effectiveTop });
      if (node.children?.length) walk(node.children, depth + 1, effectiveTop);
    });
  };
  walk(props.outline, 0, 0);
  return out;
});

function toggleSelectPage(page: number) {
  if (selectedPages.value.includes(page)) {
    selectedPages.value = selectedPages.value.filter(p => p !== page);
  } else {
    selectedPages.value = [...selectedPages.value, page];
  }
}

function onDragStart(index: number, event: DragEvent) {
  if (props.readOnly) return;
  dragFromIndex.value = index;
  if (event.dataTransfer) {
    event.dataTransfer.effectAllowed = "move";
    event.dataTransfer.setData("text/plain", String(index));
  }
}

function onDragLeave(index: number) {
  if (dragOverIndex.value === index) dragOverIndex.value = -1;
}

function onDragEnd() {
  dragFromIndex.value = -1;
  dragOverIndex.value = -1;
}

function onDrop(targetIndex: number) {
  const from = dragFromIndex.value;
  dragFromIndex.value = -1;
  dragOverIndex.value = -1;
  if (props.readOnly || from < 0 || from === targetIndex || from >= props.pages.length) return;
  const order = props.pages.map(p => p.page);
  const [moved] = order.splice(from, 1);
  if (moved === undefined) return;
  order.splice(targetIndex, 0, moved);
  selectedPages.value = [];
  emit("reorderPages", order);
}

function onDeleteSelected() {
  if (!canDeleteSelected.value) return;
  const pagesToDelete = [...targetPages.value];
  selectedPages.value = [];
  emit("deletePages", pagesToDelete, fastDeleteMode.value ? "fast" : "rewrite");
}

function openCrossFilePanel(mode: "extract" | "split" | "merge") {
  crossFileMode.value = crossFileMode.value === mode ? null : mode;
  if (mode === "split" && !splitRangesInput.value && props.pages.length >= 2) {
    const mid = Math.ceil(props.pages.length / 2);
    splitRangesInput.value = `1-${mid}; ${mid + 1}-${props.pages.length}`;
    splitPrefixPath.value = "splitPart";
  }
}

function parsePageGroup(raw: string, total: number): number[] | null {
  const out: number[] = [];
  for (const token of raw.split(/[,，\s]+/).filter(Boolean)) {
    const m = /^(\d+)(?:-(\d+))?$/.exec(token);
    if (!m) return null;
    const s = Number(m[1]);
    const e = m[2] ? Number(m[2]) : s;
    if (s < 1 || e < s || e > total) return null;
    for (let p = s; p <= e; p++) out.push(p);
  }
  return out.length ? out : null;
}

function submitExtract() {
  emit("extractPages", targetPages.value, extractTargetPath.value.trim());
  crossFileMode.value = null;
}

function submitSplit() {
  const groups = splitRangesInput.value.split(/[;；]+/).map(s => s.trim()).filter(Boolean);
  const ranges: number[][] = [];
  for (const g of groups) {
    const parsed = parsePageGroup(g, props.pages.length);
    if (!parsed) {
      host.notify(`拆分范围格式无效：${g}（示例：1-2; 3-5）`, "warning");
      return;
    }
    ranges.push(parsed);
  }
  if (!ranges.length) {
    host.notify("请至少填写一组拆分页码范围", "warning");
    return;
  }
  const prefix = splitPrefixPath.value.trim().replace(/\.pdf$/i, "") || "splitPart";
  const targetPaths = ranges.map((_, idx) => `${prefix}_${idx + 1}.pdf`);
  emit("splitPages", ranges, targetPaths);
  crossFileMode.value = null;
}

function submitMerge() {
  if (!mergeSourcePath.value.trim()) return;
  emit("mergePdf", mergeSourcePath.value.trim(), mergeTargetPath.value.trim());
  crossFileMode.value = null;
}

function onBookmarkInputKeydown(event: KeyboardEvent) {
  if (imeGuard.isComposingEvent(event)) return;
  if (event.key === "Enter") {
    event.preventDefault();
    addBookmarkForCurrentPage();
  }
}

function addBookmarkForCurrentPage() {
  const title = newBookmarkTitle.value.trim();
  if (!title) return;
  const next: PdfOutlineNode[] = [
    ...props.outline,
    { title, page: props.currentPage, children: [] },
  ];
  newBookmarkTitle.value = "";
  emit("updateOutline", next);
}

function removeTopOutline(topIndex: number) {
  const next = props.outline.filter((_, idx) => idx !== topIndex);
  emit("updateOutline", next);
}

function submitFlattenForms() {
  confirmFlatten.value = false;
  emit("flattenForms");
}

function submitMeta() {
  emit("updateMeta", {
    title: metaDraft.title,
    author: metaDraft.author,
    subject: metaDraft.subject,
    keywords: metaDraft.keywords,
  });
}

function clearThumbUrls() {
  loadAbort?.abort();
  loadAbort = null;
  for (const key of Object.keys(thumbUrls)) {
    delete thumbUrls[Number(key)];
  }
}

async function loadNearbyThumbnails() {
  if (!props.sessionId || activeTab.value !== "pages" || !props.pages.length) return;
  loadAbort?.abort();
  const controller = new AbortController();
  loadAbort = controller;

  const start = Math.max(1, props.currentPage - 4);
  const end = Math.min(props.pages.length, props.currentPage + 8);
  // 回收距当前页超过 20 页的缩略图 DataURL，避免超长 PDF 翻页累积内存
  for (const key of Object.keys(thumbUrls)) {
    const pNum = Number(key);
    if (Math.abs(pNum - props.currentPage) > 20) {
      delete thumbUrls[pNum];
    }
  }
  for (let p = start; p <= end; p++) {
    if (controller.signal.aborted) break;
    if (thumbUrls[p]) continue;
    try {
      const { bitmap } = await host.transport.fetchTile(
        {
          sessionId: props.sessionId,
          page: p,
          zoom: 0.5,
          dpr: 1,
          tileX: 0,
          tileY: 0,
          preview: true,
          format: "jpeg",
        },
        controller.signal,
      );
      if (controller.signal.aborted) {
        bitmap.close();
        break;
      }
      const canvas = document.createElement("canvas");
      const scale = Math.min(1, 132 / Math.max(bitmap.width, 1));
      canvas.width = Math.max(1, Math.round(bitmap.width * scale));
      canvas.height = Math.max(1, Math.round(bitmap.height * scale));
      const ctx = canvas.getContext("2d");
      if (ctx) {
        ctx.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
        thumbUrls[p] = canvas.toDataURL("image/jpeg", 0.72);
      }
      bitmap.close();
    } catch {
      // ignore thumbnail load cancellation
    }
  }
}

watch(
  () => props.docProps,
  nextProps => {
    metaDraft.title = nextProps.title ?? "";
    metaDraft.author = nextProps.creator ?? "";
    metaDraft.subject = nextProps.subject ?? "";
    metaDraft.keywords = nextProps.keywords ?? "";
  },
  { immediate: true, deep: true },
);

watch(
  () => [props.sessionId, props.renderRevision] as const,
  () => {
    clearThumbUrls();
    selectedPages.value = selectedPages.value.filter(p => p <= props.pages.length);
    void loadNearbyThumbnails();
  },
  { immediate: true },
);

watch(
  () => [props.currentPage, activeTab.value, props.pages.length],
  () => {
    void loadNearbyThumbnails();
  },
);

onMounted(() => {
  if (organizerRef.value) detachIme = imeGuard.attach(organizerRef.value);
});

onBeforeUnmount(() => {
  detachIme?.();
  clearThumbUrls();
});
</script>

<style scoped lang="scss">
.pdfOrganizer {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  background: var(--uiBgSurface);

  .organizerTabs {
    display: flex;
    border-bottom: 1px solid var(--uiBorderSubtle);
    padding: 4px;
    gap: 2px;

    .tabBtn {
      flex: 1;
      padding: 5px 4px;
      border: none;
      border-radius: var(--uiRadiusXs);
      background: transparent;
      color: var(--uiTextSecondary);
      font-size: 11px;
      cursor: pointer;

      &.active {
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
        font-weight: 600;
      }
    }
  }

  .tabBody {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 8px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .pageActionsBar {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding-bottom: 8px;
    border-bottom: 1px solid var(--uiBorderSubtle);

    .deleteModeRow {
      display: flex;
      align-items: center;
      gap: 6px;
      font-size: 11px;
      color: var(--uiTextSecondary);
    }

    .fastDeleteWarn {
      margin: 0;
      padding: 5px 7px;
      border-radius: var(--uiRadiusXs);
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
      font-size: 11px;
      line-height: 1.4;
    }
  }

  .actionRow {
    display: flex;
    gap: 4px;
  }

  .miniBtn {
    flex: 1;
    padding: 4px 6px;
    border: 1px solid var(--uiBorderControl);
    border-radius: var(--uiRadiusXs);
    background: var(--uiBgSurface);
    color: var(--uiTextPrimary);
    font-size: 11px;
    cursor: pointer;

    &:hover:not(:disabled) {
      background: var(--uiFillSubtle);
    }

    &:disabled {
      opacity: 0.45;
      cursor: not-allowed;
    }

    &.primary {
      border-color: transparent;
      background: var(--uiBrandFill);
      color: var(--uiTextOnBrand);
    }

    &.danger {
      border-color: transparent;
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }

    &.fullWidth {
      width: 100%;
    }
  }

  .crossFileBox {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px;
    border: 1px solid var(--uiBorderDefault);
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgElevated);

    .crossHeader {
      display: flex;
      justify-content: space-between;
      align-items: center;
      font-size: 12px;
      font-weight: 600;
      color: var(--uiTextPrimary);

      .closeMini {
        border: none;
        background: transparent;
        color: var(--uiTextSecondary);
        cursor: pointer;
      }
    }

    .crossHint {
      font-size: 11px;
      color: var(--uiTextSecondary);
    }
  }

  .crossInput {
    width: 100%;
    box-sizing: border-box;
    padding: 5px 7px;
    border: 1px solid var(--uiBorderControl);
    border-radius: var(--uiRadiusXs);
    background: var(--uiBgSurface);
    color: var(--uiTextPrimary);
    font-size: 12px;
    outline: none;

    &:focus {
      border-color: var(--uiBrand);
    }
  }

  .thumbList {
    display: flex;
    flex-direction: column;
    gap: 8px;

    .thumbCard {
      display: flex;
      flex-direction: column;
      gap: 4px;
      padding: 6px;
      border: 1px solid var(--uiBorderSubtle);
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgApp);
      cursor: pointer;

      &.active {
        border-color: var(--uiBrand);
        background: var(--uiBrandTint);
      }

      &.selected {
        outline: 1.5px solid var(--uiBrand);
      }

      &.dragOver {
        border-top: 2px solid var(--uiBrand);
      }

      .thumbTopRow {
        display: flex;
        align-items: center;
        gap: 6px;
        font-size: 11px;
        color: var(--uiTextSecondary);

        .thumbLabel {
          flex: 1;
        }

        .rotBadge {
          padding: 0 4px;
          border-radius: var(--uiRadiusXs);
          background: var(--uiFillSubtle);
          color: var(--uiTextSecondary);
          font-size: 10px;
        }
      }

      .thumbFrame {
        display: flex;
        align-items: center;
        justify-content: center;
        min-height: 92px;
        border-radius: 3px;
        background: #ffffff;
        overflow: hidden;

        img {
          display: block;
          max-width: 100%;
          height: auto;
        }

        .thumbPlaceholder {
          font-size: 12px;
          color: var(--uiTextTertiary);
        }
      }
    }
  }

  .outlineAddRow {
    display: flex;
    gap: 6px;
  }

  .outlineItemRow {
    display: flex;
    align-items: center;
    gap: 4px;
    border-radius: var(--uiRadiusXs);

    &.active {
      background: var(--uiBrandTint);
    }

    .outlineJumpBtn {
      flex: 1;
      min-width: 0;
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 6px;
      padding: 5px 6px;
      border: none;
      background: transparent;
      color: var(--uiTextPrimary);
      font-size: 12px;
      text-align: left;
      cursor: pointer;

      .outlineTitle {
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .outlinePage {
        flex-shrink: 0;
        color: var(--uiTextTertiary);
        font-size: 11px;
      }
    }

    .outlineDelBtn {
      border: none;
      background: transparent;
      color: var(--uiTextTertiary);
      cursor: pointer;
      padding: 2px 6px;

      &:hover {
        color: var(--uiDangerText);
      }
    }
  }

  .sectionTitle {
    font-size: 12px;
    font-weight: 600;
    color: var(--uiTextPrimary);
    margin-top: 4px;
  }

  .emptyHint {
    font-size: 12px;
    color: var(--uiTextTertiary);
    padding: 6px 0;
  }

  .annotRow,
  .formItemRow {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 6px;
    border: 1px solid var(--uiBorderSubtle);
    border-radius: var(--uiRadiusXs);
    background: var(--uiBgApp);
    font-size: 11px;

    .annotMain {
      min-width: 0;
      flex: 1;
      display: flex;
      flex-direction: column;
      gap: 2px;

      .annotType {
        font-weight: 600;
        color: var(--uiTextPrimary);
      }

      .annotText {
        color: var(--uiTextSecondary);
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }

    .formName {
      color: var(--uiTextPrimary);
      font-weight: 500;
    }

    .formVal {
      color: var(--uiTextSecondary);
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  }

  .flattenBox {
    margin-top: 6px;
    display: flex;
    flex-direction: column;
    gap: 6px;

    .flattenConfirm {
      padding: 8px;
      border-radius: var(--uiRadiusSm);
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
      font-size: 11px;

      p {
        margin: 0 0 6px;
      }
    }
  }

  .sigCard {
    padding: 8px;
    border-radius: var(--uiRadiusSm);
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
    font-size: 11px;
    line-height: 1.45;

    .sigHeader {
      font-weight: 600;
      margin-bottom: 3px;
    }
  }

  .metaField {
    display: flex;
    flex-direction: column;
    gap: 3px;

    label {
      font-size: 11px;
      color: var(--uiTextSecondary);
    }
  }
}
</style>
