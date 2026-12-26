<template>
  <docShell
    :title="displayTitle"
    :readOnly="true"
    :showUndoRedo="false"
    :showSave="false"
    :showZoom="true"
    :showOpenExternal="showOpenExternal"
    :zoom="zoom"
    :defaultLeftOpen="defaultSidebarOpen"
    @search="openSearchBar"
    @zoomIn="stepZoom(1)"
    @zoomOut="stepZoom(-1)"
    @openExternal="onOpenExternal"
  >
    <template #toolbarCenter>
      <div class="pdfToolbarControls">
        <button
          type="button"
          class="pdfCtrlBtn"
          :disabled="currentPage <= 1"
          title="上一页"
          @click="goToPage(currentPage - 1)"
        >
          ‹
        </button>
        <input
          class="pdfPageInput"
          type="number"
          :min="1"
          :max="Math.max(1, pageCount)"
          :value="currentPage"
          aria-label="当前页码"
          @change="onPageInputChange"
        />
        <span class="pdfPageTotal">/ {{ pageCount }}</span>
        <button
          type="button"
          class="pdfCtrlBtn"
          :disabled="currentPage >= pageCount"
          title="下一页"
          @click="goToPage(currentPage + 1)"
        >
          ›
        </button>
        <span class="pdfCtrlDivider" />
        <button
          type="button"
          class="pdfCtrlBtn"
          :class="{ active: fitWidth }"
          title="适应宽度"
          @click="toggleFitWidth"
        >
          适宽
        </button>
        <button
          type="button"
          class="pdfCtrlBtn"
          :class="{ active: singlePageMode }"
          title="切换单页 / 连续滚动"
          @click="singlePageMode = !singlePageMode"
        >
          {{ singlePageMode ? "单页" : "连续" }}
        </button>
        <button
          type="button"
          class="pdfCtrlBtn"
          :class="{ active: searchOpen }"
          :title="`全文检索 (${searchShortcut})`"
          @click="toggleSearchBar"
        >
          搜索
        </button>
      </div>
    </template>

    <template #leftSidebar>
      <pdfSidebar
        v-if="sessionId"
        :sessionId="sessionId"
        :pages="pages"
        :outline="outline"
        :currentPage="currentPage"
        @selectPage="goToPage"
      />
    </template>

    <div class="pdfViewerBody">
      <div v-if="searchOpen" class="pdfSearchBar">
        <input
          ref="searchInputRef"
          v-model="searchQuery"
          class="pdfSearchInput"
          type="text"
          placeholder="搜索 PDF 文本…"
          @keydown.enter.prevent="runSearchOrNext"
          @keydown.esc.prevent="closeSearchBar"
        />
        <label class="pdfSearchOpt">
          <input v-model="searchRegex" type="checkbox" />
          正则
        </label>
        <label class="pdfSearchOpt">
          <input v-model="searchCaseSensitive" type="checkbox" />
          区分大小写
        </label>
        <button type="button" class="pdfSearchBtn" :disabled="searching" @click="runSearch">
          {{ searching ? "搜索中…" : "查找" }}
        </button>
        <span v-if="searchHits.length" class="pdfSearchCount">
          {{ activeHitIndex + 1 }} / {{ searchHits.length }}{{ searchTruncated ? "+" : "" }}
        </span>
        <span v-else-if="searchExecuted" class="pdfSearchCount">无匹配</span>
        <button
          type="button"
          class="pdfSearchBtn"
          :disabled="!searchHits.length"
          @click="stepHit(-1)"
        >
          上一个
        </button>
        <button
          type="button"
          class="pdfSearchBtn"
          :disabled="!searchHits.length"
          @click="stepHit(1)"
        >
          下一个
        </button>
        <button type="button" class="pdfSearchBtn" @click="closeSearchBar">关闭</button>
      </div>

      <div v-if="currentPageSuspectedScan" class="pdfScanBanner" role="status">
        当前页疑似扫描件（可选中文本极少或为空）；如需检索与摘录，可在科研阅读或对话中对其运行 OCR。
      </div>

      <div v-if="needsPassword" class="pdfPasswordPrompt">
        <div class="pdfPasswordCard">
          <h4>此 PDF 已加密</h4>
          <p>密码仅用于本次打开会话的内存解密，不会持久化保存。</p>
          <p v-if="passwordError" class="pdfPasswordErr">{{ passwordError }}</p>
          <div class="pdfPasswordRow">
            <input
              v-model="passwordInput"
              type="password"
              class="pdfPasswordInput"
              placeholder="输入打开密码"
              @keydown.enter.prevent="submitPassword"
            />
            <button type="button" class="pdfPasswordSubmit" :disabled="opening" @click="submitPassword">
              解锁查看
            </button>
          </div>
        </div>
      </div>

      <div v-else-if="loadError" class="pdfErrorState" role="alert">
        <p>{{ loadError }}</p>
        <button type="button" class="pdfRetryBtn" @click="reloadDocument">重试</button>
      </div>

      <div v-else-if="opening && !pages.length" class="pdfEmptyState">
        正在加载 PDF 文档…
      </div>

      <div
        v-else
        ref="scrollHostRef"
        class="pdfScrollViewport"
        :data-quote-kind="quoteSlug ? 'paper' : undefined"
        :data-quote-title="quoteTitle || undefined"
        :data-quote-slug="quoteSlug || undefined"
        @scroll="onScroll"
      >
        <div
          class="pdfPageStack"
          :style="previewZoomRatio !== 1 ? { transform: `scale(${previewZoomRatio})`, transformOrigin: 'top center' } : undefined"
        >
          <pdfPageCanvas
            v-for="meta in renderedPagesList"
            :key="meta.page"
            :sessionId="sessionId"
            :revision="revision"
            :pageMeta="meta"
            :zoom="zoom"
            :tileSize="tileSize"
            :visible="isPageInWindow(meta.page)"
            :tileCache="tileCache"
            :canceller="canceller"
            :highlights="highlightsForPage(meta.page)"
            @gotoPage="goToPage"
          />
        </div>
      </div>
    </div>
  </docShell>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  docShell,
  PageRequestCanceller,
  TileCache,
  computeVisiblePageWindow,
  maxViewportZoom,
  minViewportZoom,
  quantizeZoom,
  zoomDiscreteSteps,
} from "../../core/index";
import { useDocHost } from "../../host";
import {
  DocApiError,
  type DocSource,
  type PdfOutlineNode,
  type PdfOutlineResult,
  type PdfPageMeta,
  type PdfSearchHit,
} from "../../types";
import pdfPageCanvas, { type PageHighlightBox } from "./pdfPageCanvas.vue";
import pdfSidebar from "./pdfSidebar.vue";

