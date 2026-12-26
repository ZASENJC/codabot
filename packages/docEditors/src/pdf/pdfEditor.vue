<template>
  <docShell
    :title="displayTitle"
    :dirty="dirty"
    :saving="saving"
    :readOnly="readOnly"
    :canUndo="canUndo"
    :canRedo="canRedo"
    :showUndoRedo="false"
    :showSave="false"
    :showZoom="true"
    :showOpenExternal="showOpenExternal"
    :zoom="zoom"
    :defaultLeftOpen="defaultSidebarOpen"
    :defaultRightOpen="false"
    @save="saveInPlace(false)"
    @undo="runUndoRedo('undo')"
    @redo="runUndoRedo('redo')"
    @search="openSearchBar"
    @zoomIn="stepZoom(1)"
    @zoomOut="stepZoom(-1)"
    @openExternal="onOpenExternal"
  >
    <template #toolbarCenter>
      <div class="pdfEditorToolbar">
        <button
          type="button"
          class="tbBtn"
          :disabled="currentPage <= 1"
          title="上一页"
          @click="goToPage(currentPage - 1)"
        >
          ‹
        </button>
        <input
          class="pageNumInput"
          type="number"
          :min="1"
          :max="Math.max(1, pageCount)"
          :value="currentPage"
          aria-label="当前页码"
          @change="onPageInputChange"
          @keydown.stop
        />
        <span class="pageTotalLabel">/ {{ pageCount }}</span>
        <button
          type="button"
          class="tbBtn"
          :disabled="currentPage >= pageCount"
          title="下一页"
          @click="goToPage(currentPage + 1)"
        >
          ›
        </button>

        <span class="tbSep" />

        <template v-if="!readOnly && sessionId">
          <button
            v-for="tool in toolDefinitions"
            :key="tool.id"
            type="button"
            class="tbBtn"
            :class="{ active: activeTool === tool.id }"
            :title="tool.title"
            @click="activeTool = tool.id"
          >
            {{ tool.label }}
          </button>
          <input
            v-model="activeColorHex"
            type="color"
            class="colorPicker"
            title="批注颜色"
            aria-label="批注颜色"
          />
          <button
            type="button"
            class="tbBtn"
            title="添加文字或图片水印（仅视觉遮盖，不删除原内容）"
            @click="watermarkOpen = true"
          >
            水印
          </button>
          <span class="tbSep" />
          <button
            type="button"
            class="tbBtn"
            :disabled="!canUndo"
            :title="`撤销 (${undoShortcut})`"
            @click="runUndoRedo('undo')"
          >
            撤销
          </button>
          <button
            type="button"
            class="tbBtn"
            :disabled="!canRedo"
            :title="`重做 (${redoShortcut})`"
            @click="runUndoRedo('redo')"
          >
            重做
          </button>
        </template>

        <span class="tbSep" />

        <button
          type="button"
          class="tbBtn"
          :class="{ active: fitWidth }"
          title="适应宽度"
          @click="toggleFitWidth"
        >
          适宽
        </button>
        <button
          type="button"
          class="tbBtn"
          :class="{ active: singlePageMode }"
          title="切换单页 / 连续滚动"
          @click="singlePageMode = !singlePageMode"
        >
          {{ singlePageMode ? "单页" : "连续" }}
        </button>
        <button
          type="button"
          class="tbBtn"
          :class="{ active: searchOpen }"
          :title="`全文检索 (${searchShortcut})`"
          @click="toggleSearchBar"
        >
          搜索
        </button>
        <button
          v-if="sessionId"
          type="button"
          class="tbBtn"
          title="导出当前 PDF 副本"
          @click="exportCurrentPdf"
        >
          导出
        </button>
        <button
          v-if="!readOnly && sessionId"
          type="button"
          class="tbBtn primary"
          :disabled="saving || !dirty"
          :title="`增量保存 (${saveShortcut})`"
          @click="saveInPlace(false)"
        >
          {{ saving ? "保存中…" : dirty ? "保存" : "已保存" }}
        </button>
      </div>
    </template>

    <template #leftSidebar>
      <pdfPageOrganizer
        v-if="sessionId"
        :sessionId="sessionId"
        :renderRevision="renderRevision"
        :readOnly="readOnly"
        :pages="pages"
        :outline="outline"
        :currentPage="currentPage"
        :currentOverlay="currentPageOverlay"
        :docProps="docProps"
        :signatureSummary="signatureSummary"
        @selectPage="goToPage"
        @rotatePages="onRotatePages"
        @reorderPages="onReorderPages"
        @deletePages="onDeletePages"
        @extractPages="onExtractPages"
        @splitPages="onSplitPages"
        @mergePdf="onMergePdf"
        @updateOutline="onUpdateOutline"
        @deleteAnnot="onDeleteAnnot"
        @flattenForms="onFlattenForms"
        @updateMeta="onUpdateMeta"
      />
    </template>

    <div ref="stageRef" class="pdfEditorBody" tabindex="-1" @keydown="onEditorKeydown">
      <!-- 全文搜索条 -->
      <div v-if="searchOpen" class="pdfBanner searchBar">
        <input
          ref="searchInputRef"
          v-model="searchQuery"
          class="searchInput"
          type="text"
          placeholder="搜索 PDF 文本…"
          @keydown="onSearchInputKeydown"
        />
        <label class="searchOpt">
          <input v-model="searchRegex" type="checkbox" />
          正则
        </label>
        <label class="searchOpt">
          <input v-model="searchCaseSensitive" type="checkbox" />
          区分大小写
        </label>
        <button type="button" class="bannerBtn" :disabled="searching" @click="runSearch">
          {{ searching ? "搜索中…" : "查找" }}
        </button>
        <span v-if="searchHits.length" class="searchCount">
          {{ activeHitIndex + 1 }} / {{ searchHits.length }}{{ searchTruncated ? "+" : "" }}
        </span>
        <span v-else-if="searchExecuted" class="searchCount">无匹配</span>
        <button type="button" class="bannerBtn" :disabled="!searchHits.length" @click="stepHit(-1)">上一个</button>
        <button type="button" class="bannerBtn" :disabled="!searchHits.length" @click="stepHit(1)">下一个</button>
        <button type="button" class="bannerBtn" @click="closeSearchBar">关闭</button>
      </div>

      <!-- 视觉遮盖非脱敏警示条 -->
      <div v-if="showNonRedactionNotice" class="pdfBanner warning" role="note">
        <span>提示：矩形、椭圆、印章与水印仅视觉遮盖，不删除原内容，不可用于敏感信息脱敏。</span>
      </div>

      <!-- 数字签名与 DocMDP 提示条 -->
      <div v-if="signatureSummary?.hasSignatures" class="pdfBanner warning" role="status">
        <span>
          此 PDF 包含 {{ signatureSummary.signatureCount }} 处数字签名{{
            signatureSummary.docMdpPermission ? `（DocMDP P=${signatureSummary.docMdpPermission}）` : ""
          }}；保存修改可能导致签名提示变更，本软件不提供签名签署或加密学验签。
        </span>
      </div>

      <!-- 快速删除未清除底层流提示 -->
      <div v-if="hasFastDeletedPages" class="pdfBanner info" role="status">
        <span>当前会话含「快速增量删除」页面：原页面内容仍留在文件中，如需彻底移除请改用整份重写或另存副本。</span>
      </div>

      <!-- 外部改盘提示条 -->
      <div v-if="externalChangeBanner" class="pdfBanner warning" role="alert">
        <span>磁盘上的 PDF 已被外部程序修改，建议重新载入或导出当前会话副本。</span>
        <div class="bannerActions">
          <button type="button" class="bannerBtn" @click="exportCurrentPdf">导出副本</button>
          <button type="button" class="bannerBtn" @click="reloadDocument">重新载入</button>
        </div>
      </div>

      <!-- 409 LOSSY_ROUNDTRIP_BLOCKED 确认条（数字签名超限 / 加密增量降级） -->
      <div v-if="lossyConflict" class="pdfBanner danger" role="alert">
        <span>{{ lossyConflict.message }}</span>
        <div class="bannerActions">
          <button
            v-if="!lossyConflict.blockInPlace"
            type="button"
            class="bannerBtn"
            @click="saveInPlace(true)"
          >
            确认原位保存
          </button>
          <button type="button" class="bannerBtn primary" @click="openSaveAsPrompt">
            {{ lossyConflict.suggestUnencrypted ? "另存为未加密副本" : "另存为新副本" }}
          </button>
          <button type="button" class="bannerBtn" @click="lossyConflict = null">取消</button>
        </div>
      </div>

      <!-- 另存为路径输入条 -->
      <div v-if="saveAsOpen" class="pdfBanner info">
        <span>另存为工作区相对路径：</span>
        <input
          v-model="saveAsTargetPath"
          type="text"
          class="searchInput"
          placeholder="例如：docs/copy.pdf"
          @keydown="onSaveAsInputKeydown"
        />
        <button type="button" class="bannerBtn primary" :disabled="!saveAsTargetPath.trim() || saving" @click="submitSaveAs">
          确认另存
        </button>
        <button type="button" class="bannerBtn" @click="saveAsOpen = false">取消</button>
      </div>

      <!-- 扫描页提示 -->
      <div v-if="currentPageSuspectedScan" class="pdfBanner info" role="status">
        当前页疑似扫描件（可选中文本极少或为空）；可直接在页内添加手绘/文本框/印章批注，或通过对话调用 OCR。
      </div>

      <!-- 加密 PDF 内存解锁卡片 -->
      <div v-if="needsPassword" class="pdfPasswordPrompt">
        <div class="pdfPasswordCard">
          <h4>此 PDF 已加密</h4>
          <p>密码仅用于本次会话的内存解密，不会持久化保存。</p>
          <p v-if="passwordError" class="pdfPasswordErr">{{ passwordError }}</p>
          <div class="pdfPasswordRow">
            <input
              v-model="passwordInput"
              type="password"
              class="searchInput"
              placeholder="输入打开密码"
              @keydown="onPasswordInputKeydown"
            />
            <button type="button" class="bannerBtn primary" :disabled="opening" @click="submitPassword">
              解锁
            </button>
          </div>
        </div>
      </div>

      <div v-else-if="loadError" class="pdfCenterState" role="alert">
        <p>{{ loadError }}</p>
        <button type="button" class="bannerBtn" @click="reloadDocument">重试</button>
      </div>

      <div v-else-if="opening && !pages.length" class="pdfCenterState">
        正在加载原生 PDF 编辑器…
      </div>

      <div
        v-else
        ref="scrollHostRef"
        class="pdfScrollViewport"
        @scroll="onScroll"
      >
        <div
          class="pdfPageStack"
          :style="previewZoomRatio !== 1 ? { transform: `scale(${previewZoomRatio})`, transformOrigin: 'top center' } : undefined"
        >
          <pdfPageCanvas
            v-for="meta in renderedPagesList"
            :key="`${meta.page}_${meta.rotation}`"
            :sessionId="sessionId"
            :revision="renderRevision"
            :pageMeta="meta"
            :zoom="zoom"
            :tileSize="tileSize"
            :visible="isPageInWindow(meta.page)"
            :tileCache="tileCache"
            :canceller="canceller"
            :highlights="highlightsForPage(meta.page)"
            :hideDefaultOverlay="true"
            @gotoPage="goToPage"
            @overlayLoaded="onOverlayLoaded"
          >
            <template #pageOverlay="{ overlay }">
              <pdfAnnotOverlay
                :page="meta.page"
                :readOnly="readOnly"
                :activeTool="activeTool"
                :activeColor="activeColorRgb"
                :overlay="overlay"
                @addAnnot="onAddAnnot"
                @updateAnnot="onUpdateAnnot"
                @deleteAnnot="onDeleteAnnot"
                @fillForm="onFillForm"
              />
            </template>
          </pdfPageCanvas>
        </div>
      </div>
    </div>

    <pdfWatermarkDialog
      v-if="watermarkOpen"
      :pageCount="pageCount"
      :currentPage="currentPage"
      @close="watermarkOpen = false"
      @submit="onSubmitWatermark"
    />
  </docShell>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import {
  docShell,
  PageRequestCanceller,
  TileCache,
  computeVisiblePageWindow,
  createImeGuard,
  maxViewportZoom,
  minViewportZoom,
  quantizeZoom,
  zoomDiscreteSteps,
} from "../core/index";
import { useDocHost } from "../host";
import {
  DocApiError,
  type DocOp,
  type DocProps,
  type DocSource,
  type PdfEditorTool,
  type PdfOutlineNode,
  type PdfOutlineResult,
  type PdfPageMeta,
  type PdfPageOverlay,
  type PdfSearchHit,
  type PdfSignatureSummary,
  type PdfWatermarkDraft,
} from "../types";
import pdfPageCanvas, { type PageHighlightBox } from "../viewer/pdf/pdfPageCanvas.vue";
import pdfAnnotOverlay from "./pdfAnnotOverlay.vue";
import pdfPageOrganizer from "./pdfPageOrganizer.vue";
import pdfWatermarkDialog from "./pdfWatermarkDialog.vue";

