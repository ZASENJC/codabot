<template>
  <docShell
    :title="displayTitle"
    :readOnly="true"
    :showUndoRedo="false"
    :showSave="false"
    :showZoom="true"
    :showOpenExternal="source.kind === 'workspaceFile'"
    :zoom="zoom"
    :defaultLeftOpen="!narrowScreen"
    @search="focusSearch"
    @zoomIn="stepZoom(1)"
    @zoomOut="stepZoom(-1)"
    @openExternal="openExternal"
  >
    <template #toolbarCenter>
      <div class="pptViewerBar">
        <span class="formatBadge">{{ formatBadge }}</span>
        <button
          type="button"
          class="pvBtn iconOnly"
          :disabled="currentPage <= 1"
          title="上一页"
          @click="goToSlide(currentPage - 1)"
        >
          <icon-chevron-left :size="15" />
        </button>
        <span class="pageCounter">{{ currentPage }} / {{ totalSlides }}</span>
        <button
          type="button"
          class="pvBtn iconOnly"
          :disabled="currentPage >= totalSlides"
          title="下一页"
          @click="goToSlide(currentPage + 1)"
        >
          <icon-chevron-right :size="15" />
        </button>

        <span class="barSep" aria-hidden="true" />

        <div class="searchBox">
          <icon-search :size="14" class="searchIcon" aria-hidden="true" />
          <input
            ref="searchInputRef"
            v-model="searchQuery"
            type="search"
            class="searchInput"
            placeholder="搜索幻灯片或备注…"
            aria-label="搜索演示文稿"
            @keydown.enter.prevent="runSearch"
          />
          <template v-if="searchHits.length > 0">
            <span class="hitCount">{{ activeHitIndex + 1 }}/{{ searchHits.length }}</span>
            <button type="button" class="pvBtn miniBtn" title="下一处匹配" @click="stepSearchHit(1)">
              <icon-chevron-down :size="13" />
            </button>
          </template>
        </div>

        <span class="barSep" aria-hidden="true" />

        <button
          type="button"
          class="pvBtn accentBtn"
          :disabled="!sessionId || totalSlides === 0"
          title="全屏放映"
          @click="slideshowOpen = true"
        >
          <icon-player-play :size="14" />
          <span>放映</span>
        </button>
        <button
          v-if="canExportPdf"
          type="button"
          class="pvBtn"
          :disabled="exporting || !sessionId"
          title="导出为 PDF"
          @click="exportAs('pdf')"
        >
          <icon-file-type-pdf :size="15" />
          <span>导出 PDF</span>
        </button>
        <button
          v-if="isLegacyReadOnly || isTemplate"
          type="button"
          class="pvBtn"
          :disabled="exporting || !sessionId"
          :title="isLegacyReadOnly ? '升级导出为可编辑 .pptx 副本' : '按模板导出 .pptx 副本'"
          @click="exportAs('pptx')"
        >
          <icon-file-export :size="15" />
          <span>{{ isLegacyReadOnly ? "升级 .pptx" : "导出 .pptx" }}</span>
        </button>
      </div>
    </template>

    <template #leftSidebar>
      <div class="thumbRail">
        <div class="railHeader">
          <span>幻灯片（{{ totalSlides }}）</span>
        </div>
        <div class="thumbList">
          <button
            v-for="slide in slides"
            :key="slide.slideId"
            type="button"
            class="thumbItem"
            :class="{
              active: slide.index + 1 === currentPage,
              hasHit: hitSlideIndices.has(slide.index),
            }"
            @click="goToSlide(slide.index + 1)"
          >
            <div class="thumbFrame" :style="thumbAspectStyle">
              <img
                v-if="thumbUrls[slide.slideId]"
                :src="thumbUrls[slide.slideId]"
                class="thumbImg"
                :alt="`第 ${slide.index + 1} 页缩略图`"
              />
              <span v-else class="thumbPlaceholder">{{ slide.index + 1 }}</span>
            </div>
            <div class="thumbMeta">
              <span class="thumbIndex">{{ slide.index + 1 }}</span>
              <span class="thumbTitle">{{ slide.titlePreview || `幻灯片 ${slide.index + 1}` }}</span>
              <icon-notes v-if="slide.hasNotes" :size="12" class="metaIcon" title="含演讲者备注" />
              <icon-sparkles
                v-if="slide.hasPreservedAnimations"
                :size="12"
                class="metaIcon"
                title="含原生动画/切换"
              />
            </div>
          </button>
        </div>
      </div>
    </template>

    <div class="pptViewerStage">
      <div v-if="loadError" class="viewerState" role="alert">
        <p>{{ loadError }}</p>
        <button type="button" class="pvBtn" @click="openAndLoad">重试</button>
      </div>
      <div v-else-if="loading && !presentation" class="viewerState">正在打开演示文稿…</div>
      <template v-else-if="presentation">
        <div v-if="isLegacyReadOnly" class="viewerBanner warning" role="note">
          <icon-info-circle :size="15" aria-hidden="true" />
          <span>{{ formatBadge }} 为只读兼容格式，当前展示提取的大纲页面，可点击顶栏「升级 .pptx」生成可编辑副本。</span>
        </div>
        <div v-else-if="isTemplate" class="viewerBanner info" role="note">
          <icon-info-circle :size="15" aria-hidden="true" />
          <span>当前为 PowerPoint 模板文件（.potx），可预览版式或导出为新的 .pptx 副本。</span>
        </div>

        <div ref="stageScrollRef" class="stageScroll">
          <div class="slideViewport" :style="slideBoxStyle">
            <canvas ref="stageCanvasRef" class="stageCanvas" />
            <div v-if="renderingSlide && !stageHasImage" class="stageLoading">正在渲染第 {{ currentPage }} 页…</div>
          </div>
        </div>

        <section class="notesDrawer" :class="{ collapsed: !notesOpen }">
          <button
            type="button"
            class="notesToggle"
            :aria-expanded="notesOpen"
            @click="notesOpen = !notesOpen"
          >
            <icon-notes :size="14" aria-hidden="true" />
            <span>演讲者备注</span>
            <span v-if="currentSlideNotes" class="notesPreviewInline">{{ currentSlideNotes }}</span>
            <icon-chevron-down v-if="notesOpen" :size="14" class="notesChevron" />
            <icon-chevron-up v-else :size="14" class="notesChevron" />
          </button>
          <div v-if="notesOpen" class="notesContent">
            {{ currentSlideNotes || "当前幻灯片无演讲者备注" }}
          </div>
        </section>
      </template>

      <pptSlideshow
        v-if="sessionId && presentation"
        :open="slideshowOpen"
        :sessionId="sessionId"
        :totalSlides="totalSlides"
        :initialPage="currentPage"
        :slideWidthEmu="presentation.slideWidthEmu"
        :slideHeightEmu="presentation.slideHeightEmu"
        :revisionTag="revision"
        @close="slideshowOpen = false"
        @pageChange="p => goToSlide(p)"
      />
    </div>
  </docShell>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, reactive, ref, watch } from "vue";
