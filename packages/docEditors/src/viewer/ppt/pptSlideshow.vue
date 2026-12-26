<template>
  <teleport to="body">
    <div
      v-if="open"
      ref="overlayRef"
      class="pptSlideshowOverlay"
      :class="{ hudHidden: !hudVisible }"
      role="dialog"
      aria-modal="true"
      aria-label="幻灯片放映"
      @mousemove="onPointerMove"
      @mouseleave="laserPos = null"
    >
      <div
        ref="stageRef"
        class="slideshowStage"
        :class="{ laserMode: laserEnabled }"
        @click="onStageClick"
      >
        <div class="canvasFrame" :style="frameAspectStyle">
          <canvas ref="canvasRef" class="slideBitmapCanvas" />
          <div v-if="loading && !hasRenderedCurrent" class="slideLoading">正在渲染第 {{ currentPage }} 页…</div>
          <div v-if="renderError" class="slideError" role="alert">{{ renderError }}</div>
        </div>

        <div
          v-if="laserEnabled && laserPos"
          class="laserDot"
          :style="{ left: `${laserPos.x}px`, top: `${laserPos.y}px` }"
          aria-hidden="true"
        />
      </div>

      <aside v-if="notesVisible" class="notesOverlay" aria-label="演讲者备注">
        <div class="notesHeader">
          <span class="notesTitle">演讲者备注 · 第 {{ currentPage }} / {{ totalSlides }} 页</span>
          <button type="button" class="hudIconBtn" title="关闭备注 (N)" @click.stop="notesVisible = false">
            <icon-x :size="15" />
          </button>
        </div>
        <div class="notesBody">{{ currentNotes || "当前页无演讲者备注" }}</div>
      </aside>

      <footer class="slideshowHud" @click.stop>
        <div class="hudGroup">
          <button
            type="button"
            class="hudBtn"
            :disabled="currentPage <= 1"
            title="上一页 (←)"
            @click="prevSlide"
          >
            <icon-chevron-left :size="16" />
          </button>
          <span class="slideCounter">{{ currentPage }} / {{ totalSlides }}</span>
          <button
            type="button"
            class="hudBtn"
            :disabled="currentPage >= totalSlides"
            title="下一页 (→ / 空格)"
            @click="nextSlide"
          >
            <icon-chevron-right :size="16" />
          </button>
        </div>

        <div class="hudDivider" aria-hidden="true" />

        <div class="hudGroup">
          <button
            type="button"
            class="hudBtn"
            :class="{ active: laserEnabled }"
            :aria-pressed="laserEnabled"
            title="激光笔指示点 (L)"
            @click="laserEnabled = !laserEnabled"
          >
            <icon-pointer :size="15" />
            <span>激光笔</span>
          </button>
          <button
            type="button"
            class="hudBtn"
            :class="{ active: notesVisible }"
            :aria-pressed="notesVisible"
            title="演讲者备注 (N)"
            @click="toggleNotes"
          >
            <icon-notes :size="15" />
            <span>备注</span>
          </button>
          <button
            type="button"
            class="hudBtn"
            title="切换全屏 (F)"
            @click="toggleFullscreen"
          >
            <icon-minimize v-if="isFullscreen" :size="15" />
            <icon-maximize v-else :size="15" />
          </button>
          <button
            type="button"
            class="hudBtn exitBtn"
            title="退出放映 (Esc)"
            @click="closeSlideshow"
          >
            <icon-x :size="15" />
            <span>退出</span>
          </button>
        </div>
      </footer>
    </div>
  </teleport>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import {
  IconChevronLeft,
  IconChevronRight,
  IconMaximize,
  IconMinimize,
  IconNotes,
  IconPointer,
  IconX,
} from "@tabler/icons-vue";
import { useDocHost } from "../../host";
import type { PptSlideIr } from "../../types";

