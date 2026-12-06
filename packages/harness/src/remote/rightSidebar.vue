<template>
  <aside
    class="harnessSidebar"
    :class="{ floating }"
    :style="floating ? undefined : { width: `${width}px`, flexBasis: `${width}px` }"
    aria-label="远程侧边栏">
    <div
      v-if="!floating"
      class="resizeHandle"
      role="separator"
      aria-orientation="vertical"
      aria-label="调整侧边栏宽度"
      tabindex="0"
      :aria-valuemin="minWidth"
      :aria-valuemax="maxWidth"
      :aria-valuenow="width"
      @pointerdown="startResize"
      @keydown="resizeByKey" />
    <!-- 与工作区检视栏的远程面同一块面板：顶栏终端 / 文件切换与主机，关闭按钮放在顶栏最右 -->
    <remotePanel :view="view" :dragRegion="windowDrag && !floating" @update:view="emit('update:view', $event)">
      <template v-if="!floating" #actions>
        <button type="button" class="sidebarClose" aria-label="关闭远程侧边栏" title="关闭" @click="emit('close')">
          <icon-x :size="16" aria-hidden="true" />
        </button>
      </template>
    </remotePanel>
  </aside>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from "vue";
import { IconX } from "@tabler/icons-vue";
import { fileRevealRequest } from "./files/fileReveal";
import remotePanel from "./remotePanel.vue";
import type { RemotePanelView } from "./remoteSession";

defineProps<{ view: RemotePanelView; floating?: boolean; windowDrag?: boolean }>();
const emit = defineEmits<{ "update:view": [view: RemotePanelView]; close: [] }>();

// 远程终端里点开目录或「在远端文件中显示」：切到「文件」视图，由文件栏取走请求。
watch(fileRevealRequest, request => { if (request) emit("update:view", "files"); });

const widthKey = "codaHarnessSidebarWidth";
const minWidth = 300;
const maxWidth = 720;
const defaultWidth = 380;

function loadWidth() {
  const saved = Number(localStorage.getItem(widthKey));
  return Number.isFinite(saved) && saved >= minWidth && saved <= maxWidth ? saved : defaultWidth;
}

const width = ref(loadWidth());
let dragStartX = 0;
let dragStartWidth = 0;

function setWidth(value: number) {
  width.value = Math.min(maxWidth, Math.max(minWidth, Math.round(value)));
}

function persistWidth() {
  try { localStorage.setItem(widthKey, String(width.value)); } catch { /* 存储不可用时只在本次生效。 */ }
}

// 侧边栏在右侧：手柄向左拖动变宽。
function onMove(event: PointerEvent) {
  setWidth(dragStartWidth + dragStartX - event.clientX);
}

function stopResize() {
  window.removeEventListener("pointermove", onMove);
  window.removeEventListener("pointerup", stopResize);
  window.removeEventListener("pointercancel", stopResize);
  document.body.style.userSelect = "";
  persistWidth();
}

function startResize(event: PointerEvent) {
  dragStartX = event.clientX;
  dragStartWidth = width.value;
  document.body.style.userSelect = "none";
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", stopResize);
  window.addEventListener("pointercancel", stopResize);
}

function resizeByKey(event: KeyboardEvent) {
  const step = event.shiftKey ? 48 : 16;
  if (event.key === "ArrowLeft") setWidth(width.value + step);
  else if (event.key === "ArrowRight") setWidth(width.value - step);
  else return;
  event.preventDefault();
  persistWidth();
}

onBeforeUnmount(stopResize);
</script>

<style lang="scss" scoped>
// 首页（未打开工程）右侧的远程侧边栏：与工作区右栏同一形制的悬浮卡（bgSurface、圆角 16、零阴影）。
.harnessSidebar {
  position: relative;
  display: flex;
  flex: 0 0 auto;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgSurface);
  overflow: hidden;

  // 窄屏弹窗内：去掉卡片底，由对话框承载。
  &.floating {
    width: 100%;
    height: min(68vh, 560px);
    border-radius: 0;
    background: transparent;
  }

  .resizeHandle {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    z-index: 1;
    width: 6px;
    cursor: col-resize;
    touch-action: none;

    &:hover { background: var(--uiFillDefault); }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }
  }

  .sidebarClose {
    display: grid;
    flex-shrink: 0;
    place-items: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;

    &:hover {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }
  }
}
</style>
