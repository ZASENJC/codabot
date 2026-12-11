<template>
  <section class="paperInspector" :aria-busy="loading">
    <div v-if="!slug" class="emptyInspector">
      <icon-book :size="36" class="emptyIcon" aria-hidden="true" />
      <p class="emptyTitle">未选择文献</p>
      <p class="emptyDesc">在左栏「文献库」点击任意篇目，即可对照阅读原文 PDF 与转译 Markdown，或触发分页 OCR 与引文滚雪球。</p>
    </div>

    <div v-else-if="loadError" class="errorState" role="alert">
      <icon-alert-circle :size="16" aria-hidden="true" />
      <span>{{ loadError }}</span>
      <actionButton variant="secondary" size="compact" compactTouch @click="loadPaper">重试</actionButton>
    </div>

    <template v-else-if="paper">
      <header class="paperHeader">
        <div class="titleRow">
          <h3 class="paperTitle" :title="paper.title">{{ paper.title }}</h3>
          <button
            type="button"
            class="pinToggleBtn"
            :class="{ pinned: isPinned }"
            :aria-pressed="isPinned"
            @click="emit('togglePin', { kind: 'paper', id: paper.slug, slug: paper.slug, title: paper.title })">
            <icon-pin :size="13" aria-hidden="true" />
            <span>{{ isPinned ? "已固定" : "固定" }}</span>
          </button>
        </div>

        <div class="metaLine">
          <span v-if="paper.authors.length" class="metaAuthors" :title="paper.authors.join(', ')">
            {{ paper.authors.length > 2 ? `${paper.authors[0]} 等` : paper.authors.join(", ") }}
          </span>
          <span v-if="paper.venue" class="metaVenue" :title="paper.venue">{{ paper.venue }}</span>
          <span v-if="paper.year" class="tabularNums">{{ paper.year }}</span>
          <a
            v-if="paper.doi"
            class="doiLink"
            :href="`https://doi.org/${encodeURIComponent(paper.doi)}`"
            :title="`DOI: ${paper.doi}`"
            target="_blank"
            rel="noopener noreferrer">
            <span>DOI</span>
            <icon-external-link :size="11" aria-hidden="true" />
          </a>
          <span class="statusInline" :data-status="paper.parseStatus">
            <span class="statusDot" aria-hidden="true" />
            <span>{{ paper.parseStatus === "ready" ? "已解析" : paper.parseStatus === "ocrRunning" ? "OCR 中" : "仅题录" }}</span>
          </span>
        </div>

        <!-- 紧凑阅读控制条 + 可收起文献工具抽屉 -->
        <div class="readerBar">
          <div class="viewModeSwitch" role="tablist" aria-label="文献阅读模式">
            <button
              v-for="mode in viewModes"
              :key="mode.id"
              type="button"
              class="modeBtn"
              role="tab"
              :aria-selected="viewMode === mode.id"
              @click="viewMode = mode.id">
              {{ mode.label }}
            </button>
          </div>

          <div class="readerBarRight">
            <div v-if="totalPageCount > 0" class="pageControls">
              <button
                type="button"
                class="pageNavBtn"
                :disabled="currentPage <= 1"
                aria-label="上一页"
                @click="jumpToPage(currentPage - 1)">
                <icon-chevron-left :size="13" aria-hidden="true" />
              </button>
              <span class="pageIndicator tabularNums">{{ currentPage }}/{{ totalPageCount }}</span>
              <button
                type="button"
                class="pageNavBtn"
                :disabled="currentPage >= totalPageCount"
                aria-label="下一页"
                @click="jumpToPage(currentPage + 1)">
                <icon-chevron-right :size="13" aria-hidden="true" />
              </button>
            </div>

            <button
              type="button"
              class="toolsToggleBtn"
              :class="{ open: showToolsTray }"
              :aria-expanded="showToolsTray"
              title="引文滚雪球与分页 OCR 工具"
              @click="toolsExpanded = !toolsExpanded">
              <icon-tool :size="13" aria-hidden="true" />
              <span>工具</span>
              <icon-chevron-down :size="12" class="chevronIcon" aria-hidden="true" />
            </button>
          </div>
        </div>

        <transition name="sciPanelDown">
          <div v-if="showToolsTray" class="toolsTray">
            <div class="snowballGroup">
              <actionButton
                variant="secondary"
                size="compact"
                compactTouch
                :loading="snowballLoading === 'citedBy'"
                :disabled="!canSnowball || Boolean(snowballLoading)"
                @click="runSnowball('citedBy')">
                <icon-arrow-up-right v-if="snowballLoading !== 'citedBy'" :size="13" aria-hidden="true" />
                <span>施引文献</span>
              </actionButton>
              <actionButton
                variant="secondary"
                size="compact"
                compactTouch
                :loading="snowballLoading === 'references'"
                :disabled="!canSnowball || Boolean(snowballLoading)"
                @click="runSnowball('references')">
                <icon-git-branch v-if="snowballLoading !== 'references'" :size="13" aria-hidden="true" />
                <span>参考文献</span>
              </actionButton>
              <actionButton
                variant="secondary"
                size="compact"
                compactTouch
                :disabled="!hasPdf"
                @click="emit('openOcrWorkflow', paper.slug)">
                <icon-scan :size="13" aria-hidden="true" />
                <span>审校工作流</span>
              </actionButton>
            </div>

            <div class="ocrGroup">
              <modelSelect
                v-model="visionModelId"
                class="visionModelSelect"
                visionFirst
                showVisionTag
                placeholder="选择视觉模型"
                ariaLabel="选择多模态 OCR 模型"
                :disabled="ocrRunning || !hasPdf" />
              <actionButton
                v-if="!ocrRunning"
                :variant="paper.parseStatus === 'ready' ? 'secondary' : 'ink'"
                size="compact"
                compactTouch
                :disabled="!hasPdf || !visionModelId"
                @click="startOcr">
                <icon-scan :size="13" aria-hidden="true" />
                <span>{{ paper.parseStatus === "ready" ? "重跑 OCR" : "分页 OCR" }}</span>
              </actionButton>
              <actionButton
                v-else
                variant="danger"
                size="compact"
                compactTouch
                @click="cancelOcr">
                <icon-player-stop-filled :size="12" aria-hidden="true" />
                <span>取消</span>
              </actionButton>
            </div>
          </div>
        </transition>

        <transition name="sciPanelDown">
          <div v-if="ocrRunning || ocrProgressText" class="ocrProgressBar" role="status">
            <component :is="spinnerIcon" v-if="ocrRunning" :size="14" class="spin" />
            <span class="tabularNums">{{ ocrProgressText }}</span>
            <div v-if="ocrTotal > 0" class="progressTrack">
              <div class="progressFill" :style="{ width: `${Math.min(100, Math.round((ocrCurrent / ocrTotal) * 100))}%` }" />
            </div>
          </div>
        </transition>

        <!-- 引文滚雪球结果面板 -->
        <transition name="sciPanelDown">
          <div v-if="snowballResults !== null" class="snowballDrawer">
            <div class="snowballHeader">
              <span>{{ snowballDirection === "citedBy" ? "正向施引文献" : "反向参考文献" }} ({{ snowballResults.length }})</span>
              <button type="button" class="closeMiniBtn" aria-label="收起引文结果" @click="snowballResults = null">
                <icon-x :size="14" aria-hidden="true" />
              </button>
            </div>
            <p v-if="!snowballResults.length" class="snowballEmpty">未找到关联引文记录。</p>
            <ul v-else class="snowballList">
              <li v-for="item in snowballResults" :key="item.id" class="snowballItem">
                <div class="snowballInfo">
                  <span class="snowballTitle">{{ item.title }}</span>
                  <span class="snowballMeta">
                    <span v-if="item.authors.length">{{ item.authors[0] }}</span>
                    <span v-if="item.year" class="tabularNums">{{ item.year }}</span>
                    <span v-if="item.citedByCount !== undefined" class="tabularNums">被引 {{ item.citedByCount }}</span>
                  </span>
                </div>
                <actionButton
                  variant="secondary"
                  size="compact"
                  compactTouch
                  :loading="importingSnowballIds.has(item.id)"
                  :disabled="importedSnowballIds.has(item.id)"
                  @click="importSnowballItem(item)">
                  {{ importedSnowballIds.has(item.id) ? "已入库" : "入库" }}
                </actionButton>
              </li>
            </ul>
          </div>
        </transition>
      </header>

      <!-- 并排对照 / 原文 PDF / 转译 Markdown 主区 -->
      <div class="readerContent" :data-mode="viewMode">
        <div v-if="viewMode === 'split' || viewMode === 'pdf'" class="pdfPane">
          <component
            :is="pdfViewerComponent"
            v-if="hasPdf && active !== false && pdfViewerComponent && pdfSource"
            ref="pdfViewerRef"
            :key="`${directory}:${paper.slug}`"
            class="pdfFrame"
            :source="pdfSource"
            :title="paper.title"
            :initialPage="currentPage"
            :quoteTitle="paper.title"
            :quoteSlug="paper.slug"
            @pageChange="onPdfPageChange"
            @loaded="onPdfLoaded" />
          <div v-else-if="hasPdf && active !== false" class="noPdfNotice">
            <p class="emptyDesc">{{ pdfViewerError || "正在加载原生 PDF 阅读器…" }}</p>
          </div>
          <div v-else class="noPdfNotice">
            <icon-file-off :size="28" class="emptyIcon" aria-hidden="true" />
            <p class="emptyTitle">无本地 PDF 副本</p>
            <p class="emptyDesc">可通过本机 Zotero 同步校园网订阅 PDF，或通过「导入本地 PDF」补充全文后再触发 OCR。</p>
          </div>
        </div>

        <div
          v-if="viewMode === 'split' || viewMode === 'markdown'"
          ref="markdownPaneRef"
          class="markdownPane"
          data-quote-kind="paper"
          :data-quote-title="paper.title"
          :data-quote-slug="paper.slug">
          <div v-if="pageChunks.length" class="pageChunkList">
            <section
              v-for="chunk in pageChunks"
              :key="chunk.page"
              :data-paper-page="chunk.page"
              class="pageChunk"
              :class="{ activePage: chunk.page === currentPage }"
              @click="syncPdfPage(chunk.page)">
              <div class="chunkAnchorRow" data-quote-skip>
                <span class="pageAnchorBadge tabularNums">第 {{ chunk.page }} 页</span>
              </div>
              <messageMarkdown :content="chunk.content" :directory="directory" />
            </section>
          </div>
          <div v-else-if="paper.abstractText" class="abstractOnlyBox">
            <h4 class="abstractHeading" data-quote-skip>题录摘要</h4>
            <messageMarkdown :content="paper.abstractText" :directory="directory" />
          </div>
          <div v-else class="noMarkdownNotice" data-quote-skip>
            <p class="emptyTitle">尚未生成转译 Markdown</p>
            <p class="emptyDesc">请在上方选择多模态视觉模型并点击「运行分页 OCR」转写原文公式与表格。</p>
          </div>
        </div>
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch, type Component } from "vue";
import { loadDocViewer, type DocSource } from "@coda/doc-editors";
import {
  IconAlertCircle,
  IconArrowUpRight,
  IconBook,
  IconChevronDown,
  IconChevronLeft,
  IconChevronRight,
  IconExternalLink,
  IconFileOff,
  IconGitBranch,
  IconPin,
  IconPlayerStopFilled,
  IconScan,
  IconTool,
  IconX,
} from "@tabler/icons-vue";
import {
  isAbortError,
  scienceApi,
  scienceErrorMessage,
  type PinnedReference,
  type PublicLiteratureItem,
  type SciencePaper,
} from "../../api";
import { parsePaperPages } from "../../format";
import { useScienceHost } from "../../host";
import modelSelect from "../modelSelect.vue";

