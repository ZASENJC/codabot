<template>
  <div
    v-for="divider in dividers"
    :key="divider.id"
    class="paneDivider"
    :class="[divider.direction, { dragging: draggingId === divider.id }]"
    :style="dividerStyle(divider)"
    role="separator"
    tabindex="0"
    :aria-orientation="divider.direction === 'row' ? 'vertical' : 'horizontal'"
    :aria-label="divider.direction === 'row' ? '调整左右分区宽度' : '调整上下分区高度'"
    aria-valuemin="0"
    aria-valuemax="100"
    :aria-valuenow="Math.round(divider.ratio * 100)"
    @pointerdown="startDrag($event, divider)"
    @dblclick="resetRatio(divider)"
    @keydown="onKeydown($event, divider)">
    <span class="paneDividerHandle" aria-hidden="true" />
  </div>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref } from "vue";
import { paneGap, setSplitRatio, splitLayout, type DividerFrame } from "@/lib/moduleLayout";

// 分屏分区之间的分隔条（docs/moduleSplitDesign.md §2.3）：间隙本身就是分隔条，悬停或拖动时中央出现短胶囊把手；
// 拖动调节比例（受两侧分区最小尺寸约束），双击恢复等分，聚焦后方向键每次 2%、Shift 加方向键 10%。
defineProps<{ dividers: DividerFrame[] }>();

const draggingId = ref<string>();
let stopDrag: (() => void) | undefined;

function dividerStyle(divider: DividerFrame) {
  return {
    left: `${divider.rect.left}px`,
    top: `${divider.rect.top}px`,
    width: `${divider.rect.width}px`,
    height: `${divider.rect.height}px`,
  };
}

function applyRatio(divider: DividerFrame, ratio: number) {
  const clamped = Math.min(divider.max, Math.max(divider.min, ratio));
  splitLayout.value = setSplitRatio(splitLayout.value, divider.id, clamped);
}

function ratioAt(divider: DividerFrame, event: PointerEvent) {
  const row = divider.direction === "row";
  const start = row ? divider.span.left : divider.span.top;
  const total = (row ? divider.span.width : divider.span.height) - paneGap;
  if (total <= 0) return divider.ratio;
  return ((row ? event.clientX : event.clientY) - start - paneGap / 2) / total;
}

function startDrag(event: PointerEvent, divider: DividerFrame) {
  if (event.button !== 0) return;
  event.preventDefault();
  stopDrag?.();
  const target = event.currentTarget as HTMLElement;
  target.setPointerCapture(event.pointerId);
  draggingId.value = divider.id;
  const root = document.documentElement;
  root.classList.add("paneResizing", divider.direction === "row" ? "paneResizingRow" : "paneResizingColumn");
  const onMove = (move: PointerEvent) => applyRatio(divider, ratioAt(divider, move));
  const finish = () => {
    target.removeEventListener("pointermove", onMove);
    target.removeEventListener("pointerup", finish);
    target.removeEventListener("pointercancel", finish);
    target.removeEventListener("lostpointercapture", finish);
    root.classList.remove("paneResizing", "paneResizingRow", "paneResizingColumn");
    draggingId.value = undefined;
    stopDrag = undefined;
  };
  target.addEventListener("pointermove", onMove);
  target.addEventListener("pointerup", finish);
  target.addEventListener("pointercancel", finish);
  target.addEventListener("lostpointercapture", finish);
  stopDrag = finish;
}

function resetRatio(divider: DividerFrame) {
  applyRatio(divider, 0.5);
}

function onKeydown(event: KeyboardEvent, divider: DividerFrame) {
  const row = divider.direction === "row";
  const backward = row ? "ArrowLeft" : "ArrowUp";
  const forward = row ? "ArrowRight" : "ArrowDown";
  if (event.key !== backward && event.key !== forward && event.key !== "Home" && event.key !== "End") return;
  event.preventDefault();
  event.stopPropagation();
  if (event.key === "Home") return applyRatio(divider, divider.min);
  if (event.key === "End") return applyRatio(divider, divider.max);
  const step = event.shiftKey ? 0.1 : 0.02;
  applyRatio(divider, divider.ratio + (event.key === forward ? step : -step));
}

onBeforeUnmount(() => stopDrag?.());
</script>

<style scoped lang="scss">
.paneDivider {
  position: fixed;
  z-index: var(--uiZModeLayer);
  display: flex;
  align-items: center;
  justify-content: center;
  outline: none;
  touch-action: none;

  // 命中区比可见间隙宽一些，方便抓取。
  &::before {
    content: "";
    position: absolute;
    inset: 0;
  }

  &.row {
    cursor: col-resize;

    &::before { inset: 0 -3px; }

    .paneDividerHandle {
      width: 4px;
      height: 32px;
    }
  }

  &.column {
    cursor: row-resize;

    &::before { inset: -3px 0; }

    .paneDividerHandle {
      width: 32px;
      height: 4px;
    }
  }

  .paneDividerHandle {
    position: relative;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillStrong);
    opacity: 0;
    transition: opacity var(--uiDurationFast) var(--uiEaseStandard), background-color var(--uiDurationFast) var(--uiEaseStandard);
  }

  &:hover .paneDividerHandle,
  &:focus-visible .paneDividerHandle {
    opacity: 1;
  }

  &.dragging .paneDividerHandle {
    opacity: 1;
    background: var(--uiTextTertiary);
  }

  @media (prefers-reduced-motion: reduce) {
    .paneDividerHandle {
      transition: none;
    }
  }
}
</style>

<style lang="scss">
// 拖动分隔条期间分区内容不接收指针（画布、终端、内嵌页面不会抢走拖动），光标保持调整形状。
html.paneResizing {
  user-select: none;

  .harnessLayer.paned,
  .botPaneHost.paned {
    pointer-events: none;
  }

  &.paneResizingRow,
  &.paneResizingRow * {
    cursor: col-resize !important;
  }

  &.paneResizingColumn,
  &.paneResizingColumn * {
    cursor: row-resize !important;
  }
}
</style>