interface ToolDef {
  id: PdfEditorTool;
  label: string;
  title: string;
}

const toolDefinitions: ToolDef[] = [
  { id: "select", label: "选择", title: "选择文字、填写表单或点选已有批注 (Esc)" },
  { id: "highlight", label: "高亮", title: "拖选文字添加荧光高亮" },
  { id: "underline", label: "下划线", title: "拖选文字添加下划线" },
  { id: "strikeout", label: "删除线", title: "拖选文字添加删除线" },
  { id: "ink", label: "手绘", title: "在页面上自由手绘笔迹" },
  { id: "freeText", label: "文本", title: "点击页面放置文本框" },
  { id: "rect", label: "矩形", title: "拖拽绘制矩形（仅视觉遮盖，不删除原内容）" },
  { id: "ellipse", label: "椭圆", title: "拖拽绘制椭圆（仅视觉遮盖，不删除原内容）" },
  { id: "line", label: "直线", title: "拖拽绘制直线" },
  { id: "note", label: "便签", title: "点击页面添加便签批注" },
  { id: "stamp", label: "印章", title: "放置文字或图片印章（仅视觉遮盖，不删除原内容）" },
];

const props = withDefaults(
  defineProps<{
    source: DocSource;
    title?: string;
    initialPage?: number;
    defaultSidebarOpen?: boolean;
  }>(),
  {
    title: "",
    initialPage: 1,
    defaultSidebarOpen: true,
  },
);