const props = withDefaults(
  defineProps<{
    open: boolean;
    sessionId: string;
    totalSlides: number;
    initialPage?: number;
    slideWidthEmu?: number;
    slideHeightEmu?: number;
    revisionTag?: string;
  }>(),
  {
    initialPage: 1,
    slideWidthEmu: 12_192_000,
    slideHeightEmu: 6_858_000,
    revisionTag: "",
  },
);

const emit = defineEmits<{
  close: [];
  pageChange: [page: number];
}>();

const host = useDocHost();
const overlayRef = ref<HTMLElement | null>(null);
const stageRef = ref<HTMLElement | null>(null);
const canvasRef = ref<HTMLCanvasElement | null>(null);

const currentPage = ref(1);
const loading = ref(false);
const hasRenderedCurrent = ref(false);
const renderError = ref("");
const laserEnabled = ref(false);
const laserPos = ref<{ x: number; y: number } | null>(null);
const notesVisible = ref(false);
const currentNotes = ref("");
const hudVisible = ref(true);
const isFullscreen = ref(false);

const bitmapCache = new Map<string, ImageBitmap>();
const notesCache = new Map<string, string>();
let activeAbort: AbortController | null = null;
let notesAbort: AbortController | null = null;
let unmounted = false;
let hudHideTimer: ReturnType<typeof setTimeout> | undefined;
const maxCachedSlides = 8;

const frameAspectStyle = computed(() => {
  const w = Math.max(1, props.slideWidthEmu);
  const h = Math.max(1, props.slideHeightEmu);
  return {
    aspectRatio: `${w} / ${h}`,
  };
});

function clearBitmaps() {
  for (const bmp of bitmapCache.values()) {
    try {
      bmp.close();
    } catch {
      // 忽略已释放位图
    }
  }
  bitmapCache.clear();
}

function cacheKeyFor(page: number): string {
  return `${props.sessionId}:${props.revisionTag}:${page}`;
}

function putCachedBitmap(key: string, bmp: ImageBitmap) {
  const existing = bitmapCache.get(key);
  if (existing && existing !== bmp) {
    try {
      existing.close();
    } catch {
      // 忽略
    }
  }
  bitmapCache.delete(key);
  bitmapCache.set(key, bmp);
  while (bitmapCache.size > maxCachedSlides) {
    const oldest = bitmapCache.keys().next().value;
    if (!oldest) break;
    const oldBmp = bitmapCache.get(oldest);
    bitmapCache.delete(oldest);
    try {
      oldBmp?.close();
    } catch {
      // 忽略
    }
  }
}

function drawBitmapToCanvas(bmp: ImageBitmap) {
  const canvas = canvasRef.value;
  if (!canvas) return;
  if (canvas.width !== bmp.width || canvas.height !== bmp.height) {
    canvas.width = bmp.width;
    canvas.height = bmp.height;
  }
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  ctx.drawImage(bmp, 0, 0);
}

async function fetchSlideBitmap(page: number, signal?: AbortSignal): Promise<ImageBitmap | null> {
  const key = cacheKeyFor(page);
  const cached = bitmapCache.get(key);
  if (cached) return cached;
  const dpr = (Math.min(2, Math.max(1, Math.round(window.devicePixelRatio || 1)))) as 1 | 2;
  const res = await host.transport.fetchTile(
    {
      sessionId: props.sessionId,
      page,
      zoom: 1.5,
      dpr,
      tileX: 0,
      tileY: 0,
      preview: true,
      format: "png",
    },
    signal,
  );
  // createImageBitmap 无法被 AbortSignal 中断，返回后必须再次校验活性并立即释放过期位图
  if (unmounted || signal?.aborted || !props.open || key !== cacheKeyFor(page)) {
    try {
      res.bitmap.close();
    } catch {
      // 忽略
    }
    return null;
  }
  putCachedBitmap(key, res.bitmap);
  return res.bitmap;
}