const {
  availableModels,
  defaultModelId,
  toast,
  components: { spinnerIcon, actionButton, messageMarkdown },
} = useScienceHost();

const props = defineProps<{
  directory: string;
  slug: string | null;
  active?: boolean;
  pinnedRefs: readonly PinnedReference[];
}>();

const emit = defineEmits<{
  togglePin: [refItem: PinnedReference];
  openOcrWorkflow: [slug: string];
  treeRefresh: [];
}>();

type ViewMode = "split" | "pdf" | "markdown";
const viewModes: readonly { id: ViewMode; label: string }[] = [
  { id: "split", label: "对照" },
  { id: "pdf", label: "PDF" },
  { id: "markdown", label: "Markdown" },
];

const loading = ref(false);
const loadError = ref("");
const paper = ref<SciencePaper | null>(null);
const fulltext = ref("");
const hasPdf = ref(false);
const viewMode = ref<ViewMode>("split");
const currentPage = ref(1);
let pendingPage: number | null = null;
const markdownPaneRef = ref<HTMLElement>();
const pdfViewerRef = ref<{ scrollToPage?: (page: number) => void } | null>(null);
const pdfViewerComponent = shallowRef<Component | null>(null);
const pdfViewerError = ref("");
const pdfLoadedPages = ref(0);
const toolsExpanded = ref(false);

