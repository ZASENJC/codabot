<template>
  <teleport to="body">
    <div v-if="narrowScreen && shown" class="agentScrim" aria-hidden="true" @click="visible = false" />
    <el-focus-trap :trapped="narrowScreen && shown" :focusTrapEl="panelElement" @releaseRequested="visible = false">
    <aside
      ref="panelElement"
      v-bind="$attrs"
      v-show="shown"
      id="agentPanel"
      class="floatingAgent"
      :class="{ docked: docked && !narrowScreen, mobileSheet: narrowScreen, dragging: interaction?.mode === 'move' }"
      :style="panelStyle"
      :role="narrowScreen ? 'dialog' : undefined"
      :aria-modal="narrowScreen ? true : undefined"
      tabindex="-1"
      aria-label="AI 对话"
      @pointerdown="startMenuMove"
      @pointermove="moveInteraction"
      @pointerup="stopInteraction"
      @pointercancel="stopInteraction"
      @lostpointercapture="stopInteraction">
      <div v-if="isWindowsWindow && docked && !narrowScreen" class="dockedDragStrip electrobun-webkit-app-region-drag" aria-hidden="true" />
      <div
        v-for="handle in resizeHandles"
        :key="handle.edge"
        class="resizeHandle"
        :class="handle.edge"
        role="separator"
        :aria-label="handle.label"
        :aria-orientation="handle.edge === 'bottom' ? 'horizontal' : 'vertical'"
        :aria-valuemin="Math.min(handle.edge === 'bottom' ? 240 : 320, resizeLimit(handle.edge))"
        :aria-valuemax="resizeLimit(handle.edge)"
        :aria-valuenow="handle.edge === 'bottom' ? height : width"
        tabindex="0"
        @pointerdown.stop="startInteraction($event, handle.edge)"
        @keydown="resizeWithKeyboard($event, handle.edge)" />
      <agent ref="agentView" v-model="visible">
        <template #menuActions>
          <el-button
            v-if="!narrowScreen"
            text
            circle
            :aria-label="docked ? '切换为悬浮' : '停靠到右侧'"
            :title="docked ? '切换为悬浮' : '停靠到右侧'"
            @click="docked = !docked">
            <icon-app-window-bottom-right v-if="docked" :size="17" aria-hidden="true" />
            <icon-layout-sidebar-right v-else :size="17" aria-hidden="true" />
          </el-button>
        </template>
      </agent>
    </aside>
    </el-focus-trap>
  </teleport>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, reactive, ref, shallowRef, watch } from "vue";
import { IconLayoutSidebarRight, IconAppWindowBottomRight } from "@tabler/icons-vue";
import { ElFocusTrap } from "element-plus/es/components/focus-trap/index";
import { useHost } from "../../host";

// 面板挂在 body 上，不在工作区层里；切到 Coda 时隐藏但保持挂载，进行中的对话继续接收。
const { settingsStorage, isWindowsWindow, narrowScreen, appMode, pane, components: { agent } } = useHost();