const emit = defineEmits<{
  pageChange: [page: number, total: number];
  loaded: [pageCount: number];
}>();

const host = useDocHost();
const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);
const undoShortcut = isLinux ? "Ctrl+Z" : "Ctrl/Cmd+Z";
const redoShortcut = isLinux ? "Ctrl+Shift+Z" : "Ctrl/Cmd+Shift+Z";
const searchShortcut = isLinux ? "Ctrl+F" : "Ctrl/Cmd+F";
const saveShortcut = isLinux ? "Ctrl+S" : "Ctrl/Cmd+S";
const tileCache = new TileCache();
const canceller = new PageRequestCanceller();
const imeGuard = createImeGuard();

const sessionId = ref("");
const revision = ref("");
const sessionVersion = ref(0);
const renderGen = ref(0);
const tileSize = ref(512);
const readOnly = ref(false);
const dirty = ref(false);
const saving = ref(false);
const canUndo = ref(false);
const canRedo = ref(false);
const docProps = ref<DocProps>({});
const signatureSummary = ref<PdfSignatureSummary | null>(null);
const hasFastDeletedPages = ref(false);

const pages = ref<PdfPageMeta[]>([]);
const outline = ref<PdfOutlineNode[]>([]);
const pageOverlays = reactive<Record<number, PdfPageOverlay>>({});
const currentPage = ref(Math.max(1, props.initialPage));
const zoom = ref(1.0);
const fitWidth = ref(true);
const singlePageMode = ref(false);
const opening = ref(false);
const loadError = ref("");
const needsPassword = ref(false);
const passwordInput = ref("");
const passwordError = ref("");

const activeTool = ref<PdfEditorTool>("select");
const activeColorHex = ref("#facc15");
const watermarkOpen = ref(false);
const externalChangeBanner = ref(false);
const saveAsOpen = ref(false);
const saveAsTargetPath = ref("");
const lossyConflict = ref<{
  message: string;
  blockInPlace: boolean;
  suggestUnencrypted: boolean;
} | null>(null);

const searchOpen = ref(false);
const searchInputRef = ref<HTMLInputElement | null>(null);
const searchQuery = ref("");
const searchRegex = ref(false);
const searchCaseSensitive = ref(false);
const searching = ref(false);
const searchExecuted = ref(false);
const searchHits = ref<PdfSearchHit[]>([]);
const searchTruncated = ref(false);
const activeHitIndex = ref(0);

const stageRef = ref<HTMLElement | null>(null);
const scrollHostRef = ref<HTMLElement | null>(null);
const visibleWindow = ref({ start: 1, end: 3 });
const previewZoomRatio = ref(1);

let openSeq = 0;
let activeOpenAbort: AbortController | null = null;
let activePassword = "";
let patchQueue: Promise<void> = Promise.resolve();
let localPatchInFlight = 0;
let detachEvents: (() => void) | null = null;
let detachIme: (() => void) | null = null;
let zoomSettleTimer: ReturnType<typeof setTimeout> | null = null;

const pageCount = computed(() => pages.value.length);
const renderRevision = computed(() => `${revision.value}#g${renderGen.value}`);
const displayTitle = computed(() => {
  if (props.title) return props.title;
  if (props.source.kind === "workspaceFile") {
    return props.source.path.split("/").at(-1) || "PDF 文档";
  }
  return "PDF 文档";
});
const showOpenExternal = computed(() => props.source.kind === "workspaceFile");
const currentPageOverlay = computed<PdfPageOverlay | null>(() => pageOverlays[currentPage.value] ?? null);
const currentPageSuspectedScan = computed(() => Boolean(pages.value[currentPage.value - 1]?.suspectedScan));
const showNonRedactionNotice = computed(
  () => activeTool.value === "rect" || activeTool.value === "ellipse" || activeTool.value === "stamp",
);

