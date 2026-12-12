<template>
  <div
    ref="rootRef"
    class="pdfPageBox"
    :style="{ width: `${displayWidth}px`, height: `${displayHeight}px` }"
    :data-pdf-page="pageMeta.page"
  >
    <canvas ref="canvasRef" class="pdfPageCanvas" />

    <div v-if="highlights.length" class="pdfHighlightLayer" aria-hidden="true">
      <div
        v-for="(hit, idx) in highlights"
        :key="idx"
        class="pdfHighlightRect"
        :class="{ active: hit.active }"
        :style="rectStyle(hit.rect)"
      />
    </div>

    <div v-if="!hideDefaultOverlay && overlay && (overlay.annotations.length || overlay.formFields.length)" class="pdfAnnotLayer">
      <template v-for="annot in overlay.annotations" :key="annot.id">
        <template v-if="annot.quadRects.length">
          <div
            v-for="(qr, qIdx) in annot.quadRects"
            :key="`${annot.id}_${qIdx}`"
            class="pdfAnnotMark"
            :class="`subtype_${annot.subtype.toLowerCase()}`"
            :style="annotStyle(qr, annot)"
            :title="annotTooltip(annot)"
          />
        </template>
        <div
          v-else
          class="pdfAnnotMark"
          :class="`subtype_${annot.subtype.toLowerCase()}`"
          :style="annotStyle(annot.rect, annot)"
          :title="annotTooltip(annot)"
        />
      </template>
      <div
        v-for="field in overlay.formFields"
        :key="field.fieldId"
        v-show="field.rect"
        class="pdfFormBadge"
        :style="field.rect ? rectStyle(field.rect) : undefined"
        :title="`${field.name}: ${field.value ?? ''}`"
      >
        <span v-if="field.value" class="pdfFormValue">{{ field.value }}</span>
      </div>
    </div>

    <div
      v-if="textLayer && textLayer.lines.length"
      class="pdfTextLayer"
      :data-paper-page="pageMeta.page"
    >
      <span
        v-for="(line, lIdx) in textLayer.lines"
        :key="lIdx"
        class="pdfTextLine"
        :style="lineStyle(line.rect)"
      >{{ line.text }}</span>
    </div>

    <div v-if="textLayer && textLayer.links.length" class="pdfLinkLayer">
      <button
        v-for="(link, idx) in textLayer.links"
        :key="idx"
        type="button"
        class="pdfLinkHit"
        :style="rectStyle(link.rect)"
        :title="link.target.kind === 'internalPage' ? `跳转到第 ${link.target.page} 页` : link.target.uri"
        @click.stop="onLinkClick(link)"
      />
    </div>

    <slot
      name="pageOverlay"
      :textLayer="textLayer"
      :overlay="overlay"
      :displayWidth="displayWidth"
      :displayHeight="displayHeight"
    />

    <div v-if="loading && !renderedAny" class="pdfPageLoading">
      <span>第 {{ pageMeta.label || pageMeta.page }} 页渲染中…</span>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { buildTileCacheKey, type PageRequestCanceller, type TileCache } from "../../core/index";
import { useDocHost } from "../../host";
import type {
  NormalizedRect,
  PdfAnnotation,
  PdfLinkRegion,
  PdfPageMeta,
  PdfPageOverlay,
  PdfTextLayer,
} from "../../types";

export interface PageHighlightBox {
  rect: NormalizedRect;
  active: boolean;
}

const props = withDefaults(
  defineProps<{
    sessionId: string;
    revision: string;
    pageMeta: PdfPageMeta;
    zoom: number;
    tileSize: number;
    visible: boolean;
    tileCache: TileCache;
    canceller: PageRequestCanceller;
    highlights: PageHighlightBox[];
    hideDefaultOverlay?: boolean;
  }>(),
  {
    hideDefaultOverlay: false,
  },
);

const emit = defineEmits<{
  gotoPage: [page: number];
  overlayLoaded: [page: number, overlay: PdfPageOverlay];
}>();

const host = useDocHost();
const rootRef = ref<HTMLElement | null>(null);
const canvasRef = ref<HTMLCanvasElement | null>(null);
const textLayer = ref<PdfTextLayer | null>(null);
const overlay = ref<PdfPageOverlay | null>(null);
const loading = ref(false);
const renderedAny = ref(false);

const dpr = computed<1 | 2 | 3>(() => {
  const raw = typeof window !== "undefined" ? window.devicePixelRatio || 1 : 1;
  return (raw >= 2.5 ? 3 : raw >= 1.5 ? 2 : 1) as 1 | 2 | 3;
});

const displayWidth = computed(() => Math.max(1, Math.round(props.pageMeta.widthPt * props.zoom)));
const displayHeight = computed(() => Math.max(1, Math.round(props.pageMeta.heightPt * props.zoom)));

let renderSeq = 0;