const props = withDefaults(
  defineProps<{
    source: DocSource;
    title?: string;
    initialPage?: number;
    defaultSidebarOpen?: boolean;
    quoteTitle?: string;
    quoteSlug?: string;
  }>(),
  {
    title: "",
    initialPage: 1,
    defaultSidebarOpen: false,
    quoteTitle: "",
    quoteSlug: "",
  },
);

const emit = defineEmits<{
  pageChange: [page: number, total: number];
  loaded: [pageCount: number];
}>();

const host = useDocHost();
const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);
const searchShortcut = isLinux ? "Ctrl+F" : "Ctrl/Cmd+F";
const tileCache = new TileCache();
const canceller = new PageRequestCanceller();

const sessionId = ref("");
const revision = ref("");
const tileSize = ref(512);
const pages = ref<PdfPageMeta[]>([]);
const outline = ref<PdfOutlineNode[]>([]);
const currentPage = ref(Math.max(1, props.initialPage));
const zoom = ref(1.0);
const fitWidth = ref(true);
const singlePageMode = ref(false);
const opening = ref(false);
const loadError = ref("");
const needsPassword = ref(false);
const passwordInput = ref("");
const passwordError = ref("");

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

const scrollHostRef = ref<HTMLElement | null>(null);
const visibleWindow = ref({ start: 1, end: 3 });

let openSeq = 0;
let activeOpenAbort: AbortController | null = null;
let detachWheelZoom: (() => void) | null = null;
let zoomSettleTimer: ReturnType<typeof setTimeout> | null = null;
const previewZoomRatio = ref(1);
let resizeObserver: ResizeObserver | null = null;

const pageCount = computed(() => pages.value.length);
const displayTitle = computed(() => {
  if (props.title) return props.title;
  if (props.source.kind === "workspaceFile") {
    return props.source.path.split("/").at(-1) || "PDF 文档";
  }
  return "PDF 文档";
});
const showOpenExternal = computed(() => props.source.kind === "workspaceFile");