const activeColorRgb = computed<[number, number, number]>(() => {
  const clean = activeColorHex.value.replace(/^#/, "");
  if (clean.length !== 6) return [0.98, 0.8, 0.08];
  return [
    parseInt(clean.slice(0, 2), 16) / 255,
    parseInt(clean.slice(2, 4), 16) / 255,
    parseInt(clean.slice(4, 6), 16) / 255,
  ];
});

const renderedPagesList = computed(() => {
  if (!singlePageMode.value) return pages.value;
  const target = pages.value[currentPage.value - 1];
  return target ? [target] : [];
});

function isPageInWindow(page: number): boolean {
  if (singlePageMode.value) return page === currentPage.value;
  return page >= visibleWindow.value.start && page <= visibleWindow.value.end;
}

function highlightsForPage(page: number): PageHighlightBox[] {
  const out: PageHighlightBox[] = [];
  searchHits.value.forEach((hit, idx) => {
    if (hit.page !== page) return;
    const isActive = idx === activeHitIndex.value;
    for (const rect of hit.rects) {
      out.push({ rect, active: isActive });
    }
  });
  return out;
}

function onOverlayLoaded(page: number, overlay: PdfPageOverlay) {
  pageOverlays[page] = overlay;
}

function clearOverlays() {
  for (const key of Object.keys(pageOverlays)) {
    delete pageOverlays[Number(key)];
  }
}

function computeFitWidthZoom(): number {
  const hostEl = scrollHostRef.value;
  const firstMeta = pages.value[currentPage.value - 1] ?? pages.value[0];
  if (!hostEl || !firstMeta || firstMeta.widthPt <= 0) return 1.0;
  const avail = Math.max(240, hostEl.clientWidth - 40);
  return quantizeZoom(Math.min(maxViewportZoom, Math.max(minViewportZoom, avail / firstMeta.widthPt)));
}

function toggleFitWidth() {
  fitWidth.value = !fitWidth.value;
  if (fitWidth.value) zoom.value = computeFitWidthZoom();
}

function stepZoom(dir: 1 | -1) {
  fitWidth.value = false;
  const curIdx = zoomDiscreteSteps.findIndex(z => z >= zoom.value - 0.001);
  const baseIdx = curIdx === -1 ? zoomDiscreteSteps.length - 1 : curIdx;
  const nextIdx = Math.max(0, Math.min(zoomDiscreteSteps.length - 1, baseIdx + dir));
  zoom.value = zoomDiscreteSteps[nextIdx] ?? 1.0;
}

function onPageInputChange(event: Event) {
  const val = Number((event.target as HTMLInputElement).value);
  if (Number.isFinite(val)) goToPage(Math.round(val));
}

function updateVisibleWindow() {
  const total = pages.value.length;
  if (total === 0) return;
  if (singlePageMode.value) {
    visibleWindow.value = { start: currentPage.value, end: currentPage.value };
    canceller.retainRange(currentPage.value, currentPage.value);
    return;
  }
  const pageHeights = pages.value.map(p => p.heightPt * zoom.value);
  const hostEl = scrollHostRef.value;
  if (!hostEl) {
    const start = Math.max(1, currentPage.value - 1);
    const end = Math.min(total, currentPage.value + 1);
    visibleWindow.value = { start, end };
    canceller.retainRange(start, end);
    return;
  }
  const win = computeVisiblePageWindow(pageHeights, hostEl.scrollTop, hostEl.clientHeight, 16);
  const viewCenter = hostEl.scrollTop + hostEl.clientHeight / 2;
  let cursor = 16;
  let bestPage = win.firstPage;
  let bestDist = Number.POSITIVE_INFINITY;
  for (let i = 0; i < pageHeights.length; i += 1) {
    const h = pageHeights[i] ?? 0;
    const dist = Math.abs(cursor + h / 2 - viewCenter);
    if (dist < bestDist) {
      bestDist = dist;
      bestPage = i + 1;
    }
    cursor += h + 16;
  }
  if (bestPage !== currentPage.value) {
    currentPage.value = bestPage;
    emit("pageChange", bestPage, total);
  }
  visibleWindow.value = { start: win.prefetchFirst, end: win.prefetchLast };
  canceller.retainRange(win.prefetchFirst, win.prefetchLast);
}

function goToPage(page: number) {
  if (!pageCount.value) return;
  const clamped = Math.max(1, Math.min(pageCount.value, Math.floor(page)));
  currentPage.value = clamped;
  emit("pageChange", clamped, pageCount.value);
  if (singlePageMode.value) {
    updateVisibleWindow();
    return;
  }
  void nextTick(() => {
    const el = scrollHostRef.value?.querySelector<HTMLElement>(`[data-pdf-page="${clamped}"]`);
    el?.scrollIntoView({ behavior: "auto", block: "start" });
    updateVisibleWindow();
  });
}

function onScroll() {
  updateVisibleWindow();
}

async function refreshPdfMetadata(signal?: AbortSignal) {
  const targetSid = sessionId.value;
  if (!targetSid) return;
  const [metaRes, outlineRes] = await Promise.all([
    host.transport.readRange<{
      pages?: PdfPageMeta[];
      signatures?: PdfSignatureSummary;
      hasFastDeletedPages?: boolean;
    }>({ sessionId: targetSid, range: { kind: "pdfPageMeta" } }, signal),
    host.transport
      .readRange<PdfOutlineResult>({ sessionId: targetSid, range: { kind: "pdfOutline" } }, signal)
      .catch(() => null),
  ]);
  if (signal?.aborted || sessionId.value !== targetSid) return;
  if (metaRes && !(metaRes instanceof ArrayBuffer)) {
    pages.value = metaRes.pages ?? [];
    signatureSummary.value = metaRes.signatures ?? null;
    hasFastDeletedPages.value = Boolean(metaRes.hasFastDeletedPages);
  }
  if (outlineRes && !(outlineRes instanceof ArrayBuffer)) {
    outline.value = outlineRes.items ?? [];
  }
  if (currentPage.value > Math.max(1, pages.value.length)) {
    currentPage.value = Math.max(1, pages.value.length);
  }
  updateVisibleWindow();
}

async function closeActiveSession() {
  const sid = sessionId.value;
  sessionId.value = "";
  tileCache.clear();
  canceller.abortAll();
  clearOverlays();
  if (sid) {
    try {
      await host.transport.close(sid);
    } catch {
      // ignore close errors on unmount
    }
  }
}

function resetPerDocumentState(clearPassword: boolean) {
  revision.value = "";
  sessionVersion.value = 0;
  renderGen.value = 0;
  readOnly.value = false;
  dirty.value = false;
  canUndo.value = false;
  canRedo.value = false;
  docProps.value = {};
  signatureSummary.value = null;
  hasFastDeletedPages.value = false;
  pages.value = [];
  outline.value = [];
  searchHits.value = [];
  searchExecuted.value = false;
  searchTruncated.value = false;
  activeHitIndex.value = 0;
  saveAsOpen.value = false;
  saveAsTargetPath.value = "";
  lossyConflict.value = null;
  externalChangeBanner.value = false;
  needsPassword.value = false;
  passwordError.value = "";
  loadError.value = "";
  activeTool.value = "select";
  if (clearPassword) {
    activePassword = "";
    passwordInput.value = "";
  }
}

async function openDocument(password?: string) {
  const seq = ++openSeq;
  activeOpenAbort?.abort();
  const controller = new AbortController();
  activeOpenAbort = controller;

  await closeActiveSession();
  if (seq !== openSeq) return;

  resetPerDocumentState(true);
  opening.value = true;

  try {
    const opened = await host.transport.open(props.source, {
      signal: controller.signal,
      password,
    });
    if (seq !== openSeq) {
      void host.transport.close(opened.sessionId).catch(() => {});
      return;
    }
    if (password) {
      activePassword = password;
    }
    passwordInput.value = "";
    sessionId.value = opened.sessionId;
    revision.value = opened.revision;
    sessionVersion.value = opened.sessionVersion;
    tileSize.value = opened.tileSize || 512;
    readOnly.value = !opened.capabilities.canEditInPlace;
    dirty.value = opened.dirty;
    canUndo.value = opened.canUndo;
    canRedo.value = opened.canRedo;
    docProps.value = opened.docProps ?? {};
    needsPassword.value = false;

    await refreshPdfMetadata(controller.signal);
    if (seq !== openSeq) return;
    renderGen.value += 1;
    currentPage.value = Math.max(1, Math.min(Math.max(1, pages.value.length), props.initialPage));
    emit("loaded", pages.value.length);
    await nextTick();
    if (seq !== openSeq) return;
    if (fitWidth.value) zoom.value = computeFitWidthZoom();
    if (currentPage.value > 1) {
      goToPage(currentPage.value);
    } else {
      updateVisibleWindow();
    }
  } catch (err) {
    if (seq !== openSeq) return;
    if (err instanceof DocApiError && (err.code === "ENCRYPTED" || err.status === 423)) {
      needsPassword.value = true;
      if (password !== undefined) {
        passwordError.value = "密码错误或不支持该加密方案，请重试";
      }
      return;
    }
    if ((err as Error)?.name === "AbortError") return;
    loadError.value = err instanceof Error ? err.message : "打开 PDF 文档失败";
  } finally {
    if (seq === openSeq) opening.value = false;
  }
}

function submitPassword() {
  if (!passwordInput.value) {
    passwordError.value = "请输入密码";
    return;
  }
  const pwd = passwordInput.value;
  passwordInput.value = "";
  void openDocument(pwd);
}

function reloadDocument() {
  void openDocument(activePassword || undefined);
}

function applyPdfOps(ops: DocOp[]): Promise<void> {
  if (!sessionId.value || readOnly.value || !ops.length) return Promise.resolve();
  const run = async () => {
    const targetSid = sessionId.value;
    if (!targetSid || readOnly.value) return;
    localPatchInFlight += 1;
    lossyConflict.value = null;
    try {
      const res = await host.transport.patch({
        sessionId: targetSid,
        sessionVersion: sessionVersion.value,
        ops,
      });
      if (sessionId.value !== targetSid) return;
      sessionVersion.value = Math.max(sessionVersion.value, res.sessionVersion);
      dirty.value = res.dirty;
      canUndo.value = res.canUndo;
      canRedo.value = res.canRedo;
      docProps.value = res.docProps ?? docProps.value;
      tileCache.clear();
      clearOverlays();
      await refreshPdfMetadata();
      if (sessionId.value !== targetSid) return;
      renderGen.value += 1;
    } catch (err) {
      if (sessionId.value !== targetSid) return;
      if (err instanceof DocApiError && err.code === "LOSSY_ROUNDTRIP_BLOCKED") {
        lossyConflict.value = {
          message: err.message,
          blockInPlace: true,
          suggestUnencrypted: Boolean(err.data?.suggestSaveAsUnencrypted),
        };
        return;
      }
      if (err instanceof DocApiError && err.code === "SESSION_VERSION") {
        const latestVer = err.data?.currentSessionVersion;
        if (typeof latestVer === "number" && Number.isFinite(latestVer)) {
          sessionVersion.value = Math.max(sessionVersion.value, latestVer);
        }
        tileCache.clear();
        clearOverlays();
        await refreshPdfMetadata().catch(() => {});
        if (sessionId.value === targetSid) renderGen.value += 1;
        host.notify("文档会话已同步到最新版本，请重试刚刚的操作", "warning");
        return;
      }
      host.notify(err instanceof Error ? err.message : "PDF 编辑失败", "danger");
    } finally {
      localPatchInFlight = Math.max(0, localPatchInFlight - 1);
    }
  };
  patchQueue = patchQueue.then(run, run);
  return patchQueue;
}

async function runUndoRedo(op: "undo" | "redo") {
  if (!sessionId.value || readOnly.value) return;
  await applyPdfOps([{ op }]);
}

function onAddAnnot(op: Record<string, unknown>) {
  void applyPdfOps([op as DocOp]);
}

function onUpdateAnnot(page: number, annotId: string, patch: Record<string, unknown>) {
  void applyPdfOps([{ op: "pdf.annotUpdate", page, annotId, patch }]);
}

function onDeleteAnnot(page: number, annotId: string) {
  void applyPdfOps([{ op: "pdf.annotDelete", page, annotId }]);
}

function onFillForm(fieldId: string, value: string | boolean) {
  void applyPdfOps([{ op: "pdf.formFill", fields: [{ fieldId, value }], flatten: false }]);
}

function onFlattenForms() {
  void applyPdfOps([{ op: "pdf.formFill", fields: [], flatten: true }]);
}

function onRotatePages(targetPages: number[], deltaDegrees: number) {
  void applyPdfOps([{ op: "pdf.pageRotate", pages: targetPages, deltaDegrees }]);
}

function onReorderPages(newOrder: number[]) {
  void applyPdfOps([{ op: "pdf.pageReorder", newOrder }]);
}

function onDeletePages(targetPages: number[], mode: "rewrite" | "fast") {
  void applyPdfOps([{ op: "pdf.pageDelete", pages: targetPages, mode }]);
}

function onUpdateOutline(items: PdfOutlineNode[]) {
  void applyPdfOps([{ op: "pdf.outlineUpdate", items }]);
}

function onUpdateMeta(patch: { title?: string; author?: string; subject?: string; keywords?: string }) {
  void applyPdfOps([{ op: "pdf.metaUpdate", ...patch }]);
}

function onSubmitWatermark(draft: PdfWatermarkDraft) {
  watermarkOpen.value = false;
  void applyPdfOps([
    {
      op: "pdf.watermark",
      text: draft.text,
      imageBase64: draft.imageBase64,
      opacity: draft.opacity,
      angle: draft.angleDeg,
      fontSizePt: draft.fontSizePt,
      color: draft.color,
      pages: draft.pages,
    },
  ]);
}

function triggerBlobDownload(blob: Blob, filename: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 5000);
}