function rectStyle(rect: NormalizedRect) {
  return {
    left: `${rect.x * 100}%`,
    top: `${rect.y * 100}%`,
    width: `${Math.max(rect.w * 100, 0.2)}%`,
    height: `${Math.max(rect.h * 100, 0.4)}%`,
  };
}

function lineStyle(rect: NormalizedRect) {
  const pxHeight = Math.max(8, rect.h * displayHeight.value);
  return {
    ...rectStyle(rect),
    fontSize: `${pxHeight * 0.86}px`,
    lineHeight: `${pxHeight}px`,
  };
}

function annotStyle(rect: NormalizedRect, annot: PdfAnnotation) {
  const color = annot.color
    ? `rgba(${Math.round(annot.color[0] * 255)}, ${Math.round(annot.color[1] * 255)}, ${Math.round(annot.color[2] * 255)}, ${Math.min(annot.opacity, 0.35)})`
    : "rgba(250, 204, 21, 0.3)";
  return {
    ...rectStyle(rect),
    "--annotColor": color,
  };
}

function annotTooltip(annot: PdfAnnotation): string {
  const parts: string[] = [];
  if (annot.author) parts.push(annot.author);
  if (annot.contents) parts.push(annot.contents);
  return parts.join(": ") || annot.subtype;
}

function onLinkClick(link: PdfLinkRegion) {
  if (link.target.kind === "internalPage") {
    emit("gotoPage", link.target.page);
    return;
  }
  const uri = link.target.uri;
  if (/^(https?:|mailto:)/i.test(uri)) {
    window.open(uri, "_blank", "noopener,noreferrer");
  }
}

async function fetchCachedTile(
  req: { page: number; zoom: number; dpr: 1 | 2 | 3; tileX: number; tileY: number; preview: boolean },
  signal: AbortSignal,
): Promise<ImageBitmap | null> {
  const cacheKey = buildTileCacheKey({
    sessionId: props.sessionId,
    revision: props.revision,
    page: req.page,
    zoom: req.preview ? 0.5 : req.zoom,
    dpr: req.preview ? 1 : req.dpr,
    tileX: req.preview ? 9999 : req.tileX,
    tileY: req.preview ? 9999 : req.tileY,
  });
  const cached = props.tileCache.get(cacheKey);
  if (cached) return cached.bitmap;

  const { bitmap } = await host.transport.fetchTile(
    {
      sessionId: props.sessionId,
      page: req.page,
      zoom: req.zoom,
      dpr: req.dpr,
      tileX: req.tileX,
      tileY: req.tileY,
      preview: req.preview,
      format: req.preview ? "jpeg" : "rgba",
    },
    signal,
  );
  if (signal.aborted) {
    try {
      bitmap.close();
    } catch {
      // ignore
    }
    return null;
  }
  props.tileCache.set(cacheKey, bitmap, props.revision);
  return bitmap;
}

async function renderPageContent() {
  if (!props.visible || !canvasRef.value) return;
  const seq = ++renderSeq;
  const signal = props.canceller.signalForPage(props.pageMeta.page);
  const canvas = canvasRef.value;
  const pixelScale = props.zoom * dpr.value;
  const physW = Math.max(1, Math.ceil(props.pageMeta.widthPt * pixelScale));
  const physH = Math.max(1, Math.ceil(props.pageMeta.heightPt * pixelScale));

  if (canvas.width !== physW || canvas.height !== physH) {
    canvas.width = physW;
    canvas.height = physH;
  }
  const ctx = canvas.getContext("2d");
  if (!ctx) return;

  loading.value = true;
  try {
    // 1. 先画 0.5× 低清全页图防白屏
    const previewBitmap = await fetchCachedTile(
      { page: props.pageMeta.page, zoom: 0.5, dpr: 1, tileX: 0, tileY: 0, preview: true },
      signal,
    );
    if (seq !== renderSeq || signal.aborted) return;
    if (previewBitmap) {
      ctx.clearRect(0, 0, physW, physH);
      ctx.drawImage(previewBitmap, 0, 0, physW, physH);
      renderedAny.value = true;
    }

    // 2. 并行拉取当前页的 512×512 高清 Tile 覆盖绘制
    const tileSz = Math.max(128, props.tileSize);
    const cols = Math.max(1, Math.ceil(physW / tileSz));
    const rows = Math.max(1, Math.ceil(physH / tileSz));
    const jobs: Array<Promise<void>> = [];
    for (let ty = 0; ty < rows; ty++) {
      for (let tx = 0; tx < cols; tx++) {
        jobs.push(
          fetchCachedTile(
            { page: props.pageMeta.page, zoom: props.zoom, dpr: dpr.value, tileX: tx, tileY: ty, preview: false },
            signal,
          )
            .then(bitmap => {
              if (!bitmap || seq !== renderSeq || signal.aborted) return;
              ctx.drawImage(bitmap, tx * tileSz, ty * tileSz);
              renderedAny.value = true;
            })
            .catch(() => {
              // 取消或单瓦片错误保留低清底图
            }),
        );
      }
    }

    // 3. 按需加载文本层与只读批注/表单叠加层（每页只需加载一次）
    if (!textLayer.value) {
      jobs.push(
        host.transport
          .readRange<PdfTextLayer>(
            { sessionId: props.sessionId, range: { kind: "pdfTextLayer", page: props.pageMeta.page } },
            signal,
          )
          .then(res => {
            if (seq === renderSeq && !signal.aborted && res && !(res instanceof ArrayBuffer)) {
              textLayer.value = res;
            }
          })
          .catch(() => {}),
      );
    }
    if (!overlay.value) {
      jobs.push(
        host.transport
          .readRange<PdfPageOverlay>(
            { sessionId: props.sessionId, range: { kind: "pdfAnnotations", page: props.pageMeta.page } },
            signal,
          )
          .then(res => {
            if (seq === renderSeq && !signal.aborted && res && !(res instanceof ArrayBuffer)) {
              overlay.value = res;
              emit("overlayLoaded", props.pageMeta.page, res);
            }
          })
          .catch(() => {}),
      );
    }

    await Promise.all(jobs);
  } catch {
    // AbortError 静默跳过
  } finally {
    if (seq === renderSeq) {
      loading.value = false;
    }
  }
}

