<template>
  <div
    v-show="newsDrawerEnabled"
    class="newsDrawerHost"
    :class="{ leftSide: newsDrawerPosition.left }"
    :style="{ '--drawerWidth': `${drawerWidth}px` }">
    <!-- 可拖动玻璃触发柄：非 /news 且抽屉收起时常驻贴边 -->
    <button
      v-show="!onNews && !newsDrawerOpen"
      type="button"
      class="edgeTrigger"
      :class="{ moving: dragPoint, upper: newsDrawerPosition.ratio < 0.5 }"
      :style="triggerStyle"
      @pointerdown="startDrag"
      @pointermove="moveTrigger"
      @pointerup="finishDrag"
      @lostpointercapture="cancelDrag"
      :aria-label="shortcutLabel ? `展开 Coda News 伴随抽屉（${shortcutLabel}）` : '展开 Coda News 伴随抽屉'"
      :title="shortcutLabel ? `Coda News（${shortcutLabel}）` : 'Coda News'"
      @click="openDrawer">
      <icon-news :size="16" aria-hidden="true" />
      <span v-if="newsHasUnread" class="unreadDot" aria-hidden="true" />
    </button>

    <!-- 模糊独立于面板透明度，否则 WebKit 会先隔离背景，等面板完全显现才突然虚化。 -->
    <transition v-for="layer in ['soft', 'strong']" :key="layer" name="newsBackdrop">
      <div v-show="newsDrawerOpen && !onNews && !isDocked" class="newsBlur" :class="layer" aria-hidden="true" />
    </transition>

    <!-- 宿主级全局伴随抽屉：首次打开后懒加载并 v-show 保活阅读位置 -->
    <transition name="newsHostSlide">
      <aside
        v-if="drawerMounted"
        v-show="newsDrawerOpen && !onNews"
        ref="drawerPanel"
        class="drawerPanel"
        :class="{ docked: isDocked }"
        aria-label="Coda News 伴随抽屉">
        <div
          class="resizeHandle"
          role="separator"
          aria-orientation="vertical"
          aria-label="调整抽屉宽度"
          tabindex="0"
          :aria-valuemin="minWidth"
          :aria-valuemax="maxWidth"
          :aria-valuenow="drawerWidth"
          @pointerdown="startResize"
          @keydown="resizeByKey" />
        <component
          :is="newsDrawerView"
          :docked="isDocked"
          :leftSide="newsDrawerPosition.left"
          :canDock="canDock"
          @toggleDock="toggleDock" />
      </aside>
    </transition>
  </div>
</template>