async function renderPage(page: number) {
  if (unmounted || !props.open || !props.sessionId || props.totalSlides <= 0) return;
  const clamped = Math.min(Math.max(1, page), props.totalSlides);
  currentPage.value = clamped;
  emit("pageChange", clamped);

  activeAbort?.abort();
  const controller = new AbortController();
  activeAbort = controller;

  const key = cacheKeyFor(clamped);
  const cached = bitmapCache.get(key);
  renderError.value = "";
  if (!cached) {
    hasRenderedCurrent.value = false;
    loading.value = true;
  }

  try {
    const bmp = cached ?? (await fetchSlideBitmap(clamped, controller.signal));
    if (unmounted || controller.signal.aborted || !props.open || !bmp) return;
    await nextTick();
    if (unmounted || controller.signal.aborted || !props.open) return;
    // 复核缓存内是否仍持有该位图（防止 nextTick 期间 clearBitmaps 已关闭）
    const liveBmp = bitmapCache.get(key);
    if (!liveBmp) return;
    drawBitmapToCanvas(liveBmp);
    hasRenderedCurrent.value = true;
    // 预取相邻页提升翻页顺滑度
    if (clamped < props.totalSlides) {
      void fetchSlideBitmap(clamped + 1, controller.signal).catch(() => {});
    }
    if (clamped > 1) {
      void fetchSlideBitmap(clamped - 1, controller.signal).catch(() => {});
    }
  } catch (err) {
    if (controller.signal.aborted || unmounted) return;
    renderError.value = err instanceof Error ? err.message : "渲染幻灯片失败";
  } finally {
    if (!controller.signal.aborted) loading.value = false;
  }

  if (notesVisible.value) {
    void loadNotesForPage(clamped);
  }
}

async function loadNotesForPage(page: number) {
  const key = cacheKeyFor(page);
  const cached = notesCache.get(key);
  if (cached !== undefined) {
    currentNotes.value = cached;
    return;
  }
  notesAbort?.abort();
  const controller = new AbortController();
  notesAbort = controller;
  try {
    const ir = (await host.transport.readRange<PptSlideIr>(
      {
        sessionId: props.sessionId,
        range: { section: "slide", page },
      },
      controller.signal,
    )) as PptSlideIr;
    if (unmounted || controller.signal.aborted || !props.open || key !== cacheKeyFor(page)) return;
    const text = ir?.notesText ?? "";
    notesCache.set(key, text);
    if (currentPage.value === page) currentNotes.value = text;
  } catch {
    if (!controller.signal.aborted && currentPage.value === page) currentNotes.value = "";
  }
}

function toggleNotes() {
  notesVisible.value = !notesVisible.value;
  if (notesVisible.value) {
    void loadNotesForPage(currentPage.value);
  }
}

function prevSlide() {
  if (currentPage.value > 1) void renderPage(currentPage.value - 1);
}

function nextSlide() {
  if (currentPage.value < props.totalSlides) void renderPage(currentPage.value + 1);
}

function onStageClick(event: MouseEvent) {
  if (laserEnabled.value) return;
  const stage = stageRef.value;
  if (!stage) return;
  const rect = stage.getBoundingClientRect();
  const relX = (event.clientX - rect.left) / Math.max(1, rect.width);
  if (relX < 0.25) {
    prevSlide();
  } else {
    nextSlide();
  }
}

function resetHudHideTimer() {
  hudVisible.value = true;
  if (hudHideTimer) clearTimeout(hudHideTimer);
  hudHideTimer = setTimeout(() => {
    if (props.open) hudVisible.value = false;
  }, 3000);
}

function onPointerMove(event: MouseEvent) {
  resetHudHideTimer();
  if (!laserEnabled.value || !stageRef.value) {
    laserPos.value = null;
    return;
  }
  const rect = stageRef.value.getBoundingClientRect();
  laserPos.value = {
    x: event.clientX - rect.left,
    y: event.clientY - rect.top,
  };
}