async function onExtractPages(targetPages: number[], targetPath: string) {
  if (!sessionId.value) return;
  try {
    const res = await host.transport.exportDoc({
      sessionId: sessionId.value,
      format: "pdfExtract",
      pages: targetPages,
      targetPath: targetPath || undefined,
      password: activePassword || undefined,
    });
    if (res.blob) {
      const stem = displayTitle.value.replace(/\.pdf$/i, "") || "extracted";
      triggerBlobDownload(res.blob, `${stem}_extracted.pdf`);
      host.notify(`已提取 ${targetPages.length} 页并下载 PDF`, "info");
    } else if (res.path) {
      host.notify(`已提取 ${targetPages.length} 页至 ${res.path}`, "info");
    }
  } catch (err) {
    host.notify(err instanceof Error ? err.message : "提取 PDF 页面失败", "danger");
  }
}

async function onSplitPages(ranges: number[][], targetPaths: string[]) {
  if (!sessionId.value) return;
  try {
    const res = await host.transport.exportDoc({
      sessionId: sessionId.value,
      format: "pdfSplit",
      ranges,
      targetPaths,
      password: activePassword || undefined,
    });
    host.notify(`已拆分为 ${res.outputs?.length ?? targetPaths.length} 份独立 PDF`, "info");
  } catch (err) {
    host.notify(err instanceof Error ? err.message : "拆分 PDF 失败", "danger");
  }
}