import {
  IconChevronDown,
  IconChevronLeft,
  IconChevronRight,
  IconChevronUp,
  IconFileExport,
  IconFileTypePdf,
  IconInfoCircle,
  IconNotes,
  IconPlayerPlay,
  IconSearch,
  IconSparkles,
} from "@tabler/icons-vue";
import { docShell } from "../../core/index";
import { hasDocHost, useDocHost } from "../../host";
import type {
  DocSource,
  PptPresentationIr,
  PptSearchHit,
  PptSlideIr,
} from "../../types";
import pptSlideshow from "./pptSlideshow.vue";

const props = withDefaults(
  defineProps<{
    source: DocSource;
    title?: string;
    initialPage?: number;
  }>(),
  {
    title: "",
    initialPage: 1,
  },
);

const emit = defineEmits<{
  pageChange: [page: number, total: number];
  loaded: [slideCount: number];
}>();

const host = useDocHost();
const narrowScreen = computed(() => (hasDocHost() ? host.viewport.narrowScreen.value : false));

const sessionId = ref("");
const revision = ref("");
const canExport = ref<string[]>([]);
const presentation = ref<PptPresentationIr | null>(null);
const currentPage = ref(1);
const currentSlideNotes = ref("");
const zoom = ref(1);
const loading = ref(false);
const renderingSlide = ref(false);
const stageHasImage = ref(false);
const loadError = ref("");
const exporting = ref(false);
const notesOpen = ref(false);
const slideshowOpen = ref(false);

const searchInputRef = ref<HTMLInputElement | null>(null);
const stageScrollRef = ref<HTMLElement | null>(null);
const stageCanvasRef = ref<HTMLCanvasElement | null>(null);
const searchQuery = ref("");
const searchHits = ref<PptSearchHit[]>([]);
const activeHitIndex = ref(0);

