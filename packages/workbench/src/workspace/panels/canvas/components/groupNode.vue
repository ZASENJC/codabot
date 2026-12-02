<template>
  <div class="groupNode" :class="{ selected, resizing: !!resize }">
    <input
      v-if="editingLabel && !readOnly"
      ref="labelInput"
      v-model="labelDraft"
      class="groupLabelInput nodrag nopan"
      aria-label="分组名称"
      @pointerdown.stop
      @mousedown.stop
      @click.stop
      @dblclick.stop
      @keydown.stop
      @keydown.enter="confirmLabel"
      @keydown.esc.prevent="editingLabel = false"
      @blur="saveLabel" />
    <span v-else class="groupLabel" :tabindex="readOnly ? undefined : 0" :title="readOnly ? data.label || '分组' : `${data.label || '分组'}（双击编辑名称）`" @dblclick.stop="editLabel" @keydown.enter.stop.prevent="editLabel">
      {{ data.label || "分组" }}
    </span>
    <button
      v-for="corner in readOnly ? [] : resizeHandles"
      :key="corner.name"
      class="resizeHandle nodrag nopan"
      :class="[corner.kind, corner.name]"
      type="button"
      :aria-label="`调整分组${corner.label}`"
      @pointerdown.stop.prevent="startResize($event, corner)"
      @pointermove.stop="moveResize"
      @pointerup.stop="finishResize"
      @pointercancel="finishResize"
      @lostpointercapture="finishResize"
      @mousedown.stop
      @click.stop
      @dblclick.stop />
  </div>
</template>