const visionModelId = ref("");
const ocrRunning = ref(false);
const ocrCurrent = ref(0);
const ocrTotal = ref(0);
const ocrProgressText = ref("");
let ocrController: AbortController | undefined;
let loadController: AbortController | undefined;

const showToolsTray = computed(() =>
  toolsExpanded.value || ocrRunning.value || paper.value?.parseStatus === "metadataOnly",
);

const snowballLoading = ref<"citedBy" | "references" | null>(null);
const snowballDirection = ref<"citedBy" | "references">("citedBy");
const snowballResults = ref<PublicLiteratureItem[] | null>(null);
const importingSnowballIds = ref(new Set<string>());
const importedSnowballIds = ref(new Set<string>());

const visionModels = computed(() =>
  [...availableModels.value].sort((a, b) => Number(Boolean(b.supportsVision)) - Number(Boolean(a.supportsVision))),
);

const isPinned = computed(() =>
  Boolean(props.slug && props.pinnedRefs.some(item => item.kind === "paper" && item.id === props.slug)),
);

const canSnowball = computed(() => Boolean(paper.value?.doi || paper.value?.openAlexId || paper.value?.slug));
const pageChunks = computed(() => parsePaperPages(fulltext.value));
const totalPageCount = computed(() => {
  const maxAnchor = pageChunks.value.reduce((acc, item) => Math.max(acc, item.page), 0);
  return Math.max(paper.value?.pageCount ?? 0, pdfLoadedPages.value, maxAnchor);
});
const pdfSource = computed<DocSource | null>(() => {
  const activeSlug = paper.value?.slug;
  if (!activeSlug || activeSlug !== props.slug) return null;
  return { kind: "sciencePaper", directory: props.directory, slug: activeSlug };
});