const thumbUrls = reactive<Record<number, string>>({});

let sessionAbort: AbortController | null = null;
let renderAbort: AbortController | null = null;
let thumbAbort: AbortController | null = null;
let openSeq = 0;
let unmounted = false;

const slides = computed(() => presentation.value?.slides ?? []);
const totalSlides = computed(() => slides.value.length);
const isLegacyReadOnly = computed(() => Boolean(presentation.value?.isLegacyReadOnly));
const isTemplate = computed(() => Boolean(presentation.value?.isTemplate));
const canExportPdf = computed(() => canExport.value.includes("pdf"));

const formatBadge = computed(() => (presentation.value?.format || "pptx").toUpperCase());

const displayTitle = computed(() => {
  if (props.title) return props.title;
  if (props.source.kind === "workspaceFile") {
    return props.source.path.split(/[\\/]/).filter(Boolean).at(-1) || "演示文稿";
  }
  return "演示文稿";
});

const hitSlideIndices = computed(() => new Set(searchHits.value.map(h => h.slideIndex)));

const thumbAspectStyle = computed(() => {
  const w = Math.max(1, presentation.value?.slideWidthEmu ?? 12_192_000);
  const h = Math.max(1, presentation.value?.slideHeightEmu ?? 6_858_000);
  return { aspectRatio: `${w} / ${h}` };
});

const slideBoxStyle = computed(() => {
  const wEmu = Math.max(1, presentation.value?.slideWidthEmu ?? 12_192_000);
  const hEmu = Math.max(1, presentation.value?.slideHeightEmu ?? 6_858_000);
  const baseW = 860;
  const wPx = Math.round(baseW * zoom.value);
  const hPx = Math.round((wPx * hEmu) / wEmu);
  return {
    width: `${wPx}px`,
    height: `${hPx}px`,
  };
});

function revokeAllThumbs() {
  for (const key of Object.keys(thumbUrls)) {
    const id = Number(key);
    const url = thumbUrls[id];
    if (url) URL.revokeObjectURL(url);
    delete thumbUrls[id];
  }
}

async function closeCurrentSession() {
  const sid = sessionId.value;
  sessionId.value = "";
  if (sid) {
    await host.transport.close(sid, { preview: true, force: true }).catch(() => {});
  }
}

async function openAndLoad() {
  const seq = ++openSeq;
  sessionAbort?.abort();
  renderAbort?.abort();
  thumbAbort?.abort();
  const controller = new AbortController();
  sessionAbort = controller;
  revokeAllThumbs();
  await closeCurrentSession();
  if (unmounted || seq !== openSeq || controller.signal.aborted) return;

  loading.value = true;
  loadError.value = "";
  presentation.value = null;
  searchHits.value = [];

  try {
    const opened = await host.transport.open(props.source, { signal: controller.signal, preview: true });
    if (unmounted || seq !== openSeq || controller.signal.aborted) {
      await host.transport.close(opened.sessionId, { preview: true, force: true }).catch(() => {});
      return;
    }
    sessionId.value = opened.sessionId;
    revision.value = opened.revision;
    canExport.value = opened.capabilities.canExport ?? [];

    const meta = (await host.transport.readRange<PptPresentationIr>(
      { sessionId: opened.sessionId, range: { section: "meta" } },
      controller.signal,
    )) as PptPresentationIr;
    if (unmounted || seq !== openSeq || controller.signal.aborted) return;

    presentation.value = meta;
    emit("loaded", meta.slides.length);

    const startPage = Math.min(Math.max(1, props.initialPage), Math.max(1, meta.slides.length));
    await nextTick();
    if (unmounted || seq !== openSeq || controller.signal.aborted) return;
    fitSlideToViewport();
    await nextTick();
    if (unmounted || seq !== openSeq || controller.signal.aborted) return;
    if (meta.slides.length > 0) {
      await goToSlide(startPage);
      void loadThumbnails(opened.sessionId, meta);
    }
  } catch (err) {
    if (unmounted || seq !== openSeq || controller.signal.aborted) return;
    loadError.value = err instanceof Error ? err.message : "打开演示文稿失败";
  } finally {
    if (!unmounted && seq === openSeq && !controller.signal.aborted) loading.value = false;
  }
}