<script setup lang="ts">
import { inject, nextTick, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { useVueFlow, type GraphNode, type NodeProps } from "@vue-flow/core";
import { ElMessage } from "element-plus";

const props = withDefaults(defineProps<NodeProps & { readOnly?: boolean }>(), { readOnly: false });
const flow = useVueFlow();
const batchHistory = inject<((action: () => Promise<void>) => Promise<void>) | undefined>("batchCanvasHistory", undefined);
const editingLabel = ref(false);
const labelDraft = ref("");
const labelInput = ref<HTMLInputElement>();
const resizeHandles = [
  { name: "top", label: "上边框", kind: "resizeEdge", x: 0, y: -1 },
  { name: "right", label: "右边框", kind: "resizeEdge", x: 1, y: 0 },
  { name: "bottom", label: "下边框", kind: "resizeEdge", x: 0, y: 1 },
  { name: "left", label: "左边框", kind: "resizeEdge", x: -1, y: 0 },
  { name: "topLeft", label: "左上角", kind: "resizeCorner", x: -1, y: -1 },
  { name: "topRight", label: "右上角", kind: "resizeCorner", x: 1, y: -1 },
  { name: "bottomLeft", label: "左下角", kind: "resizeCorner", x: -1, y: 1 },
  { name: "bottomRight", label: "右下角", kind: "resizeCorner", x: 1, y: 1 },
] as const;
type ResizeHandle = typeof resizeHandles[number];
const resize = shallowRef<{
  node: GraphNode;
  corner: ResizeHandle;
  element: HTMLElement;
  pointerId: number;
  clientX: number;
  clientY: number;
  position: { x: number; y: number };
  width: number;
  height: number;
  resolve: () => void;
}>();

async function editLabel() {
  if (props.readOnly) return;
  labelDraft.value = props.data.label || "分组";
  editingLabel.value = true;
  await nextTick();
  labelInput.value?.select();
}

function saveLabel() {
  if (props.readOnly || !editingLabel.value) return;
  const label = labelDraft.value.trim();
  if (label) flow.updateNodeData(props.id, { label });
  editingLabel.value = false;
}

function confirmLabel(event: KeyboardEvent) {
  if (props.readOnly || event.isComposing) return;
  event.preventDefault();
  saveLabel();
}

function startResize(event: PointerEvent, corner: ResizeHandle) {
  if (props.readOnly || event.button !== 0 || resize.value) return;
  const node = flow.findNode(props.id);
  if (!node) return;
  const action = () => new Promise<void>(resolve => {
    if (props.readOnly) return resolve();
    const element = event.currentTarget as HTMLElement;
    const host = element.parentElement;
    resize.value = {
      node, corner, element, pointerId: event.pointerId,
      clientX: event.clientX, clientY: event.clientY,
      position: { ...node.position },
      width: node.dimensions.width || host?.offsetWidth || 160,
      height: node.dimensions.height || host?.offsetHeight || 112,
      resolve,
    };
    node.resizing = true;
    element.setPointerCapture(event.pointerId);
  });
  void (batchHistory ? batchHistory(action) : action()).catch(error => {
    finishResize();
    ElMessage.error(error instanceof Error ? error.message : "分组缩放失败");
  });
}

function moveResize(event: PointerEvent) {
  if (props.readOnly) return finishResize();
  const state = resize.value;
  if (!state || event.pointerId !== state.pointerId) return;
  if (flow.findNode(props.id) !== state.node) return finishResize();
  const [gridX = 16, gridY = 16] = flow.snapGrid.value;
  const zoom = flow.viewport.value.zoom || 1;
  const deltaX = (event.clientX - state.clientX) / zoom;
  const deltaY = (event.clientY - state.clientY) / zoom;
  const minWidth = Math.ceil(128 / gridX) * gridX;
  const minHeight = Math.ceil(96 / gridY) * gridY;
  const width = state.corner.x === 0
    ? Math.max(minWidth, Math.round(state.width / gridX) * gridX)
    : Math.max(minWidth, Math.round((state.width + deltaX * state.corner.x) / gridX) * gridX);
  const height = state.corner.y === 0
    ? Math.max(minHeight, Math.round(state.height / gridY) * gridY)
    : Math.max(minHeight, Math.round((state.height + deltaY * state.corner.y) / gridY) * gridY);
  const position = {
    x: state.position.x + (state.corner.x < 0 ? state.width - width : 0),
    y: state.position.y + (state.corner.y < 0 ? state.height - height : 0),
  };
  const dx = position.x - state.node.position.x;
  const dy = position.y - state.node.position.y;
  for (const child of flow.getNodes.value) {
    if (child.parentNode === props.id) flow.updateNode(child.id, { position: { x: child.position.x - dx, y: child.position.y - dy } });
  }
  flow.updateNode(props.id, {
    position,
    style: { ...(typeof state.node.style === "object" ? state.node.style : {}), width: `${width}px`, height: `${height}px` },
  });
  state.node.dimensions = { width, height };
}

function finishResize(event?: PointerEvent) {
  const state = resize.value;
  if (!state || (event && event.pointerId !== state.pointerId)) return;
  resize.value = undefined;
  state.node.resizing = false;
  if (state.element.hasPointerCapture(state.pointerId)) state.element.releasePointerCapture(state.pointerId);
  state.resolve();
}

onBeforeUnmount(() => finishResize());
watch(() => props.readOnly, readOnly => {
  if (!readOnly) return;
  editingLabel.value = false;
  finishResize();
});

watch(
  () => props.readOnly ? [] : flow.getNodes.value.filter(node => node.parentNode === props.id),
  children => {
    if (props.readOnly) return;
    // ACT: 拖动期间保持分组框不变，松手后由工作台统一贴合内容。
    children.forEach(node => { node.expandParent = false; });
  },
  { immediate: true },
);
</script>

<style lang="scss" scoped>
.groupNode {
  position: relative;
  box-sizing: border-box;
  width: 100%;
  height: 100%;
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: color-mix(in oklch, var(--uiFillSubtle), var(--uiBgNode));
  box-shadow: var(--uiSurfaceRim);
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &.selected {
    background: color-mix(in oklch, var(--uiFillDefault), var(--uiBgNode));
  }

  &:hover,
  &.selected,
  &.resizing {
    .resizeHandle.resizeCorner { opacity: 1; }
  }

  .groupLabel,
  .groupLabelInput {
    position: absolute;
    left: 0;
    bottom: calc(100% + 8px);
    height: 22px;
    max-width: 100%;
    line-height: 22px;
  }

  .groupLabel {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    font-weight: 500;
    user-select: none;
    display: inline-block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;

    &:focus-visible {
      outline: none;
      border-radius: var(--uiRadiusSm);
      background: var(--uiBrandTintStrong);
      color: var(--uiTextPrimary);
    }
  }

  .groupLabelInput {
    box-sizing: border-box;
    width: 100%;
    padding: 0 6px;
    border: 0;
    border-radius: var(--uiRadiusSm);
    outline: none;
    background: var(--uiFillDefault);
    caret-color: var(--uiBrand);
    color: var(--uiTextPrimary);
    font-family: inherit;
    font-size: var(--uiFontLabel);
    font-weight: 500;

    &:focus {
      background: var(--uiBgElevated);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
    }
  }

  .resizeHandle {
    position: absolute;
    padding: 0;
    border: 0;
    background: transparent;
    touch-action: none;

    &.resizeEdge {
      z-index: 1;
      &.top { top: -4px; left: 6px; right: 6px; height: 8px; cursor: ns-resize; }
      &.right { top: 6px; right: -4px; bottom: 6px; width: 8px; cursor: ew-resize; }
      &.bottom { right: 6px; bottom: -4px; left: 6px; height: 8px; cursor: ns-resize; }
      &.left { top: 6px; bottom: 6px; left: -4px; width: 8px; cursor: ew-resize; }
    }

    &.resizeCorner {
      z-index: 2;
      width: 8px;
      height: 8px;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrand);
      opacity: 0;

      &:focus-visible { outline: none; opacity: 1; }
      &.topLeft { top: -4px; left: -4px; cursor: nwse-resize; }
      &.topRight { top: -4px; right: -4px; cursor: nesw-resize; }
      &.bottomLeft { bottom: -4px; left: -4px; cursor: nesw-resize; }
      &.bottomRight { bottom: -4px; right: -4px; cursor: nwse-resize; }
    }
  }
}
</style>