const currentPageSuspectedScan = computed(() => {
  const meta = pages.value[currentPage.value - 1];
  return Boolean(meta?.suspectedScan);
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

function computeFitZoom(): number {
  const container = scrollHostRef.value;
  const firstPage = pages.value[currentPage.value - 1] ?? pages.value[0];
  if (!container || !firstPage || firstPage.widthPt <= 0) return 1.0;
  const availWidth = Math.max(240, container.clientWidth - 48);
  return quantizeZoom(availWidth / firstPage.widthPt);
}

function toggleFitWidth() {
  fitWidth.value = !fitWidth.value;
  if (fitWidth.value) {
    zoom.value = computeFitZoom();
  }
}

function stepZoom(delta: 1 | -1) {
  fitWidth.value = false;
  const cur = quantizeZoom(zoom.value);
  const idx = zoomDiscreteSteps.findIndex(s => Math.abs(s - cur) < 0.01);
  const nextIdx = Math.max(0, Math.min(zoomDiscreteSteps.length - 1, (idx === -1 ? 6 : idx) + delta));
  zoom.value = zoomDiscreteSteps[nextIdx] ?? 1.0;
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
  let bestCenterPage = win.firstPage;
  let bestCenterDist = Number.POSITIVE_INFINITY;
  for (let i = 0; i < pageHeights.length; i += 1) {
    const h = pageHeights[i] ?? 0;
    const center = cursor + h / 2;
    const dist = Math.abs(center - viewCenter);
    if (dist < bestCenterDist) {
      bestCenterDist = dist;
      bestCenterPage = i + 1;
    }
    cursor += h + 16;
  }
  if (bestCenterPage !== currentPage.value) {
    currentPage.value = bestCenterPage;
    emit("pageChange", bestCenterPage, total);
  }
  visibleWindow.value = { start: win.prefetchFirst, end: win.prefetchLast };
  canceller.retainRange(win.prefetchFirst, win.prefetchLast);
}

function onScroll() {
  updateVisibleWindow();
}

function goToPage(page: number) {
  const total = pages.value.length;
  if (!total) return;
  const clamped = Math.max(1, Math.min(total, Math.floor(page)));
  currentPage.value = clamped;
  emit("pageChange", clamped, total);
  if (singlePageMode.value) {
    updateVisibleWindow();
    return;
  }
  void nextTick(() => {
    const target = scrollHostRef.value?.querySelector<HTMLElement>(`[data-pdf-page="${clamped}"]`);
    target?.scrollIntoView({ behavior: "auto", block: "start" });
    updateVisibleWindow();
  });
}

function onPageInputChange(event: Event) {
  const val = Number((event.target as HTMLInputElement).value);
  if (Number.isFinite(val)) goToPage(val);
}

function openSearchBar() {
  searchOpen.value = true;
  void nextTick(() => searchInputRef.value?.focus());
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
  const q = searchQuery.value.trim();
  if (!q || !sessionId.value) {
    searchHits.value = [];
    searchExecuted.value = false;
    return;
  }
  searching.value = true;
  try {
    const res = await host.transport.search({
      sessionId: sessionId.value,
      query: q,
      regex: searchRegex.value,
      caseSensitive: searchCaseSensitive.value,
      maxHits: 300,
    });
    searchHits.value = res.hits ?? [];
    searchTruncated.value = Boolean(res.truncated);
    searchExecuted.value = true;
    activeHitIndex.value = 0;
    if (searchHits.value[0]) {
      goToPage(searchHits.value[0].page);
    }
  } catch (err) {
    host.notify(err instanceof Error ? err.message : "PDF 搜索失败", "warning");
  } finally {
    searching.value = false;
  }
}

function runSearchOrNext() {
  if (searchExecuted.value && searchHits.value.length > 0) {
    stepHit(1);
  } else {
    void runSearch();
  }
}

function stepHit(delta: 1 | -1) {
  const len = searchHits.value.length;
  if (!len) return;
  activeHitIndex.value = (activeHitIndex.value + delta + len) % len;
  const hit = searchHits.value[activeHitIndex.value];
  if (hit) goToPage(hit.page);
}

async function onOpenExternal() {
  if (props.source.kind === "workspaceFile") {
    await host.openExternally(props.source.path, props.source.directory);
  }
}

async function closeActiveSession() {
  activeOpenAbort?.abort();
  activeOpenAbort = null;
  canceller.abortAll();
  tileCache.clear();
  const sid = sessionId.value;
  sessionId.value = "";
  if (sid) {
    await host.transport.close(sid, { preview: true, force: true }).catch(() => {});
  }
}

async function openDocument(password?: string) {
  const seq = ++openSeq;
  await closeActiveSession();
  if (seq !== openSeq) return;

  opening.value = true;
  loadError.value = "";
  passwordError.value = "";
  pages.value = [];
  outline.value = [];
  searchHits.value = [];
  searchExecuted.value = false;

  const controller = new AbortController();
  activeOpenAbort = controller;

  try {
    const opened = await host.transport.open(props.source, {
      preview: true,
      signal: controller.signal,
      password,
    });
    if (seq !== openSeq) {
      await host.transport.close(opened.sessionId, { preview: true, force: true }).catch(() => {});
      return;
    }
    needsPassword.value = false;
    passwordInput.value = "";
    sessionId.value = opened.sessionId;
    revision.value = opened.revision;
    tileSize.value = opened.tileSize || 512;

    const [metaRes, outlineRes] = await Promise.all([
      host.transport.readRange<{ pages: PdfPageMeta[] }>(
        { sessionId: opened.sessionId, range: { kind: "pdfPageMeta" } },
        controller.signal,
      ),
      host.transport
        .readRange<PdfOutlineResult>(
          { sessionId: opened.sessionId, range: { kind: "pdfOutline" } },
          controller.signal,
        )
        .catch(() => ({ items: [], pageLabels: [] })),
    ]);
    if (seq !== openSeq) return;

    if (metaRes && !(metaRes instanceof ArrayBuffer) && Array.isArray(metaRes.pages)) {
      pages.value = metaRes.pages;
    }
    if (outlineRes && !(outlineRes instanceof ArrayBuffer) && Array.isArray(outlineRes.items)) {
      outline.value = outlineRes.items;
    }

    const startPage = Math.max(1, Math.min(pages.value.length || 1, props.initialPage));
    currentPage.value = startPage;
    emit("loaded", pages.value.length);

    await nextTick();
    if (fitWidth.value) {
      zoom.value = computeFitZoom();
    }
    if (startPage > 1) {
      goToPage(startPage);
    } else {
      updateVisibleWindow();
    }
  } catch (err) {
    if (seq !== openSeq) return;
    if (err instanceof DocApiError && err.code === "ENCRYPTED") {
      needsPassword.value = true;
      if (password) {
        passwordError.value = err.message || "密码不正确，请重新输入";
      }
      return;
    }
    if ((err as { name?: string })?.name === "AbortError") return;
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
  void openDocument(passwordInput.value);
}

function reloadDocument() {
  void openDocument();
}

watch(
  () => JSON.stringify(props.source),
  () => {
    void openDocument();
  },
  { immediate: true },
);

watch(
  () => props.initialPage,
  next => {
    if (next && next !== currentPage.value && pages.value.length > 0) {
      goToPage(next);
    }
  },
);

watch(scrollHostRef, el => {
  detachWheelZoom?.();
  detachWheelZoom = null;
  if (zoomSettleTimer) {
    clearTimeout(zoomSettleTimer);
    zoomSettleTimer = null;
  }
  previewZoomRatio.value = 1;
  resizeObserver?.disconnect();
  resizeObserver = null;
  if (!el) return;

  const onWheel = (event: WheelEvent) => {
    if (!event.ctrlKey && !event.metaKey) return;
    event.preventDefault();
    fitWidth.value = false;
    const factor = Math.exp(-event.deltaY * 0.0025);
    const desired = Math.min(maxViewportZoom, Math.max(minViewportZoom, zoom.value * previewZoomRatio.value * factor));
    previewZoomRatio.value = desired / zoom.value;
    if (zoomSettleTimer) clearTimeout(zoomSettleTimer);
    zoomSettleTimer = setTimeout(() => {
      zoomSettleTimer = null;
      const target = quantizeZoom(zoom.value * previewZoomRatio.value);
      previewZoomRatio.value = 1;
      zoom.value = target;
      updateVisibleWindow();
    }, 140);
  };
  el.addEventListener("wheel", onWheel, { passive: false });
  detachWheelZoom = () => el.removeEventListener("wheel", onWheel);

  resizeObserver = new ResizeObserver(() => {
    if (fitWidth.value && pages.value.length > 0) {
      zoom.value = computeFitZoom();
    }
    updateVisibleWindow();
  });
  resizeObserver.observe(el);
});

onMounted(() => {
  updateVisibleWindow();
});

onBeforeUnmount(() => {
  openSeq += 1;
  detachWheelZoom?.();
  if (zoomSettleTimer) clearTimeout(zoomSettleTimer);
  resizeObserver?.disconnect();
  void closeActiveSession();
});

defineExpose({
  scrollToPage: goToPage,
  openSearchBar,
});
</script>

<style scoped lang="scss">
.pdfToolbarControls {
  display: inline-flex;
  align-items: center;
  gap: 4px;

  .pdfCtrlBtn {
    height: 26px;
    padding: 0 8px;
    border: 1px solid transparent;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextSecondary);
    font-size: 12px;
    cursor: pointer;

    &:hover:not(:disabled) {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }
    &.active {
      background: var(--uiFillStrong);
      border-color: var(--uiBorderSubtle);
      color: var(--uiTextPrimary);
      font-weight: 500;
    }
    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }
  }

  .pdfPageInput {
    width: 44px;
    height: 24px;
    padding: 0 4px;
    border: 1px solid var(--uiBorderSubtle);
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgSurface);
    color: var(--uiTextPrimary);
    font-size: 12px;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }

  .pdfPageTotal {
    font-size: 12px;
    color: var(--uiTextTertiary);
    font-variant-numeric: tabular-nums;
  }

  .pdfCtrlDivider {
    width: 1px;
    height: 14px;
    margin: 0 4px;
    background: var(--uiBorderSubtle);
  }
}

