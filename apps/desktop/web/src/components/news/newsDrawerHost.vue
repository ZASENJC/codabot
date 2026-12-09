<template>
  <div class="newsDrawerHost">
    <!-- 右侧中部极简玻璃触发柄：非 /news 且抽屉收起时常驻贴边 -->
    <button
      v-show="!onNews && !newsDrawerOpen"
      type="button"
      class="edgeTrigger"
      :aria-label="shortcutLabel ? `展开 Coda News 伴随抽屉（${shortcutLabel}）` : '展开 Coda News 伴随抽屉'"
      :title="shortcutLabel ? `Coda News（${shortcutLabel}）` : 'Coda News'"
      @click="newsDrawerOpen = true">
      <icon-news :size="16" aria-hidden="true" />
      <span v-if="newsHasUnread" class="unreadDot" aria-hidden="true" />
    </button>

    <!-- 宿主级全局右侧伴随抽屉：首次打开后懒加载并 v-show 保活阅读位置 -->
    <transition name="newsHostSlide">
      <aside
        v-if="drawerMounted"
        v-show="newsDrawerOpen && !onNews"
        class="drawerPanel"
        :class="{ docked: isDocked }"
        :style="{ width: `${drawerWidth}px` }"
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
          :canDock="canDock"
          @toggleDock="toggleDock" />
      </aside>
    </transition>
  </div>
</template>

<script setup lang="ts">
import { computed, defineAsyncComponent, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { IconNews } from "@tabler/icons-vue";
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

watch(onNews, active => {
  if (active && newsDrawerOpen.value) {
    newsDrawerOpen.value = false;
  }
});

function toggleDock() {
  dockedPref.value = !dockedPref.value;
  try {
    localStorage.setItem(dockStorageKey, dockedPref.value ? "1" : "0");
  } catch { /* 忽略持久化失败 */ }
}

let dragStartX = 0;
let dragStartWidth = 0;

function onPointerMove(event: PointerEvent) {
  const next = Math.round(dragStartWidth + (dragStartX - event.clientX));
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
  const step = event.shiftKey ? 40 : 16;
  if (event.key === "ArrowLeft") drawerWidth.value = Math.min(maxWidth, drawerWidth.value + step);
  else if (event.key === "ArrowRight") drawerWidth.value = Math.max(minWidth, drawerWidth.value - step);
  else return;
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
  if (!onNews.value) newsDrawerOpen.value = !newsDrawerOpen.value;
});

function onKeydown(event: KeyboardEvent) {
  if (event.defaultPrevented || event.isComposing || setupGuidePending.value) return;
  if (event.key === "Escape" && newsDrawerOpen.value && !onNews.value) {
    newsDrawerOpen.value = false;
  }
}

// News 模块还没加载（抽屉没打开过、也不在 /news）时，由宿主启动后与每 30 分钟静默同步一次云端并读最新一期，
// 新早晚报出来后触发柄亮起提示点；模块加载后改由 @coda/news 自己定时同步。
const unreadProbeIntervalMs = 30 * 60_000;
const newsHeaders = { "x-coda-desktop": "1", "x-coda-workspace": "1" };

async function probeUnread() {
  if (drawerMounted.value || onNews.value) return;
  try {
    await fetch("/api/news/refresh", {
      method: "POST",
      headers: { ...newsHeaders, "Content-Type": "application/json" },
      body: JSON.stringify({ scope: "cloud" }),
    });
    const res = await fetch("/api/news/editions/latest", { headers: newsHeaders });
    const payload: { data?: { edition?: { itemCount?: number; readCount?: number } } } | null = res.ok ? await res.json() : null;
    if (drawerMounted.value || onNews.value) return;
    const edition = payload?.data?.edition;
    if (edition && typeof edition.itemCount === "number" && typeof edition.readCount === "number") {
      newsHasUnread.value = edition.readCount < edition.itemCount;
    }
  } catch {
    // 提示点只是辅助，探测失败保持原状。
  }
}

let unreadProbeTimer: ReturnType<typeof setTimeout> | undefined;
let unreadProbeInterval: ReturnType<typeof setInterval> | undefined;
onMounted(() => {
  window.addEventListener("resize", onViewportResize);
  window.addEventListener("keydown", onKeydown);
  if (!isRemoteConnection) {
    unreadProbeTimer = setTimeout(() => void probeUnread(), 1800);
    unreadProbeInterval = setInterval(() => void probeUnread(), unreadProbeIntervalMs);
  }
});

onBeforeUnmount(() => {
  stopResize();
  if (unreadProbeTimer) {
    clearTimeout(unreadProbeTimer);
    unreadProbeTimer = undefined;
  }
  if (unreadProbeInterval) {
    clearInterval(unreadProbeInterval);
    unreadProbeInterval = undefined;
  }
  window.removeEventListener("resize", onViewportResize);
  window.removeEventListener("keydown", onKeydown);
});
</script>

<style scoped lang="scss">
.newsDrawerHost {
  .edgeTrigger {
    position: fixed;
    right: 0;
    top: 50%;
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

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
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

  .drawerPanel {
    position: fixed;
    top: max(var(--uiSpace12), var(--windowInsetTop, 0px));
    right: var(--uiSpace12);
    bottom: var(--uiSpace12);
    z-index: var(--uiZModeOverlay);
    display: flex;
    flex-direction: column;
    max-width: calc(100vw - var(--uiSpace24));
    border-radius: var(--uiRadiusLg);
    background: var(--uiMaterialGlass);
    box-shadow: var(--uiShadowFloat);
    overflow: hidden;
    -webkit-backdrop-filter: blur(20px) saturate(180%);
    backdrop-filter: blur(20px) saturate(180%);

    @supports not ((backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px))) {
      background: var(--uiBgElevated);
    }

    &.docked {
      right: 0;
      bottom: 0;
      border-radius: var(--uiRadiusLg) 0 0 0;
      border-left: 1px solid var(--uiBorderDefault);
      background: var(--uiBgSurface);
      box-shadow: none;
      -webkit-backdrop-filter: none;
      backdrop-filter: none;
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
  transform: translateX(18px);
}

@media (prefers-reduced-transparency: reduce) {
  .newsDrawerHost {
    .edgeTrigger,
    .drawerPanel {
      background: var(--uiBgElevated);
      -webkit-backdrop-filter: none;
      backdrop-filter: none;
    }
  }
}

:global(html.macLiveResizing) .newsDrawerHost {
  .edgeTrigger,
  .drawerPanel {
    transition: none !important;
    -webkit-backdrop-filter: none !important;
    backdrop-filter: none !important;
  }
}

@media (prefers-reduced-motion: reduce) {
  .newsDrawerHost .edgeTrigger,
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