async function onMergePdf(sourcePath: string, targetPath: string) {
  if (!sessionId.value) return;
  try {
    const directory = props.source.kind === "workspaceFile" ? props.source.directory : undefined;
    const res = await host.transport.exportDoc({
      format: "pdfMerge",
      directory,
      sources: [
        { sessionId: sessionId.value, password: activePassword || undefined },
        { path: sourcePath },
      ],
      targetPath: targetPath || undefined,
    });
    if (res.blob) {
      const stem = displayTitle.value.replace(/\.pdf$/i, "") || "merged";
      triggerBlobDownload(res.blob, `${stem}_merged.pdf`);
      host.notify("已完成 PDF 合并并开始下载", "info");
    } else if (res.path) {
      host.notify(`已合并 PDF 并写入 ${res.path}`, "info");
    }
  } catch (err) {
    host.notify(err instanceof Error ? err.message : "合并 PDF 失败", "danger");
  }
}

async function saveInPlace(acceptLossy: boolean): Promise<boolean> {
  if (!sessionId.value || readOnly.value || saving.value) return false;
  saving.value = true;
  lossyConflict.value = null;
  try {
    const res = await host.transport.save({
      sessionId: sessionId.value,
      mode: "inPlace",
      acceptLossy,
    });
    revision.value = res.revision;
    dirty.value = false;
    canUndo.value = false;
    canRedo.value = false;
    hasFastDeletedPages.value = false;
    if (res.backupWarning) {
      host.notify(res.backupWarning, "warning");
    } else {
      host.notify("PDF 已安全保存", "info");
    }
    return true;
  } catch (err) {
    if (err instanceof DocApiError && err.code === "ESTALE") {
      externalChangeBanner.value = true;
      host.notify("磁盘上的 PDF 已被外部修改，请先导出副本或重新载入", "warning");
      return false;
    }
    if (err instanceof DocApiError && err.code === "LOSSY_ROUNDTRIP_BLOCKED") {
      const reason = String(err.data?.reason ?? "");
      lossyConflict.value = {
        message: err.message,
        blockInPlace:
          reason === "SIGNED_PDF_FULL_REWRITE_BLOCKED"
          || reason === "ENCRYPTED_INCREMENTAL_UNSUPPORTED"
          || reason === "ENCRYPTED_FULL_REWRITE_UNSUPPORTED"
          || reason === "BROKEN_XREF_INCREMENTAL_UNSUPPORTED",
        suggestUnencrypted: Boolean(err.data?.suggestSaveAsUnencrypted),
      };
      return false;
    }
    host.notify(err instanceof Error ? err.message : "保存 PDF 失败", "danger");
    return false;
  } finally {
    saving.value = false;
  }
}

function openSaveAsPrompt() {
  if (props.source.kind === "workspaceFile") {
    const base = props.source.path.replace(/\.pdf$/i, "");
    saveAsTargetPath.value = `${base}_copy.pdf`;
  } else {
    saveAsTargetPath.value = "copy.pdf";
  }
  saveAsOpen.value = true;
}