async function loadThumbnails(sid: string, meta: PptPresentationIr) {
  thumbAbort?.abort();
  const controller = new AbortController();
  thumbAbort = controller;
  // 顺序限流渲染缩略图（避免首屏瞬时打满子进程）
  const maxInitial = Math.min(meta.slides.length, 40);
  for (let i = 0; i < maxInitial; i += 1) {
    if (controller.signal.aborted || sessionId.value !== sid) return;
    const sum = meta.slides[i];
    if (!sum || thumbUrls[sum.slideId]) continue;
    try {
      const { bitmap } = await host.transport.fetchTile(
        {
          sessionId: sid,
          page: i + 1,
          zoom: 0.35,
          dpr: 1,
          tileX: 0,
          tileY: 0,
          preview: true,
          format: "jpeg",
        },
        controller.signal,
      );
      if (controller.signal.aborted || sessionId.value !== sid) {
        bitmap.close();
        return;
      }
      const off = document.createElement("canvas");
      off.width = bitmap.width;
      off.height = bitmap.height;
      const ctx = off.getContext("2d");
      ctx?.drawImage(bitmap, 0, 0);
      bitmap.close();
      const blob = await new Promise<Blob | null>(resolve => off.toBlob(resolve, "image/jpeg", 0.82));
      if (blob && !controller.signal.aborted && sessionId.value === sid) {
        thumbUrls[sum.slideId] = URL.createObjectURL(blob);
      }
    } catch {
      // 忽略单页缩略图失败
    }
  }
}

async function goToSlide(page: number) {
  if (!sessionId.value || totalSlides.value === 0) return;
  const clamped = Math.min(Math.max(1, page), totalSlides.value);
  currentPage.value = clamped;
  emit("pageChange", clamped, totalSlides.value);

  renderAbort?.abort();
  const controller = new AbortController();
  renderAbort = controller;
  renderingSlide.value = true;

  try {
    const dpr = (Math.min(2, Math.max(1, Math.round(window.devicePixelRatio || 1)))) as 1 | 2;
    const tileZoom = Math.min(2, Math.max(0.8, zoom.value * 1.15));
    const [{ bitmap }, slideIr] = await Promise.all([
      host.transport.fetchTile(
        {
          sessionId: sessionId.value,
          page: clamped,
          zoom: tileZoom,
          dpr,
          tileX: 0,
          tileY: 0,
          preview: true,
          format: "png",
        },
        controller.signal,
      ),
      host.transport
        .readRange<PptSlideIr>(
          { sessionId: sessionId.value, range: { section: "slide", page: clamped } },
          controller.signal,
        )
        .catch(() => null),
    ]);
    if (controller.signal.aborted) {
      bitmap.close();
      return;
    }
    await nextTick();
    const canvas = stageCanvasRef.value;
    if (canvas) {
      canvas.width = bitmap.width;
      canvas.height = bitmap.height;
      const ctx = canvas.getContext("2d");
      ctx?.clearRect(0, 0, canvas.width, canvas.height);
      ctx?.drawImage(bitmap, 0, 0);
      stageHasImage.value = true;
    }
    bitmap.close();
    currentSlideNotes.value = (slideIr as PptSlideIr | null)?.notesText ?? "";
  } catch (err) {
    if (!controller.signal.aborted) {
      host.notify(err instanceof Error ? err.message : "渲染幻灯片失败", "warning");
    }
  } finally {
    if (!controller.signal.aborted) renderingSlide.value = false;
  }
}

function fitSlideToViewport() {
  const el = stageScrollRef.value;
  const pres = presentation.value;
  if (!el || !pres) return;
  const availW = Math.max(0, el.clientWidth - 48);
  const availH = Math.max(0, el.clientHeight - 48);
  if (availW < 120 || availH < 120) return;
  const baseW = 860;
  const baseH = (baseW * Math.max(1, pres.slideHeightEmu)) / Math.max(1, pres.slideWidthEmu);
  const raw = Math.min(availW / baseW, availH / baseH, 1);
  const fitted = Math.max(0.45, Math.min(1, Math.floor(raw * 20) / 20));
  zoom.value = Number(fitted.toFixed(2));
}

function stepZoom(delta: number) {
  const next = Math.min(2.4, Math.max(0.45, Number((zoom.value + delta * 0.15).toFixed(2))));
  if (next !== zoom.value) {
    zoom.value = next;
    void goToSlide(currentPage.value);
  }
}

function focusSearch() {
  searchInputRef.value?.focus();
  searchInputRef.value?.select();
}