.pdfViewerBody {
  display: flex;
  flex-direction: column;
  width: 100%;
  height: 100%;
  min-height: 0;
  overflow: hidden;

  .pdfSearchBar {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    padding: 6px 12px;
    border-bottom: 1px solid var(--uiBorderSubtle);
    background: var(--uiBgSurface);

    .pdfSearchInput {
      flex: 1;
      min-width: 160px;
      height: 26px;
      padding: 0 8px;
      border: 1px solid var(--uiBorderSubtle);
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgCanvas);
      color: var(--uiTextPrimary);
      font-size: 12px;
    }
    .pdfSearchOpt {
      display: inline-flex;
      align-items: center;
      gap: 4px;
      font-size: 12px;
      color: var(--uiTextSecondary);
    }
    .pdfSearchBtn {
      height: 26px;
      padding: 0 8px;
      border: 1px solid var(--uiBorderSubtle);
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgCanvas);
      color: var(--uiTextPrimary);
      font-size: 12px;
      cursor: pointer;
      &:disabled {
        opacity: 0.45;
        cursor: not-allowed;
      }
    }
    .pdfSearchCount {
      font-size: 12px;
      color: var(--uiTextTertiary);
      font-variant-numeric: tabular-nums;
    }
  }

  .pdfScanBanner {
    padding: 6px 12px;
    font-size: 12px;
    color: var(--uiWarningText);
    background: var(--uiWarningTint);
    border-bottom: 1px solid var(--uiBorderSubtle);
  }

  .pdfPasswordPrompt,
  .pdfErrorState,
  .pdfEmptyState {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    padding: 24px;
    color: var(--uiTextSecondary);
    font-size: 13px;
  }

  .pdfPasswordCard {
    width: 100%;
    max-width: 360px;
    padding: 20px;
    border: 1px solid var(--uiBorderSubtle);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgSurface);
    display: flex;
    flex-direction: column;
    gap: 10px;

    h4 {
      margin: 0;
      font-size: 15px;
      color: var(--uiTextPrimary);
    }
    p {
      margin: 0;
      font-size: 12px;
      color: var(--uiTextSecondary);
    }
    .pdfPasswordErr {
      color: var(--uiDangerText);
    }
    .pdfPasswordRow {
      display: flex;
      gap: 8px;
      .pdfPasswordInput {
        flex: 1;
        height: 30px;
        padding: 0 8px;
        border: 1px solid var(--uiBorderSubtle);
        border-radius: var(--uiRadiusSm);
        background: var(--uiBgCanvas);
        color: var(--uiTextPrimary);
      }
      .pdfPasswordSubmit {
        height: 30px;
        padding: 0 12px;
        border: none;
        border-radius: var(--uiRadiusSm);
        background: var(--uiAccent);
        color: var(--uiOnAccent);
        font-size: 12px;
        cursor: pointer;
      }
    }
  }

  .pdfRetryBtn {
    height: 30px;
    padding: 0 14px;
    border: 1px solid var(--uiBorderSubtle);
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgSurface);
    color: var(--uiTextPrimary);
    cursor: pointer;
  }

  .pdfScrollViewport {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 20px 16px;
    background: var(--uiBgCanvas);

    .pdfPageStack {
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: 16px;
      margin: 0 auto;
    }
  }
}
</style>