<script setup lang="ts">
import { computed, defineAsyncComponent, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { IconNews } from "@tabler/icons-vue";
import { newsDrawerEnabled, newsDrawerPosition } from "@/lib/newsDrawerPreferences";
import { newsDrawerOpen } from "@/lib/appMode";
import { onNews } from "@/lib/modeRoute";
import { newsHasUnread } from "@/lib/newsState";
import { appShortcutHintFor } from "@/lib/appShortcuts";
import { useMenuCommand } from "@/lib/menuCommand";
import { isRemoteConnection } from "@/lib/platform";
import { setupGuidePending } from "@/lib/setupGuide";

const newsDrawerView = defineAsyncComponent(() =>
  import("@/lib/news")
    .then(({ loadNews }) => loadNews())
    .then(news => news.loadNewsDrawer()),
);

const widthStorageKey = "coda.news.drawerWidth";
const dockStorageKey = "coda.news.drawerDocked";
const minWidth = 360;
const maxWidth = 560;
const defaultWidth = 420;
const dockThreshold = 1560;

function readDrawerWidth(): number {
  try {
    const saved = Number(localStorage.getItem(widthStorageKey));
    if (Number.isFinite(saved) && saved >= minWidth && saved <= maxWidth) return saved;
  } catch { /* 存储不可用时用默认宽度 */ }
  return defaultWidth;
}

function readDockedPref(): boolean {
  try {
    return localStorage.getItem(dockStorageKey) === "1";
  } catch {
    return false;
  }
}

const drawerPanel = ref<HTMLElement>();
const drawerMounted = ref(false);
const drawerWidth = ref(readDrawerWidth());
const dockedPref = ref(readDockedPref());
const viewportWidth = ref(typeof window !== "undefined" ? window.innerWidth : 1280);
const shortcutLabel = computed(() => appShortcutHintFor("news.toggleDrawer"));

const canDock = computed(() => viewportWidth.value >= dockThreshold);
const isDocked = computed(() => canDock.value && dockedPref.value);

watch(newsDrawerOpen, open => {
  if (open) drawerMounted.value = true;
}, { immediate: true });

let dragStart: { id: number; x: number; y: number; centerY: number } | undefined;
const dragPoint = ref<{ x: number; y: number }>();
let dragged = false;

watch([newsDrawerEnabled, onNews], ([enabled, active]) => {
  if (!enabled || active) {
    newsDrawerOpen.value = false;
    cancelDrag();
  }
}, { immediate: true });

const triggerStyle = computed(() => {
  const point = dragPoint.value;
  if (point) return { left: `${point.x}px`, top: `${point.y}px` };
  return { "--newsHeight": `${newsDrawerPosition.value.ratio * 100}%` };
});

function startDrag(event: PointerEvent) {
  if (!event.isPrimary || event.button !== 0) return;
  const button = event.currentTarget as HTMLElement;
  const rect = button.getBoundingClientRect();
  button.setPointerCapture(event.pointerId);
  dragged = false;
  dragStart = { id: event.pointerId, x: event.clientX, y: event.clientY, centerY: rect.top + rect.height / 2 };
}

function moveTrigger(event: PointerEvent) {
  if (!dragStart || event.pointerId !== dragStart.id) return;
  const dy = event.clientY - dragStart.y;
  if (!dragged && Math.hypot(event.clientX - dragStart.x, dy) < 5) return;
  dragged = true;
  dragPoint.value = {
    x: Math.max(18, Math.min(innerWidth - 18, event.clientX)),
    y: Math.max(22, Math.min(innerHeight - 22, dragStart.centerY + dy)),
  };
}

function finishDrag(event: PointerEvent) {
  if (event.pointerId !== dragStart?.id) return;
  moveTrigger(event);
  if (dragPoint.value) {
    newsDrawerPosition.value = { left: event.clientX < innerWidth / 2, ratio: dragPoint.value.y / innerHeight };
  }
  cancelDrag();
}

function cancelDrag() {
  dragStart = undefined;
  dragPoint.value = undefined;
}

function openDrawer(event: MouseEvent) {
  if (!dragged || event.detail === 0) newsDrawerOpen.value = true;
}

function toggleDock() {
  dockedPref.value = !dockedPref.value;
  try {
    localStorage.setItem(dockStorageKey, dockedPref.value ? "1" : "0");
  } catch { /* 忽略持久化失败 */ }
}

let dragStartX = 0;
let dragStartWidth = 0;

function onPointerMove(event: PointerEvent) {
  const next = Math.round(dragStartWidth + (event.clientX - dragStartX) * (newsDrawerPosition.value.left ? 1 : -1));
  drawerWidth.value = Math.min(maxWidth, Math.max(minWidth, next));
}

function stopResize() {
  window.removeEventListener("pointermove", onPointerMove);
  window.removeEventListener("pointerup", stopResize);
  window.removeEventListener("pointercancel", stopResize);
  document.body.style.userSelect = "";
  try {
    localStorage.setItem(widthStorageKey, String(drawerWidth.value));
  } catch { /* 忽略持久化失败 */ }
}

function startResize(event: PointerEvent) {
  dragStartX = event.clientX;
  dragStartWidth = drawerWidth.value;
  document.body.style.userSelect = "none";
  window.addEventListener("pointermove", onPointerMove);
  window.addEventListener("pointerup", stopResize);
  window.addEventListener("pointercancel", stopResize);
}

function resizeByKey(event: KeyboardEvent) {
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  const widen = (event.key === "ArrowRight") === newsDrawerPosition.value.left;
  const step = (event.shiftKey ? 40 : 16) * (widen ? 1 : -1);
  drawerWidth.value = Math.max(minWidth, Math.min(maxWidth, drawerWidth.value + step));
  event.preventDefault();
  try {
    localStorage.setItem(widthStorageKey, String(drawerWidth.value));
  } catch { /* 忽略 */ }
}

function onViewportResize() {
  viewportWidth.value = window.innerWidth;
}

// 开关快捷键（默认 ⇧⌘N）由 lib/appShortcuts.ts 统一识别；在 /news 页本身不响应。
useMenuCommand("news.toggleDrawer", () => {
  if (newsDrawerEnabled.value && !onNews.value) newsDrawerOpen.value = !newsDrawerOpen.value;
});

function closeOnOutsidePress(event: PointerEvent) {
  if (!newsDrawerOpen.value || isDocked.value || event.button !== 0) return;
  if (drawerPanel.value && event.composedPath().includes(drawerPanel.value)) return;
  // 划词工具栏和菜单通过 Teleport 挂在抽屉之外。
  if (event.target instanceof Element && event.target.closest(".newsDrawerOverlay")) return;
  newsDrawerOpen.value = false;
}

function onKeydown(event: KeyboardEvent) {
  if (event.defaultPrevented || event.isComposing || setupGuidePending.value) return;
  if (event.key === "Escape" && newsDrawerOpen.value && !onNews.value) {
    newsDrawerOpen.value = false;
  }
}

// 首次打开抽屉或全页后，@coda/news 的常驻 store 接管同步，离开 /news 也无需宿主再探测。
const unreadProbeIntervalMs = 30 * 60_000;
const newsHeaders = { "x-coda-desktop": "1", "x-coda-workspace": "1" };

async function probeUnread(signal: AbortSignal) {
  try {
    await fetch("/api/news/refresh", {
      method: "POST",
      headers: { ...newsHeaders, "Content-Type": "application/json" },
      body: JSON.stringify({ scope: "cloud" }),
      signal,
    });
    if (signal.aborted) return;
    const res = await fetch("/api/news/editions/latest", { headers: newsHeaders, signal });
    const payload: { data?: { edition?: { itemCount?: number; readCount?: number } } } | null = res.ok ? await res.json() : null;
    if (signal.aborted) return;
    const edition = payload?.data?.edition;
    if (edition && typeof edition.itemCount === "number" && typeof edition.readCount === "number") {
      newsHasUnread.value = edition.readCount < edition.itemCount;
    }
  } catch {
    // 提示点只是辅助，探测失败保持原状。
  }
}

if (!isRemoteConnection) {
  let moduleTookOver = false;
  watch([newsDrawerEnabled, drawerMounted, onNews], ([enabled, mounted, active], _, onCleanup) => {
    if (mounted || active) moduleTookOver = true;
    if (!enabled || moduleTookOver) return;
    const controller = new AbortController();
    const probe = async () => {
      await probeUnread(controller.signal);
      if (!controller.signal.aborted) timer = setTimeout(probe, unreadProbeIntervalMs);
    };
    let timer = setTimeout(probe, 1800);
    onCleanup(() => {
      clearTimeout(timer);
      controller.abort();
    });
  }, { immediate: true });
}

onMounted(() => {
  window.addEventListener("resize", onViewportResize);
  window.addEventListener("keydown", onKeydown);
  document.addEventListener("pointerdown", closeOnOutsidePress, true);
});

onBeforeUnmount(() => {
  stopResize();
  window.removeEventListener("resize", onViewportResize);
  window.removeEventListener("keydown", onKeydown);
  document.removeEventListener("pointerdown", closeOnOutsidePress, true);
});
</script>

<style scoped lang="scss">
.newsDrawerHost {
  .edgeTrigger {
    position: fixed;
    right: 0;
    --newsMinY: calc(max(var(--windowInsetTop, 0px), var(--windowControlsTop, 0px)) + 26px);
    top: clamp(var(--newsMinY), var(--newsHeight), 100% - 26px);
    touch-action: none;
    user-select: none;
    transform: translateY(-50%);
    z-index: calc(var(--uiZModeOverlay) - 1);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 30px;
    height: 44px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusMd) 0 0 var(--uiRadiusMd);
    background: var(--uiMaterialGlass);
    box-shadow: var(--uiShadowFloat);
    color: var(--uiTextSecondary);
    cursor: pointer;
    -webkit-backdrop-filter: blur(20px) saturate(180%);
    backdrop-filter: blur(20px) saturate(180%);
    transition:
      width var(--uiDurationFast) var(--uiEaseStandard),
      color var(--uiDurationFast) var(--uiEaseStandard),
      background-color var(--uiDurationFast) var(--uiEaseStandard);

    @supports not ((backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px))) {
      background: var(--uiBgElevated);
    }

    &:hover {
      width: 36px;
      color: var(--uiTextPrimary);
    }

    &.moving {
      right: auto;
      transform: translate(-50%, -50%);
      border-radius: var(--uiRadiusFull);
      cursor: grabbing;
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }
  }

  &.leftSide {
    --newsSlideX: -18px;

    .edgeTrigger:not(.moving) {
      // 避开居中的一级入口和左下角账号按钮。
      --railGap: calc(var(--modeSwitchHeight, 0px) / 2 + 30px);
      left: 0;
      right: auto;
      top: clamp(50% + var(--railGap), var(--newsHeight), 100% - 92px);
      border-radius: 0 var(--uiRadiusMd) var(--uiRadiusMd) 0;

      &.upper {
        top: clamp(var(--newsMinY), var(--newsHeight), 50% - var(--railGap));
      }
    }

    .newsBlur {
      left: 0;
      right: auto;
      mask-image: linear-gradient(to left, transparent var(--newsFade), black 156px);
    }

    .drawerPanel {
      left: var(--uiSpace12);
      right: auto;

      &.docked {
        left: 0;
        right: auto;
        border-radius: 0 var(--uiRadiusLg) 0 0;
        border-left: 0;
        border-right: 1px solid var(--uiBorderDefault);
      }
    }

    .resizeHandle {
      right: 0;
      left: auto;
    }
  }

  .unreadDot {
    position: absolute;
    top: 8px;
    right: 6px;
    width: 5px;
    height: 5px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrand);
  }

  .newsBlur {
    position: fixed;
    inset: 0 0 0 auto;
    width: min(100vw, calc(var(--drawerWidth) + var(--uiSpace12) + 96px));
    z-index: var(--uiZModeOverlay);
    pointer-events: none;
    --newsBlur: 6px;
    --newsFade: 0px;
    -webkit-backdrop-filter: blur(var(--newsBlur));
    backdrop-filter: blur(var(--newsBlur));
    mask-image: linear-gradient(to right, transparent var(--newsFade), black 156px);

    &.strong {
      --newsBlur: 18px;
      --newsFade: 72px;
      opacity: 0.9;
    }

    &.newsBackdrop-enter-active {
      transition: opacity var(--uiDurationSpringGentle) var(--uiEaseStandard);
    }

    &.newsBackdrop-leave-active {
      transition: opacity var(--uiDurationFast) var(--uiEaseExit);
    }

    &.newsBackdrop-enter-from,
    &.newsBackdrop-leave-to {
      opacity: 0;
    }
  }

  .drawerPanel {
    position: fixed;
    --newsTopInset: max(var(--uiSpace12), var(--windowInsetTop, 0px));
    top: var(--newsTopInset);
    right: var(--uiSpace12);
    bottom: var(--uiSpace12);
    z-index: var(--uiZModeOverlay);
    display: flex;
    flex-direction: column;
    max-width: calc(100vw - var(--uiSpace24));
    width: var(--drawerWidth);

    &.docked {
      right: 0;
      bottom: 0;
      border-radius: var(--uiRadiusLg) 0 0 0;
      border-left: 1px solid var(--uiBorderDefault);
      background: var(--uiBgSurface);
      overflow: hidden;
    }
  }

  .resizeHandle {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    z-index: 2;
    width: 6px;
    cursor: col-resize;
    touch-action: none;

    &:hover {
      background: var(--uiFillDefault);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }
  }
}