async function runSearch() {
  if (!sessionId.value) return;
  const q = searchQuery.value.trim();
  if (!q) {
    searchHits.value = [];
    return;
  }
  try {
    const res = await host.transport.search({
      sessionId: sessionId.value,
      query: q,
      maxHits: 200,
    });
    const list = (res.hits ?? res.matches ?? []) as unknown as PptSearchHit[];
    searchHits.value = list;
    activeHitIndex.value = 0;
    if (list.length > 0 && list[0]) {
      await goToSlide(list[0].slideIndex + 1);
      if (list[0].source === "notes") notesOpen.value = true;
    } else {
      host.notify("未找到匹配的幻灯片内容", "info");
    }
  } catch (err) {
    host.notify(err instanceof Error ? err.message : "搜索失败", "warning");
  }
}

function stepSearchHit(dir: number) {
  if (searchHits.value.length === 0) return;
  activeHitIndex.value = (activeHitIndex.value + dir + searchHits.value.length) % searchHits.value.length;
  const hit = searchHits.value[activeHitIndex.value];
  if (!hit) return;
  void goToSlide(hit.slideIndex + 1);
  if (hit.source === "notes") notesOpen.value = true;
}

async function exportAs(fmt: "pdf" | "pptx") {
  if (!sessionId.value || exporting.value) return;
  exporting.value = true;
  try {
    const res = await host.transport.exportDoc({
      sessionId: sessionId.value,
      format: fmt,
    });
    if (res.blob) {
      const base = displayTitle.value.replace(/\.[^.]+$/, "") || "presentation";
      const url = URL.createObjectURL(res.blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `${base}.${fmt}`;
      document.body.append(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 10_000);
      host.notify(`已导出 ${base}.${fmt}`, "info");
    }
  } catch (err) {
    host.notify(err instanceof Error ? err.message : `导出 ${fmt.toUpperCase()} 失败`, "danger");
  } finally {
    exporting.value = false;
  }
}

function openExternal() {
  if (props.source.kind === "workspaceFile") {
    void host.openExternally(props.source.path, props.source.directory);
  }
}

watch(
  () => JSON.stringify(props.source),
  () => {
    void openAndLoad();
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  unmounted = true;
  openSeq += 1;
  sessionAbort?.abort();
  renderAbort?.abort();
  thumbAbort?.abort();
  revokeAllThumbs();
  void closeCurrentSession();
});

defineExpose({
  scrollToPage(page: number) {
    void goToSlide(page);
  },
});
</script>

<style scoped lang="scss">
.pptViewerBar {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
  flex-wrap: nowrap;

  .formatBadge {
    font-size: 11px;
    font-weight: 600;
    padding: 2px 6px;
    border-radius: 5px;
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
  }

  .pageCounter {
    font-size: 12px;
    color: var(--uiTextSecondary);
    min-width: 44px;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }

  .barSep {
    width: 1px;
    height: 16px;
    background: var(--uiBorderSubtle);
    margin: 0 2px;
  }

  .searchBox {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 28px;
    padding: 0 8px;
    border-radius: 6px;
    background: var(--uiFillSubtle);
    border: 1px solid var(--uiBorderSubtle);

    .searchIcon {
      color: var(--uiTextTertiary);
      flex-shrink: 0;
    }

    .searchInput {
      width: 128px;
      border: none;
      background: transparent;
      color: var(--uiTextPrimary);
      font-size: 12px;
      outline: none;
    }

    .hitCount {
      font-size: 11px;
      color: var(--uiBrandText);
      font-variant-numeric: tabular-nums;
    }
  }

    .pvBtn {
      display: inline-flex;
      align-items: center;
      gap: 4px;
      height: 28px;
      padding: 0 8px;
      border: 1px solid transparent;
      border-radius: 6px;
      background: transparent;
      color: var(--uiTextSecondary);
      font-size: 12px;
      cursor: pointer;
      outline: none;

      &.iconOnly {
        padding: 0 5px;
      }

      &.miniBtn {
        height: 20px;
        padding: 0 4px;
      }

      &:hover:not(:disabled) {
        background: var(--uiFillSubtle);
        color: var(--uiTextPrimary);
      }

      &:focus-visible:not(:disabled) {
        background: var(--uiFocusPlate);
        color: var(--uiTextPrimary);
      }

      &:disabled {
        opacity: 0.4;
        cursor: not-allowed;
      }

      &.accentBtn {
        background: var(--uiInkFill);
        color: var(--uiTextOnInk);

        &:hover:not(:disabled) {
          background: var(--uiInkFillPressed);
        }
      }
    }
}

.thumbRail {
  display: flex;
  flex-direction: column;
  gap: 8px;

  .railHeader {
    font-size: 12px;
    font-weight: 600;
    color: var(--uiTextSecondary);
    padding: 2px 4px;
  }

  .thumbList {
    display: flex;
    flex-direction: column;
    gap: 8px;

    .thumbItem {
      display: flex;
      flex-direction: column;
      gap: 4px;
      padding: 6px;
      border: 1px solid var(--uiBorderSubtle);
      border-radius: 8px;
      background: var(--uiBgElevated);
      text-align: left;
      cursor: pointer;
      outline: none;
      transition: background-color 0.14s ease, border-color 0.14s ease;

      &:hover {
        background: var(--uiFillSubtle);
      }

      &:focus-visible {
        background: var(--uiFocusPlate);
      }

      &.active {
        border-color: var(--uiBrand);
        background: var(--uiBrandTint);
      }

      &.hasHit:not(.active) {
        border-color: var(--uiWarningIcon);
      }

      .thumbFrame {
        width: 100%;
        border-radius: 4px;
        overflow: hidden;
        background: #ffffff;
        border: 1px solid var(--uiBorderSubtle);
        display: flex;
        align-items: center;
        justify-content: center;

        .thumbImg {
          width: 100%;
          height: 100%;
          object-fit: contain;
          display: block;
        }

        .thumbPlaceholder {
          font-size: 13px;
          color: #64748b;
        }
      }

      .thumbMeta {
        display: flex;
        align-items: center;
        gap: 5px;
        min-width: 0;

        .thumbIndex {
          font-size: 11px;
          font-weight: 600;
          color: var(--uiTextTertiary);
          min-width: 16px;
          font-variant-numeric: tabular-nums;
        }

        .thumbTitle {
          flex: 1;
          min-width: 0;
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
          font-size: 11px;
          color: var(--uiTextPrimary);
        }

        .metaIcon {
          color: var(--uiTextTertiary);
          flex-shrink: 0;
        }
      }
    }
  }
}

.pptViewerStage {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  background: var(--uiBgCanvas);

  .viewerState {
    margin: auto;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    font-size: 13px;
    color: var(--uiTextSecondary);
  }

  .viewerBanner {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 14px;
    font-size: 12px;
    border-bottom: 1px solid var(--uiBorderSubtle);
    flex-shrink: 0;

    &.warning {
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
    }

    &.info {
      background: var(--uiInfoTint);
      color: var(--uiInfoText);
    }
  }

  .stageScroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: flex;
    padding: 24px;

    .slideViewport {
      margin: auto;
      position: relative;
      flex-shrink: 0;
      background: #ffffff;
      border-radius: 6px;
      overflow: hidden;
      border: 1px solid var(--uiBorderSubtle);
      box-shadow: var(--uiShadowFloat);

      .stageCanvas {
        display: block;
        width: 100%;
        height: 100%;
      }

      .stageLoading {
        position: absolute;
        inset: 0;
        display: flex;
        align-items: center;
        justify-content: center;
        background: var(--uiBgElevated);
        opacity: 0.92;
        color: var(--uiTextPrimary);
        font-size: 13px;
      }
    }
  }

  .notesDrawer {
    flex-shrink: 0;
    border-top: 1px solid var(--uiBorderSubtle);
    background: var(--uiBgSurface);

    .notesToggle {
      width: 100%;
      display: flex;
      align-items: center;
      gap: 6px;
      padding: 7px 14px;
      border: none;
      background: transparent;
      color: var(--uiTextSecondary);
      font-size: 12px;
      cursor: pointer;
      outline: none;

      &:hover {
        background: var(--uiFillSubtle);
        color: var(--uiTextPrimary);
      }

      &:focus-visible {
        background: var(--uiFocusPlate);
        color: var(--uiTextPrimary);
      }

      .notesPreviewInline {
        flex: 1;
        min-width: 0;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
        text-align: left;
        color: var(--uiTextTertiary);
        margin-left: 6px;
      }

      .notesChevron {
        margin-left: auto;
        flex-shrink: 0;
      }
    }

    .notesContent {
      padding: 6px 14px 12px;
      max-height: 120px;
      overflow-y: auto;
      font-size: 12px;
      line-height: 1.55;
      color: var(--uiTextPrimary);
      white-space: pre-wrap;
    }
  }
}
</style>