onMounted(() => {
  void loadDocViewer()
    .then(mod => {
      pdfViewerComponent.value = mod.pdfViewer;
    })
    .catch(err => {
      pdfViewerError.value = err instanceof Error ? err.message : "加载 PDF 阅读器失败";
    });
});

watch(
  visionModels,
  list => {
    if (visionModelId.value && list.some(item => item.id === visionModelId.value)) return;
    const preferred = list.find(item => item.supportsVision) ?? list.find(item => item.id === defaultModelId.value) ?? list[0];
    visionModelId.value = preferred?.id ?? "";
  },
  { immediate: true },
);

watch(
  () => [props.directory, props.slug] as const,
  ([, nextSlug]) => {
    snowballResults.value = null;
    ocrProgressText.value = "";
    toolsExpanded.value = false;
    currentPage.value = 1;
    pdfLoadedPages.value = 0;
    if (nextSlug) void loadPaper();
    else {
      paper.value = null;
      fulltext.value = "";
      hasPdf.value = false;
    }
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  loadController?.abort();
  ocrController?.abort();
});

async function loadPaper() {
  if (!props.slug || props.directory.startsWith("guidePreview://")) return;
  loadController?.abort();
  loadController = new AbortController();
  loading.value = true;
  loadError.value = "";
  try {
    const detail = await scienceApi.getPaperDetail(props.directory, props.slug, loadController.signal);
    paper.value = detail.paper;
    fulltext.value = detail.fulltext ?? "";
    hasPdf.value = detail.hasPdf;
    if (detail.paper.ocrProgress) {
      ocrCurrent.value = detail.paper.ocrProgress.currentPage;
      ocrTotal.value = detail.paper.ocrProgress.totalPages;
      ocrRunning.value = detail.paper.ocrProgress.status === "running";
      if (ocrRunning.value) {
        ocrProgressText.value = `正在 OCR 第 ${ocrCurrent.value} / ${ocrTotal.value} 页…`;
      }
    } else {
      ocrRunning.value = false;
    }
    if (pendingPage && pendingPage > 0) {
      const targetPage = pendingPage;
      pendingPage = null;
      jumpToPage(targetPage);
    }
  } catch (error) {
    if (isAbortError(error)) return;
    loadError.value = scienceErrorMessage(error, "读取文献详情失败");
  } finally {
    loading.value = false;
  }
}