.newsHostSlide-enter-active {
  transition:
    transform var(--uiDurationSpringGentle) var(--uiSpringGentle),
    opacity var(--uiDurationBase) var(--uiEaseOutExpo);
}

.newsHostSlide-leave-active {
  transition:
    transform var(--uiDurationFast) var(--uiEaseExit),
    opacity var(--uiDurationFast) var(--uiEaseExit);
}

.newsHostSlide-enter-from,
.newsHostSlide-leave-to {
  opacity: 0;
  transform: translateX(var(--newsSlideX, 18px));
}

@media (prefers-reduced-transparency: reduce) {
  .newsDrawerHost {
    .newsBlur {
      backdrop-filter: none;
      -webkit-backdrop-filter: none;
    }

    .edgeTrigger {
      background: var(--uiBgElevated);
      -webkit-backdrop-filter: none;
      backdrop-filter: none;
    }
  }
}

:global(html.macLiveResizing) .newsDrawerHost {
  .edgeTrigger,
  .newsBlur {
    transition: none !important;
    -webkit-backdrop-filter: none !important;
    backdrop-filter: none !important;
  }
}

@media (prefers-reduced-motion: reduce) {
  .newsDrawerHost .edgeTrigger,
  .newsDrawerHost .newsBlur.newsBackdrop-enter-active,
  .newsDrawerHost .newsBlur.newsBackdrop-leave-active,
  .newsHostSlide-enter-active,
  .newsHostSlide-leave-active {
    transition: none;
  }

  .newsHostSlide-enter-from,
  .newsHostSlide-leave-to {
    transform: none;
  }
}
</style>