async function submitSaveAs() {
  if (!sessionId.value || !saveAsTargetPath.value.trim() || saving.value) return;
  saving.value = true;
  try {
    const res = await host.transport.save({
      sessionId: sessionId.value,
      mode: "saveAs",
      targetPath: saveAsTargetPath.value.trim(),
      acceptLossy: true,
    });
    saveAsOpen.value = false;
    lossyConflict.value = null;
    host.notify(`已另存为 ${res.savedPath}`, "info");
  } catch (err) {
    host.notify(err instanceof Error ? err.message : "另存为 PDF 失败", "danger");
  } finally {
    saving.value = false;
  }
}

async function exportCurrentPdf() {
  if (!sessionId.value) return;
  try {
    const res = await host.transport.exportDoc({ sessionId: sessionId.value, format: "pdf" });
    if (res.blob) {
      const stem = displayTitle.value.replace(/\.pdf$/i, "") || "document";
      triggerBlobDownload(res.blob, `${stem}.pdf`);
    }
  } catch (err) {
    host.notify(err instanceof Error ? err.message : "导出 PDF 失败", "danger");
  }
}

function openSearchBar() {
  searchOpen.value = true;
  void nextTick(() => {
    searchInputRef.value?.focus();
    searchInputRef.value?.select();
  });
}

function toggleSearchBar() {
  if (searchOpen.value) closeSearchBar();
  else openSearchBar();
}

function closeSearchBar() {
  searchOpen.value = false;
  searchHits.value = [];
  searchExecuted.value = false;
}

async function runSearch() {
  if (!sessionId.value || !searchQuery.value.trim()) return;
  searching.value = true;
  try {
    const res = await host.transport.search({
      sessionId: sessionId.value,
      query: searchQuery.value.trim(),
      regex: searchRegex.value,
      caseSensitive: searchCaseSensitive.value,
      maxHits: 200,
    });
    searchHits.value = res.hits ?? [];
    searchTruncated.value = Boolean(res.truncated);
    searchExecuted.value = true;
    activeHitIndex.value = 0;
    if (searchHits.value.length && searchHits.value[0]) {
      goToPage(searchHits.value[0].page);
    }
  } catch (err) {
    host.notify(err instanceof Error ? err.message : "PDF 搜索失败", "warning");
  } finally {
    searching.value = false;
  }
}

function runSearchOrNext() {
  if (searchExecuted.value && searchHits.value.length) stepHit(1);
  else void runSearch();
}

function stepHit(delta: 1 | -1) {
  if (!searchHits.value.length) return;
  activeHitIndex.value = (activeHitIndex.value + delta + searchHits.value.length) % searchHits.value.length;
  const hit = searchHits.value[activeHitIndex.value];
  if (hit) goToPage(hit.page);
}

function onOpenExternal() {
  if (props.source.kind === "workspaceFile") {
    void host.openExternally(props.source.path, props.source.directory);
  }
}

function isTextInputTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target.isContentEditable;
}

function onSearchInputKeydown(event: KeyboardEvent) {
  if (imeGuard.isComposingEvent(event)) return;
  if (event.key === "Enter") {
    event.preventDefault();
    runSearchOrNext();
  } else if (event.key === "Escape") {
    event.preventDefault();
    closeSearchBar();
  }
}

function onSaveAsInputKeydown(event: KeyboardEvent) {
  if (imeGuard.isComposingEvent(event)) return;
  if (event.key === "Enter") {
    event.preventDefault();
    void submitSaveAs();
  } else if (event.key === "Escape") {
    event.preventDefault();
    saveAsOpen.value = false;
  }
}

function onPasswordInputKeydown(event: KeyboardEvent) {
  if (imeGuard.isComposingEvent(event)) return;
  if (event.key === "Enter") {
    event.preventDefault();
    submitPassword();
  }
}