function onPdfLoaded(count: number) {
  pdfLoadedPages.value = count;
}

function onPdfPageChange(page: number, total: number) {
  if (total > 0) pdfLoadedPages.value = total;
  if (page >= 1 && page !== currentPage.value) {
    currentPage.value = page;
  }
}

function syncPdfPage(page: number) {
  if (page < 1) return;
  currentPage.value = page;
  pdfViewerRef.value?.scrollToPage?.(page);
}

function jumpToPage(page: number) {
  if (page < 1 || (totalPageCount.value > 0 && page > totalPageCount.value)) return;
  currentPage.value = page;
  pdfViewerRef.value?.scrollToPage?.(page);
  void nextTick(() => {
    const target = markdownPaneRef.value?.querySelector<HTMLElement>(`[data-paper-page="${page}"]`);
    target?.scrollIntoView({ behavior: "smooth", block: "start" });
  });
}

async function runSnowball(direction: "citedBy" | "references") {
  if (!paper.value || snowballLoading.value) return;
  snowballLoading.value = direction;
  snowballDirection.value = direction;
  try {
    const res = await scienceApi.snowballLiterature(
      {
        directory: props.directory,
        paperSlug: paper.value.slug,
        doi: paper.value.doi,
        openAlexId: paper.value.openAlexId,
        direction,
      },
      loadController?.signal,
    );
    snowballResults.value = res.items;
  } catch (error) {
    toast.error(scienceErrorMessage(error, "引文滚雪球查询失败"));
  } finally {
    snowballLoading.value = null;
  }
}

async function importSnowballItem(item: PublicLiteratureItem) {
  if (importingSnowballIds.value.has(item.id)) return;
  importingSnowballIds.value.add(item.id);
  try {
    await scienceApi.importLiterature({
      directory: props.directory,
      source: "public",
      item,
      runOcr: false,
    });
    importedSnowballIds.value.add(item.id);
    toast.success("已入库关联文献");
    emit("treeRefresh");
  } catch (error) {
    toast.error(scienceErrorMessage(error, "入库关联文献失败"));
  } finally {
    importingSnowballIds.value.delete(item.id);
  }
}

async function startOcr() {
  if (!paper.value || !visionModelId.value || ocrRunning.value) return;
  ocrController?.abort();
  ocrController = new AbortController();
  ocrRunning.value = true;
  ocrCurrent.value = 0;
  ocrTotal.value = paper.value.pageCount ?? 0;
  ocrProgressText.value = "正在栅格化 PDF 并调度视觉模型分页转写…";

  try {
    const stream = scienceApi.streamPaperOcr(
      {
        directory: props.directory,
        slug: paper.value.slug,
        visionModelId: visionModelId.value,
      },
      ocrController.signal,
    );
    for await (const event of stream) {
      if (event.type === "progress") {
        ocrCurrent.value = event.currentPage;
        ocrTotal.value = event.totalPages;
        ocrProgressText.value = `正在转写第 ${event.currentPage} / ${event.totalPages} 页…`;
      } else if (event.type === "pageDone") {
        ocrCurrent.value = event.page;
        ocrTotal.value = event.totalPages;
        ocrProgressText.value = `已完成第 ${event.page} / ${event.totalPages} 页`;
        if (event.markdownSnippet) {
          fulltext.value = fulltext.value
            ? `${fulltext.value}\n\n<!-- page: ${event.page} -->\n${event.markdownSnippet}`
            : `<!-- page: ${event.page} -->\n${event.markdownSnippet}`;
        }
      } else if (event.type === "done") {
        if (event.fulltext) fulltext.value = event.fulltext;
        ocrProgressText.value = event.cancelled ? "已取消 OCR" : "分页转译完成";
      }
    }
    await loadPaper();
    emit("treeRefresh");
    toast.success("文献分页 OCR 已完成");
  } catch (error) {
    if ((error as { name?: string })?.name === "AbortError") {
      ocrProgressText.value = "已停止 OCR";
    } else {
      const msg = scienceErrorMessage(error, "分页 OCR 执行失败");
      ocrProgressText.value = msg;
      toast.error(msg);
    }
  } finally {
    ocrRunning.value = false;
  }
}