async function toggleFullscreen() {
  try {
    if (document.fullscreenElement) {
      await document.exitFullscreen();
    } else if (overlayRef.value?.requestFullscreen) {
      await overlayRef.value.requestFullscreen();
    }
  } catch {
    // WebView 禁止全屏 API 时保留全视口覆盖态
  }
}

function onFullscreenChange() {
  isFullscreen.value = Boolean(document.fullscreenElement);
}

function closeSlideshow() {
  if (document.fullscreenElement) {
    void document.exitFullscreen().catch(() => {});
  }
  emit("close");
}

function onKeydownCapture(event: KeyboardEvent) {
  if (!props.open) return;
  resetHudHideTimer();
  if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    event.stopImmediatePropagation();
    closeSlideshow();
    return;
  }
  if (event.key === "ArrowRight" || event.key === "ArrowDown" || event.key === "PageDown" || event.key === " " || event.key === "Enter") {
    event.preventDefault();
    event.stopPropagation();
    nextSlide();
  } else if (event.key === "ArrowLeft" || event.key === "ArrowUp" || event.key === "PageUp" || event.key === "Backspace") {
    event.preventDefault();
    event.stopPropagation();
    prevSlide();
  } else if (event.key === "Home") {
    event.preventDefault();
    event.stopPropagation();
    void renderPage(1);
  } else if (event.key === "End") {
    event.preventDefault();
    event.stopPropagation();
    void renderPage(props.totalSlides);
  } else if (event.key.toLowerCase() === "l") {
    event.preventDefault();
    event.stopPropagation();
    laserEnabled.value = !laserEnabled.value;
    if (!laserEnabled.value) laserPos.value = null;
  } else if (event.key.toLowerCase() === "n") {
    event.preventDefault();
    event.stopPropagation();
    toggleNotes();
  } else if (event.key.toLowerCase() === "f") {
    event.preventDefault();
    event.stopPropagation();
    void toggleFullscreen();
  }
}

watch(
  () => props.open,
  async isOpen => {
    if (isOpen) {
      notesCache.clear();
      currentNotes.value = "";
      laserEnabled.value = false;
      laserPos.value = null;
      resetHudHideTimer();
      window.addEventListener("keydown", onKeydownCapture, { capture: true });
      document.addEventListener("fullscreenchange", onFullscreenChange);
      await nextTick();
      void renderPage(props.initialPage);
    } else {
      activeAbort?.abort();
      activeAbort = null;
      notesAbort?.abort();
      notesAbort = null;
      if (hudHideTimer) {
        clearTimeout(hudHideTimer);
        hudHideTimer = undefined;
      }
      window.removeEventListener("keydown", onKeydownCapture, { capture: true });
      document.removeEventListener("fullscreenchange", onFullscreenChange);
      clearBitmaps();
    }
  },
  { immediate: true },
);

watch(
  () => [props.sessionId, props.revisionTag],
  () => {
    clearBitmaps();
    notesCache.clear();
    if (props.open) void renderPage(currentPage.value);
  },
);

onBeforeUnmount(() => {
  unmounted = true;
  activeAbort?.abort();
  notesAbort?.abort();
  if (hudHideTimer) clearTimeout(hudHideTimer);
  window.removeEventListener("keydown", onKeydownCapture, { capture: true });
  document.removeEventListener("fullscreenchange", onFullscreenChange);
  clearBitmaps();
});
</script>