watch(
  () => [
    props.sessionId,
    props.revision,
    props.pageMeta.page,
    props.zoom,
    props.visible,
    dpr.value,
    props.pageMeta.widthPt,
    props.pageMeta.heightPt,
  ] as const,
  ([sid, rev, page, zoomVal, vis, _dpr, wPt, hPt], prev) => {
    if (prev && (prev[0] !== sid || prev[1] !== rev || prev[2] !== page)) {
      props.canceller.abortPage(page);
      textLayer.value = null;
      overlay.value = null;
      if (prev[0] !== sid || prev[2] !== page) {
        renderedAny.value = false;
      }
    } else if (prev && (prev[3] !== zoomVal || prev[6] !== wPt || prev[7] !== hPt)) {
      props.canceller.abortPage(page);
    }
    if (vis) {
      void renderPageContent();
    }
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  renderSeq += 1;
});
</script>

<style scoped lang="scss">
.pdfPageBox {
  position: relative;
  flex-shrink: 0;
  background: #ffffff;
  border-radius: var(--uiRadiusXs, 4px);
  box-shadow: 0 2px 10px rgba(0, 0, 0, 0.14);
  overflow: hidden;
  user-select: text;

  .pdfPageCanvas {
    display: block;
    width: 100%;
    height: 100%;
    pointer-events: none;
  }

  .pdfHighlightLayer,
  .pdfAnnotLayer,
  .pdfTextLayer,
  .pdfLinkLayer {
    position: absolute;
    inset: 0;
  }

  .pdfHighlightLayer {
    pointer-events: none;
    .pdfHighlightRect {
      position: absolute;
      background: rgba(250, 204, 21, 0.38);
      border-radius: 2px;
      &.active {
        background: rgba(249, 115, 22, 0.52);
        outline: 1.5px solid rgba(234, 88, 12, 0.9);
      }
    }
  }

  .pdfAnnotLayer {
    pointer-events: none;
    .pdfAnnotMark {
      position: absolute;
      background: var(--annotColor, rgba(250, 204, 21, 0.3));
      pointer-events: auto;
      &.subtype_underline {
        background: transparent;
        border-bottom: 2px solid var(--annotColor, rgba(59, 130, 246, 0.7));
      }
      &.subtype_strikeout {
        background: transparent;
        border-top: 1.5px solid rgba(239, 68, 68, 0.75);
        transform: translateY(50%);
      }
      &.subtype_text {
        border-radius: 4px;
        border: 1px solid rgba(217, 119, 6, 0.65);
      }
    }
    .pdfFormBadge {
      position: absolute;
      display: flex;
      align-items: center;
      padding: 0 2px;
      font-size: 10px;
      color: transparent;
      border: 1px dashed rgba(59, 130, 246, 0.25);
      pointer-events: auto;
      overflow: hidden;
      .pdfFormValue {
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;
      }
    }
  }

  .pdfTextLayer {
    color: transparent;
    cursor: text;
    .pdfTextLine {
      position: absolute;
      white-space: pre;
      transform-origin: left top;
      &::selection {
        background: rgba(59, 130, 246, 0.28);
      }
    }
  }

  .pdfLinkLayer {
    pointer-events: none;
    .pdfLinkHit {
      position: absolute;
      padding: 0;
      border: none;
      background: transparent;
      cursor: pointer;
      pointer-events: auto;
      &:hover {
        background: rgba(59, 130, 246, 0.12);
        outline: 1px solid rgba(59, 130, 246, 0.35);
      }
    }
  }

  .pdfPageLoading {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 12px;
    color: var(--uiTextTertiary);
    background: rgba(255, 255, 255, 0.72);
    pointer-events: none;
  }
}
</style>