function onEditorKeydown(event: KeyboardEvent) {
  if (imeGuard.isComposingEvent(event)) return;
  if (event.key === "Escape" && activeTool.value !== "select") {
    activeTool.value = "select";
    return;
  }
  const mod = event.metaKey || event.ctrlKey;
  if (!mod) return;
  const key = event.key.toLowerCase();
  if (key === "s") {
    event.preventDefault();
    event.stopPropagation();
    if (!readOnly.value && dirty.value && !saving.value) void saveInPlace(false);
  } else if (key === "z" || key === "y") {
    // 文本框内保留浏览器原生输入撤销/重做，并阻止冒泡到 docShell 避免误触发文档撤销
    if (isTextInputTarget(event.target)) {
      event.stopPropagation();
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (key === "y" || event.shiftKey) {
      if (!readOnly.value && canRedo.value) void runUndoRedo("redo");
    } else if (!readOnly.value && canUndo.value) {
      void runUndoRedo("undo");
    }
  } else if (key === "f") {
    event.preventDefault();
    event.stopPropagation();
    openSearchBar();
  }
}

function hasUnsavedChanges(): boolean {
  return dirty.value;
}

async function flushPendingSave(): Promise<boolean> {
  if (!dirty.value || readOnly.value) return true;
  return saveInPlace(false);
}

defineExpose({
  hasUnsavedChanges,
  flushPendingSave,
});

watch(
  scrollHostRef,
  (el, _prev, onCleanup) => {
    if (!el) return;
    const onWheel = (event: WheelEvent) => {
      if (!event.ctrlKey && !event.metaKey) return;
      event.preventDefault();
      fitWidth.value = false;
      const factor = Math.exp(-event.deltaY * 0.0022);
      const nextZoom = Math.max(minViewportZoom, Math.min(maxViewportZoom, zoom.value * previewZoomRatio.value * factor));
      previewZoomRatio.value = nextZoom / zoom.value;
      if (zoomSettleTimer) clearTimeout(zoomSettleTimer);
      zoomSettleTimer = setTimeout(() => {
        zoomSettleTimer = null;
        zoom.value = quantizeZoom(nextZoom);
        previewZoomRatio.value = 1;
        updateVisibleWindow();
      }, 90);
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    let ro: ResizeObserver | null = null;
    if (typeof ResizeObserver !== "undefined") {
      ro = new ResizeObserver(() => {
        if (fitWidth.value) zoom.value = computeFitWidthZoom();
      });
      ro.observe(el);
    }
    onCleanup(() => {
      el.removeEventListener("wheel", onWheel);
      ro?.disconnect();
    });
  },
  { flush: "post" },
);

watch(
  () => JSON.stringify(props.source),
  () => {
    void openDocument();
  },
);

onMounted(() => {
  if (stageRef.value) detachIme = imeGuard.attach(stageRef.value);
  detachEvents = host.transport.subscribe(event => {
    const activeSid = sessionId.value;
    if (!activeSid || event.sessionId !== activeSid) return;
    if (event.type === "changed") {
      if (localPatchInFlight > 0 && event.origin === "human") return;
      if (event.sessionVersion <= sessionVersion.value) return;
      sessionVersion.value = Math.max(sessionVersion.value, event.sessionVersion);
      dirty.value = true;
      canUndo.value = true;
      canRedo.value = false;
      tileCache.clear();
      clearOverlays();
      const targetSid = activeSid;
      void refreshPdfMetadata().then(() => {
        if (sessionId.value === targetSid) renderGen.value += 1;
      }).catch(() => {});
      if (event.origin === "agent") {
        host.notify("Agent 已更新此 PDF 会话，可随时撤销或保存", "info");
      }
    } else if (event.type === "saved") {
      revision.value = event.revision;
      dirty.value = false;
      canUndo.value = false;
      canRedo.value = false;
      hasFastDeletedPages.value = false;
      tileCache.clear();
      renderGen.value += 1;
    } else if (event.type === "externalChange") {
      externalChangeBanner.value = true;
    }
  });
  void openDocument();
});

onBeforeUnmount(() => {
  openSeq += 1;
  activePassword = "";
  passwordInput.value = "";
  activeOpenAbort?.abort();
  detachEvents?.();
  detachIme?.();
  if (zoomSettleTimer) clearTimeout(zoomSettleTimer);
  void closeActiveSession();
});
</script>

<style scoped lang="scss">
.pdfEditorToolbar {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 4px;

  .tbBtn {
    padding: 3px 8px;
    border: 1px solid var(--uiBorderControl);
    border-radius: var(--uiRadiusXs);
    background: var(--uiBgSurface);
    color: var(--uiTextPrimary);
    font-size: 12px;
    cursor: pointer;

    &:hover:not(:disabled) {
      background: var(--uiFillSubtle);
    }

    &:disabled {
      opacity: 0.45;
      cursor: not-allowed;
    }

    &.active {
      border-color: var(--uiBrand);
      background: var(--uiBrandTint);
      color: var(--uiBrandText);
    }

    &.primary {
      border-color: transparent;
      background: var(--uiBrandFill);
      color: var(--uiTextOnBrand);
    }
  }

  .pageNumInput {
    width: 44px;
    padding: 2px 4px;
    border: 1px solid var(--uiBorderControl);
    border-radius: var(--uiRadiusXs);
    background: var(--uiBgSurface);
    color: var(--uiTextPrimary);
    font-size: 12px;
    text-align: center;
  }

  .pageTotalLabel {
    font-size: 12px;
    color: var(--uiTextSecondary);
  }

  .colorPicker {
    width: 24px;
    height: 24px;
    padding: 0;
    border: 1px solid var(--uiBorderControl);
    border-radius: var(--uiRadiusXs);
    background: transparent;
    cursor: pointer;
  }

  .tbSep {
    width: 1px;
    height: 16px;
    margin: 0 2px;
    background: var(--uiBorderSubtle);
  }
}

.pdfEditorBody {
  position: relative;
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  background: var(--uiBgCanvas);

  .pdfBanner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
    padding: 6px 12px;
    border-bottom: 1px solid var(--uiBorderSubtle);
    font-size: 12px;

    &.searchBar {
      justify-content: flex-start;
      background: var(--uiBgElevated);
      color: var(--uiTextPrimary);
    }

    &.warning {
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
    }

    &.info {
      background: var(--uiInfoTint);
      color: var(--uiInfoText);
    }

    &.danger {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }

    .bannerActions {
      display: flex;
      gap: 6px;
    }

    .searchInput {
      width: 220px;
      padding: 4px 8px;
      border: 1px solid var(--uiBorderControl);
      border-radius: var(--uiRadiusXs);
      background: var(--uiBgSurface);
      color: var(--uiTextPrimary);
      font-size: 12px;
      outline: none;
    }

    .searchOpt {
      display: inline-flex;
      align-items: center;
      gap: 4px;
      color: var(--uiTextSecondary);
    }

    .searchCount {
      color: var(--uiTextSecondary);
    }

    .bannerBtn {
      padding: 3px 9px;
      border: 1px solid var(--uiBorderControl);
      border-radius: var(--uiRadiusXs);
      background: var(--uiBgSurface);
      color: var(--uiTextPrimary);
      font-size: 12px;
      cursor: pointer;

      &.primary {
        border-color: transparent;
        background: var(--uiBrandFill);
        color: var(--uiTextOnBrand);
      }

      &:disabled {
        opacity: 0.45;
        cursor: not-allowed;
      }
    }
  }

  .pdfPasswordPrompt,
  .pdfCenterState {
    margin: auto;
    padding: 24px;
    text-align: center;
    color: var(--uiTextSecondary);
    font-size: 13px;

    .pdfPasswordCard {
      width: 340px;
      padding: 18px;
      border: 1px solid var(--uiBorderDefault);
      border-radius: var(--uiRadiusCard);
      background: var(--uiBgElevated);
      text-align: left;

      h4 {
        margin: 0 0 6px;
        color: var(--uiTextPrimary);
      }

      p {
        margin: 0 0 10px;
        font-size: 12px;
      }

      .pdfPasswordErr {
        color: var(--uiDangerText);
      }

      .pdfPasswordRow {
        display: flex;
        gap: 8px;

        input {
          flex: 1;
        }
      }
    }
  }

  .pdfScrollViewport {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 16px;

    .pdfPageStack {
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: 16px;
      width: max-content;
      min-width: 100%;
    }
  }
}
</style>