async function cancelOcr() {
  ocrController?.abort();
  if (!paper.value) return;
  await scienceApi.cancelPaperOcr(props.directory, paper.value.slug).catch(() => {});
  ocrRunning.value = false;
  ocrProgressText.value = "已取消 OCR";
}

function openPage(page?: number) {
  if (!page || page < 1) return;
  if (paper.value && !loading.value) {
    jumpToPage(page);
  } else {
    pendingPage = page;
  }
}

defineExpose({
  openPage,
});
</script>

<style scoped lang="scss">
.paperInspector {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  container-type: inline-size;
  container-name: paperInspector;

  .emptyInspector,
  .noPdfNotice,
  .noMarkdownNotice {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    flex: 1;
    padding: var(--uiSpace32) var(--uiSpace20);
    text-align: center;

    .emptyIcon { color: var(--uiTextTertiary); margin-bottom: var(--uiSpace12); }
    .emptyTitle { margin: 0 0 var(--uiSpace6); font-size: var(--uiFontTitleSm); font-weight: 600; }
    .emptyDesc { margin: 0; max-width: 340px; color: var(--uiTextTertiary); font-size: var(--uiFontBodySm); line-height: var(--uiLineBodySm); }
  }

  .errorState {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    margin: var(--uiSpace16);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontBodySm);
  }

  .paperHeader {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    flex-shrink: 0;
    padding: var(--uiSpace8) var(--uiSpace16) var(--uiSpace10);

    .titleRow {
      display: flex;
      align-items: flex-start;
      justify-content: space-between;
      gap: var(--uiSpace8);

      .paperTitle {
        margin: 0;
        display: -webkit-box;
        -webkit-line-clamp: 2;
        -webkit-box-orient: vertical;
        overflow: hidden;
        font-family: var(--uiFontSerif);
        font-size: var(--uiFontTitle);
        line-height: var(--uiLineTitle);
        font-weight: 600;
        letter-spacing: -0.012em;
        text-wrap: balance;
      }

      .pinToggleBtn {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        flex-shrink: 0;
        height: 24px;
        padding: 0 var(--uiSpace8);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        font-weight: 500;
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
        &.pinned { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
      }
    }

    .metaLine {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace4) var(--uiSpace8);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);

      .tabularNums { font-variant-numeric: tabular-nums; }

      .metaAuthors,
      .metaVenue {
        max-width: 180px;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .doiLink {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace2);
        color: var(--uiBrandText);
        text-decoration: none;
        &:hover { text-decoration: underline; }
      }

      .statusInline {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        font-weight: 500;

        .statusDot {
          width: 6px;
          height: 6px;
          border-radius: var(--uiRadiusFull);
        }

        &[data-status="ready"] {
          color: var(--uiSuccessText);
          .statusDot { background: var(--uiSuccessIcon); }
        }
        &[data-status="ocrRunning"] {
          color: var(--uiInfoText);
          .statusDot { background: var(--uiInfoIcon); }
        }
        &[data-status="metadataOnly"] {
          color: var(--uiWarningText);
          .statusDot { background: var(--uiWarningIcon); }
        }
      }
    }

    .readerBar {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace6);

      .viewModeSwitch {
        display: inline-flex;
        gap: var(--uiSpace2);
        padding: var(--uiSpace2);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillSubtle);

        .modeBtn {
          height: 24px;
          padding: 0 var(--uiSpace10);
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          font-weight: 500;
          cursor: pointer;
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover { color: var(--uiTextPrimary); }
          &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
          &[aria-selected="true"] {
            background: var(--uiBgElevated);
            box-shadow: var(--uiShadowFloat);
            color: var(--uiTextPrimary);
          }
        }
      }

      .readerBarRight {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);

        .pageControls {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace2);

          .pageNavBtn {
            display: grid;
            place-items: center;
            width: 24px;
            height: 24px;
            border: 0;
            border-radius: var(--uiRadiusFull);
            background: transparent;
            color: var(--uiTextSecondary);
            cursor: pointer;
            transition:
              background-color var(--uiDurationFast) var(--uiEaseStandard),
              color var(--uiDurationFast) var(--uiEaseStandard),
              transform var(--uiDurationInstant) var(--uiEaseStandard);

            &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
            &:active:not(:disabled) { transform: scale(0.94); }
            &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
            &:disabled { opacity: 0.35; cursor: not-allowed; }
          }

          .pageIndicator {
            padding: 0 var(--uiSpace4);
            color: var(--uiTextSecondary);
            font-size: var(--uiFontCaption);
            font-variant-numeric: tabular-nums;
          }
        }

        .toolsToggleBtn {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          height: 26px;
          padding: 0 var(--uiSpace8);
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillSubtle);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          font-weight: 500;
          cursor: pointer;
          transition:
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            color var(--uiDurationFast) var(--uiEaseStandard),
            transform var(--uiDurationInstant) var(--uiEaseStandard);

          .chevronIcon {
            transition: transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);
          }

          &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
          &:active { transform: scale(0.96); }
          &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
          &.open {
            background: var(--uiFillDefault);
            color: var(--uiTextPrimary);

            .chevronIcon {
              transform: rotate(180deg);
            }
          }
        }
      }
    }

    .toolsTray {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace8);
      padding: var(--uiSpace10) var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);

      .snowballGroup,
      .ocrGroup {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: var(--uiSpace6);
      }

      .visionModelSelect {
        flex: 1 1 160px;
        min-width: 140px;
      }
    }

    .ocrProgressBar {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      padding: var(--uiSpace6) var(--uiSpace8);
      border-radius: var(--uiRadiusSm);
      background: var(--uiInfoTint);
      color: var(--uiInfoText);
      font-size: var(--uiFontCaption);

      .tabularNums { font-variant-numeric: tabular-nums; }

      .progressTrack {
        flex: 1;
        height: 4px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillStrong);
        overflow: hidden;

        .progressFill {
          height: 100%;
          border-radius: var(--uiRadiusFull);
          background: var(--uiAccent);
          transition: width var(--uiDurationBase) var(--uiEaseStandard);
        }
      }
    }

    .snowballDrawer {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace6);
      padding: var(--uiSpace8);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);

      .snowballHeader {
        display: flex;
        align-items: center;
        justify-content: space-between;
        font-size: var(--uiFontLabel);
        font-weight: 600;

        .closeMiniBtn {
          display: grid;
          place-items: center;
          width: 22px;
          height: 22px;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextTertiary);
          cursor: pointer;
          &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
        }
      }

      .snowballEmpty {
        margin: 0;
        color: var(--uiTextTertiary);
        font-size: var(--uiFontLabel);
      }

      .snowballList {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace8);
        max-height: 180px;
        overflow-y: auto;
        margin: 0;
        padding: 0;
        list-style: none;

        .snowballItem {
          display: flex;
          align-items: center;
          justify-content: space-between;
          gap: var(--uiSpace8);
          padding: var(--uiSpace8) var(--uiSpace10);
          border-radius: var(--uiRadiusMd);
          background: var(--uiBgNode);
          box-shadow: none;

          .snowballInfo {
            display: flex;
            flex-direction: column;
            min-width: 0;

            .snowballTitle {
              font-size: var(--uiFontLabel);
              font-weight: 500;
              overflow: hidden;
              text-overflow: ellipsis;
              white-space: nowrap;
            }

            .snowballMeta {
              display: flex;
              gap: var(--uiSpace6);
              color: var(--uiTextTertiary);
              font-size: var(--uiFontCaption);
            }
          }
        }
      }
    }
  }

  .readerContent {
    display: flex;
    flex: 1;
    min-height: 0;
    overflow: hidden;
    border-top: 1px solid var(--uiBorderSubtle);

    &[data-mode="split"] {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));

      .pdfPane {
        border-right: 1px solid var(--uiBorderSubtle);
      }
    }

    .pdfPane {
      flex: 1;
      min-width: 0;
      min-height: 0;
      display: flex;
      background: transparent;
      overflow: hidden;

      .pdfFrame {
        flex-shrink: 0;
        width: 100%;
        height: 100%;
        border: 0;
      }
    }

    .markdownPane {
      flex: 1;
      min-width: 0;
      min-height: 0;
      overflow-y: auto;
      padding: var(--uiSpace12) var(--uiSpace16) var(--uiSpace20);
      background: transparent;

      .pageChunkList {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace12);
      }

      .pageChunk {
        padding: var(--uiSpace12) var(--uiSpace16);
        border-radius: var(--uiRadiusMd);
        background: var(--uiBgNode);
        box-shadow: none;
        font-size: var(--uiFontBody);
        line-height: var(--uiLineBody);
        text-wrap: pretty;
        text-autospace: normal;
        content-visibility: auto;
        contain-intrinsic-size: auto 260px;
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        :deep(h1),
        :deep(h2) {
          font-family: var(--uiFontSerif);
          font-weight: 600;
          letter-spacing: -0.012em;
          margin: var(--uiSpace10) 0 var(--uiSpace6);
        }

        :deep(h1) { font-size: var(--uiFontTitle); line-height: var(--uiLineTitle); }
        :deep(h2) { font-size: var(--uiFontTitleSm); line-height: var(--uiLineTitleSm); }

        :deep(h3),
        :deep(h4) {
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
          font-weight: 600;
          margin: var(--uiSpace8) 0 var(--uiSpace4);
        }

        :deep(table) {
          width: 100%;
          border-collapse: collapse;
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);
        }

        &.activePage {
          background: var(--uiBgElevated);
          box-shadow: var(--uiShadowFloat);

          .pageAnchorBadge {
            background: var(--uiBrandTint);
            color: var(--uiBrandText);
            font-weight: 600;
          }
        }

        .chunkAnchorRow {
          margin-bottom: var(--uiSpace8);

          .pageAnchorBadge {
            display: inline-block;
            padding: var(--uiSpace2) var(--uiSpace8);
            border-radius: var(--uiRadiusFull);
            background: var(--uiFillDefault);
            color: var(--uiTextSecondary);
            font-size: var(--uiFontCaption);
            line-height: var(--uiLineCaption);
            font-variant-numeric: tabular-nums;
          }
        }
      }

      .abstractOnlyBox {
        padding: var(--uiSpace16);
        border-radius: var(--uiRadiusMd);
        background: var(--uiBgNode);
        box-shadow: none;
        font-size: var(--uiFontProse);
        line-height: var(--uiLineProse);
        text-wrap: pretty;
        text-autospace: normal;

        .abstractHeading {
          margin: 0 0 var(--uiSpace8);
          font-family: var(--uiFontSerif);
          font-size: var(--uiFontTitleSm);
          line-height: var(--uiLineTitleSm);
          font-weight: 600;
        }
      }
    }
  }
}

.spin {
  animation: scienceSpin 1s linear infinite;
}

@keyframes scienceSpin {
  to { transform: rotate(360deg); }
}

@container paperInspector (max-width: 560px) {
  .paperInspector .readerContent[data-mode="split"] {
    grid-template-columns: 1fr;
    grid-template-rows: minmax(0, 1fr) minmax(0, 1fr);

    .pdfPane {
      border-right: 0;
      border-bottom: 1px solid var(--uiBorderDefault);
    }
  }
}

@media (max-width: 900px) {
  .paperInspector .readerContent[data-mode="split"] {
    grid-template-columns: 1fr;
    grid-template-rows: minmax(0, 1fr) minmax(0, 1fr);

    .pdfPane {
      border-right: 0;
      border-bottom: 1px solid var(--uiBorderDefault);
    }
  }
}

@media (prefers-reduced-motion: reduce) {
  .spin { animation: none; }
}
</style>