<style scoped lang="scss">
.pptSlideshowOverlay {
  position: fixed;
  inset: 0;
  z-index: var(--uiZTransitionMask);
  display: flex;
  flex-direction: column;
  background: #0a0c10;
  color: #f4f6fa;
  user-select: none;

  .slideshowStage {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
    overflow: hidden;

    &.laserMode {
      cursor: none;
    }

    .canvasFrame {
      position: relative;
      max-width: 100%;
      max-height: 100%;
      width: auto;
      height: 100%;
      display: flex;
      align-items: center;
      justify-content: center;
      background: #ffffff;
      border-radius: 4px;
      overflow: hidden;
      box-shadow: 0 24px 64px rgba(0, 0, 0, 0.55);

      .slideBitmapCanvas {
        display: block;
        max-width: 100%;
        max-height: 100%;
        width: 100%;
        height: 100%;
        object-fit: contain;
      }

      .slideLoading,
      .slideError {
        position: absolute;
        inset: 0;
        display: flex;
        align-items: center;
        justify-content: center;
        background: rgba(10, 12, 16, 0.72);
        color: #f4f6fa;
        font-size: 14px;
      }

      .slideError {
        color: #fca5a5;
      }
    }

    .laserDot {
      position: absolute;
      width: 14px;
      height: 14px;
      margin-left: -7px;
      margin-top: -7px;
      border-radius: 50%;
      background: radial-gradient(circle, #ffffff 0%, #ff3b30 42%, rgba(255, 59, 48, 0.25) 75%, transparent 100%);
      box-shadow: 0 0 14px 4px rgba(255, 59, 48, 0.75);
      pointer-events: none;
      z-index: 20;
    }
  }

  .notesOverlay {
    position: fixed;
    right: 20px;
    bottom: 72px;
    width: min(400px, calc(100vw - 40px));
    max-height: 220px;
    display: flex;
    flex-direction: column;
    background: rgba(20, 23, 30, 0.92);
    -webkit-backdrop-filter: blur(16px);
    backdrop-filter: blur(16px);
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 10px;
    overflow: hidden;
    z-index: 30;

    .notesHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;
      padding: 8px 12px;
      border-bottom: 1px solid rgba(255, 255, 255, 0.1);
      font-size: 12px;
      font-weight: 500;
      color: rgba(244, 246, 250, 0.85);
    }

    .notesBody {
      padding: 10px 12px;
      overflow-y: auto;
      font-size: 13px;
      line-height: 1.55;
      color: rgba(244, 246, 250, 0.92);
      white-space: pre-wrap;
    }

    .hudIconBtn {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 24px;
      height: 24px;
      border: none;
      border-radius: 5px;
      background: transparent;
      color: rgba(244, 246, 250, 0.75);
      cursor: pointer;
      outline: none;

      &:hover,
      &:focus-visible {
        background: rgba(255, 255, 255, 0.14);
        color: #ffffff;
      }
    }
  }

  .slideshowHud {
    position: fixed;
    left: 50%;
    bottom: 18px;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 12px;
    border-radius: 999px;
    background: rgba(20, 23, 30, 0.88);
    -webkit-backdrop-filter: blur(16px);
    backdrop-filter: blur(16px);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.45);
    transition: opacity 0.2s ease, transform 0.2s ease;
    z-index: 35;

    .hudGroup {
      display: flex;
      align-items: center;
      gap: 4px;
    }

    .hudDivider {
      width: 1px;
      height: 16px;
      background: rgba(255, 255, 255, 0.16);
    }

    .slideCounter {
      min-width: 56px;
      text-align: center;
      font-size: 12px;
      font-variant-numeric: tabular-nums;
      color: rgba(244, 246, 250, 0.88);
    }

    .hudBtn {
      display: inline-flex;
      align-items: center;
      gap: 5px;
      height: 28px;
      padding: 0 9px;
      border: none;
      border-radius: 999px;
      background: transparent;
      color: rgba(244, 246, 250, 0.85);
      font-size: 12px;
      cursor: pointer;
      outline: none;

      &:hover:not(:disabled),
      &:focus-visible:not(:disabled) {
        background: rgba(255, 255, 255, 0.16);
        color: #ffffff;
      }

      &:disabled {
        opacity: 0.35;
        cursor: not-allowed;
      }

      &.active {
        background: rgba(59, 130, 246, 0.32);
        color: #dbeafe;
      }

      &.exitBtn {
        background: rgba(255, 255, 255, 0.1);
      }
    }
  }

  &.hudHidden .slideshowHud {
    opacity: 0;
    pointer-events: none;
    transform: translate(-50%, 8px);
  }
}
</style>