const layoutKey = "coda:agentLayout";
let savedLayout: { docked?: unknown; width?: unknown; height?: unknown; right?: unknown; bottom?: unknown } = {};
try {
  const value: unknown = JSON.parse(settingsStorage.getItem(layoutKey) ?? "null");
  if (value && typeof value === "object" && !Array.isArray(value)) savedLayout = value;
} catch { /* 无效的布局使用默认值。 */ }
function validSize(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

const { active = true } = defineProps<{ active?: boolean }>();
const visible = defineModel<boolean>({ default: false });
// 分屏时 Work 在任一可见分区里就显示（不论是否活动分区），单屏时等同于 Work 在前台。
const shown = computed(() => visible.value && active && (pane?.isVisible() ?? appMode.value === "work"));
const emit = defineEmits<{ resize: [width: number] }>();
const agentView = ref<{ isBusy(): boolean; stopAll?(): void }>();
const panelElement = ref<HTMLElement>();
defineExpose({
  isBusy: () => agentView.value?.isBusy() ?? false,
  stopAll: () => agentView.value?.stopAll?.(),
});
const docked = ref(savedLayout.docked === true);
// 面板虽传送到 body，停靠时却会挤窄画布，属于 Work 所在分区：按分区尺寸夹边、按分区左上角偏移（单屏时分区就是视口，与 innerWidth / innerHeight 一致）。
function readArea() {
  const { width, height } = pane?.size() ?? { width: window.innerWidth, height: window.innerHeight };
  return { width, height };
}
const viewport = reactive(readArea());
const origin = computed(() => pane?.origin() ?? { left: 0, top: 0 });
// 分区不贴窗口顶边时上方没有交通灯 / 窗口按钮，不必再为它们留高度（与宿主给分区重设 --windowControlsTop 的规则一致）。
const belowWindowTop = computed(() => origin.value.top > 0);
const gap = computed(() => Math.min(15, viewport.width / 2, viewport.height / 2));
const topGap = computed(() => Math.max(gap.value, isWindowsWindow && !belowWindowTop.value ? 40 : 0));
const maxWidth = computed(() => Math.max(0, docked.value ? viewport.width * 0.45 : viewport.width - gap.value * 2));
const preferredWidth = ref(validSize(savedLayout.width) && savedLayout.width > 0 ? savedLayout.width : 420);
const width = computed(() => Math.min(preferredWidth.value, maxWidth.value));
const preferredHeight = ref(validSize(savedLayout.height) && savedLayout.height > 0 ? savedLayout.height : undefined);
const height = computed(() =>
  docked.value ? viewport.height : Math.min(preferredHeight.value ?? viewport.height * 0.8, viewport.height - topGap.value - gap.value)
);
const resizeHandles = computed(
  () =>
    (narrowScreen.value ? [] : [
      { edge: "left", label: "从左侧调整对话宽度" },
      ...(docked.value
        ? []
        : [
            { edge: "right", label: "从右侧调整对话宽度" },
            { edge: "bottom", label: "从下方调整对话高度" },
          ]),
    ]) as { edge: ResizeEdge; label: string }[]
);
const right = ref(validSize(savedLayout.right) ? savedLayout.right : 15);
const bottom = ref(validSize(savedLayout.bottom) ? savedLayout.bottom : 15);
const left = computed(() => Math.max(gap.value, Math.min(viewport.width - width.value - right.value, viewport.width - gap.value - width.value)));
const top = computed(() => Math.max(topGap.value, Math.min(viewport.height - height.value - bottom.value, viewport.height - gap.value - height.value)));
const panelStyle = computed(() => ({
  left: `${origin.value.left + (docked.value ? viewport.width - width.value : left.value)}px`,
  top: `${origin.value.top + (docked.value ? 0 : top.value)}px`,
  width: `${width.value}px`,
  height: `${height.value}px`,
  ...(belowWindowTop.value ? { "--windowControlsTop": "0px" } : {}),
}));
const interaction = shallowRef<{
  mode: "move" | ResizeEdge;
  pointerId: number;
  element: HTMLElement;
  x: number;
  y: number;
  left: number;
  top: number;
  right: number;
  width: number;
  height: number;
}>();
type ResizeEdge = "left" | "right" | "bottom";

function saveLayout() {
  settingsStorage.setItem(layoutKey, JSON.stringify({ docked: docked.value, width: preferredWidth.value, height: preferredHeight.value, right: right.value, bottom: bottom.value }));
}

function movePanel(x: number, y: number) {
  right.value = viewport.width - width.value - Math.max(gap.value, Math.min(x, viewport.width - gap.value - width.value));
  bottom.value = viewport.height - height.value - Math.max(topGap.value, Math.min(y, viewport.height - gap.value - height.value));
}

function resizeAnchor(edge: ResizeEdge) {
  if (docked.value) return viewport.width;
  return edge === "left" ? left.value + width.value : edge === "right" ? left.value : top.value;
}

function resizeLimit(edge: ResizeEdge, anchor = resizeAnchor(edge)) {
  if (edge === "left") return Math.min(maxWidth.value, anchor - (docked.value ? 0 : gap.value));
  return Math.max(0, (edge === "right" ? viewport.width : viewport.height) - gap.value - anchor);
}

function resizePanel(edge: ResizeEdge, value: number, anchor = resizeAnchor(edge)) {
  const x = left.value;
  const y = top.value;
  const limit = resizeLimit(edge, anchor);
  const size = Math.min(limit, Math.max(Math.min(edge === "bottom" ? 240 : 320, limit), value));
  if (edge === "bottom") preferredHeight.value = size;
  else preferredWidth.value = size;
  if (!docked.value) movePanel(edge === "left" ? anchor - width.value : edge === "right" ? anchor : x, edge === "bottom" ? anchor : y);
}

function resizeWithKeyboard(event: KeyboardEvent, edge: ResizeEdge) {
  const keys = edge === "bottom" ? ["ArrowUp", "ArrowDown"] : ["ArrowLeft", "ArrowRight"];
  const direction = keys.indexOf(event.key);
  if (direction < 0) return;
  event.preventDefault();
  const delta = (direction === 0 ? -16 : 16) * (edge === "left" ? -1 : 1);
  resizePanel(edge, (edge === "bottom" ? height.value : width.value) + delta);
  saveLayout();
}

function startMenuMove(event: PointerEvent) {
  const target = event.target as HTMLElement;
  if (!target.closest(".agentMenu") || target.closest("button, input, textarea, select, a, [contenteditable], .el-input, .conversationTitle")) return;
  startInteraction(event, "move");
}

function startInteraction(event: PointerEvent, mode: "move" | ResizeEdge) {
  if (narrowScreen.value || event.button !== 0 || interaction.value || (docked.value && mode !== "left")) return;
  event.preventDefault();
  const element = event.currentTarget as HTMLElement;
  element.setPointerCapture(event.pointerId);
  interaction.value = {
    mode,
    pointerId: event.pointerId,
    element,
    x: event.clientX,
    y: event.clientY,
    left: left.value,
    top: top.value,
    right: docked.value ? viewport.width : left.value + width.value,
    width: width.value,
    height: height.value,
  };
}

function moveInteraction(event: PointerEvent) {
  const current = interaction.value;
  if (!current || current.pointerId !== event.pointerId) return;
  if (current.mode === "move") movePanel(current.left + event.clientX - current.x, current.top + event.clientY - current.y);
  else if (current.mode === "left") resizePanel("left", current.width + current.x - event.clientX, current.right);
  else if (current.mode === "right") resizePanel("right", current.width + event.clientX - current.x, current.left);
  else resizePanel("bottom", current.height + event.clientY - current.y, current.top);
}

function stopInteraction(event?: PointerEvent) {
  const current = interaction.value;
  if (event && current?.pointerId !== event.pointerId) return;
  interaction.value = undefined;
  if (current?.element.hasPointerCapture(current.pointerId)) current.element.releasePointerCapture(current.pointerId);
  if (current?.element === document.activeElement) current.element.blur();
  if (current) saveLayout();
}

let resizeFrame = 0;
function syncViewport() {
  resizeFrame = 0;
  Object.assign(viewport, readArea());
}

function resizeViewport() {
  stopInteraction();
  if (!shown.value) return;
  if (!resizeFrame) resizeFrame = requestAnimationFrame(syncViewport);
}

watch(shown, visibleNow => {
  if (visibleNow) syncViewport();
  else if (resizeFrame) {
    cancelAnimationFrame(resizeFrame);
    resizeFrame = 0;
  }
});
watch([visible, docked, narrowScreen], () => stopInteraction());
watch(docked, saveLayout, { flush: "sync" });
watch(
  () => (visible.value && docked.value && !narrowScreen.value ? width.value : 0),
  (value) => emit("resize", value),
  { immediate: true }
);
window.addEventListener("resize", resizeViewport, { passive: true });
// 拖动分隔条、进出分屏只改分区尺寸，不触发 window resize。
if (pane) watch(() => { const { width, height } = pane.size(); return `${width}x${height}`; }, resizeViewport);
onBeforeUnmount(() => {
  if (resizeFrame) cancelAnimationFrame(resizeFrame);
  stopInteraction();
  window.removeEventListener("resize", resizeViewport);
});
</script>

<style scoped lang="scss">
.agentScrim {
  position: fixed;
  inset: 0;
  z-index: var(--uiZModeOverlay);
  background: var(--uiScrim);
}

.floatingAgent {
  position: fixed;
  z-index: var(--uiZFloatingPanel);
  box-sizing: border-box;
  max-width: 100vw;
  max-height: 100dvh;
  border: 0;
  border-radius: var(--uiRadiusLg);
  background: var(--uiMaterialGlass);
  -webkit-backdrop-filter: blur(16px) saturate(140%);
  backdrop-filter: blur(16px) saturate(140%);
  box-shadow: var(--uiShadowFloat);

  &.docked {
    padding-top: var(--windowControlsTop, 0px);
    border: 0;
    border-radius: 0;
    background: var(--uiBgElevated);
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
    box-shadow: var(--uiShadowFloat);

    .dockedDragStrip {
      position: absolute;
      top: 0;
      right: 0;
      left: 0;
      height: var(--windowControlsTop, 0px);
    }
  }

  :deep(.agent) {
    border-radius: inherit;
  }
  &:not(.docked) :deep(.agentMenu) {
    cursor: grab;
    touch-action: none;
  }

  &.dragging {
    user-select: none;
    :deep(.agentMenu) {
      cursor: grabbing;
    }
  }

  &.mobileSheet {
    z-index: calc(var(--uiZModeOverlay) + 1);
    left: 0 !important;
    top: calc(var(--appTop) + max(12px, env(safe-area-inset-top))) !important;
    width: 100% !important;
    height: calc(var(--appHeight) - max(12px, env(safe-area-inset-top))) !important;
    max-height: none;
    padding-top: 20px;
    padding-bottom: env(safe-area-inset-bottom);
    border-radius: var(--uiRadiusLg) var(--uiRadiusLg) 0 0;
    background: var(--uiBgElevated);
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
    box-shadow: var(--uiShadowModal);

    &::before {
      content: "";
      position: absolute;
      top: 8px;
      left: calc(50% - 18px);
      width: 36px;
      height: 4px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillStrong);
    }
    :deep(.agentMenu) { cursor: default; touch-action: auto; }
  }

  .resizeHandle {
    position: absolute;
    z-index: 1;
    touch-action: none;

    &.left,
    &.right {
      top: 0;
      bottom: 5px;
      width: 5px;
      cursor: ew-resize;
    }

    &.left {
      left: 0;
    }
    &.right {
      right: 0;
    }
    &.bottom {
      right: 0;
      bottom: 0;
      left: 0;
      height: 5px;
      cursor: ns-resize;
    }

    &:focus-visible {
      outline: 0;
      background: var(--uiBrandTint);
    }
  }
}
</style>
