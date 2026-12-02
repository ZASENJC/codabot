<template>
  <div v-if="documentTarget" class="nodeDocumentPlaceholder" :style="canvasSize" aria-hidden="true" />
  <teleport :to="documentTarget ?? 'body'" :disabled="!documentTarget">
  <div
    ref="skeletonElement"
    v-bind="$attrs"
    class="nodeSkeleton"
    :class="{
      documentNode: documentTarget,
      selected: node.selected,
      resizing: !!resize,
      running: isRunning,
    }"
    :style="skeletonStyle"
    @wheel.capture="zoomCanvas"
    @gesturestart.capture="zoomCanvas"
    @gesturechange.capture="zoomCanvas"
    @gestureend.capture="zoomCanvas"
    @dblclick.stop="openViewer"
    @click="$event.ctrlKey && focusNode($event)"
    @contextmenu="documentTarget && openMenu($event)">
    <el-dropdown
      v-if="!readOnly"
      ref="menu"
      trigger="contextmenu"
      virtualTriggering
      :virtualRef="menuAnchor"
      placement="bottom-start"
      popperClass="nodeContextMenuPopper"
      :showArrow="false"
      :showTimeout="0"
      :hideTimeout="0"
      @command="handleCommand"
      @visibleChange="onMenuVisibleChange">
      <template #dropdown>
        <el-dropdown-menu class="nodeContextMenu">
          <el-dropdown-item command="rename" :icon="IconPencil">重命名节点</el-dropdown-item>
          <el-dropdown-item command="refresh" :icon="IconRefresh" :disabled="loading || reloading || !reloadRemoteNode">刷新节点</el-dropdown-item>
          <el-dropdown-item v-if="!documentTarget && fullscreenVisible && downloadUrl" command="preview" :icon="IconMaximize">全屏预览</el-dropdown-item>
          <el-dropdown-item v-if="assetOutputs.length && saveNodeToAssets" command="saveAsset" :icon="IconFolderPlus">保存到素材库</el-dropdown-item>
          <el-dropdown-item :divided="!!(assetOutputs.length && saveNodeToAssets)" command="copy" :icon="IconCopy">复制节点</el-dropdown-item>
          <el-dropdown-item command="duplicate" :icon="IconCopyPlus">创建副本</el-dropdown-item>
          <el-dropdown-item command="clipboard" :icon="IconCopy" :disabled="!copyNodeToClipboard || copyingToClipboard">
            复制到剪贴板
          </el-dropdown-item>
          <el-dropdown-item
            v-if="!documentTarget"
            command="colorMenu"
            :icon="IconPalette"
            @mouseenter="colorMenuVisible = true">
            <el-popover
              v-model:visible="colorMenuVisible"
              trigger="hover"
              placement="right-start"
              :width="184"
              :offset="8"
              :showArrow="false"
              :showAfter="0"
              :hideAfter="120">
              <template #reference>
                <span class="colorMenuTrigger">
                  <span>节点颜色</span>
                  <span class="currentColorDot" :style="{ background: `var(--uiNode${effectiveColorIndex}Mid)` }" aria-hidden="true" />
                  <icon-chevron-right class="submenuArrow" :size="14" aria-hidden="true" />
                </span>
              </template>
              <div class="nodeColorPalette" role="menu" aria-label="节点颜色" @click.stop @keydown.stop>
                <div class="colorGrid">
                  <button
                    v-for="swatch in nodeColorOptions"
                    :key="swatch.index"
                    type="button"
                    class="colorDotButton"
                    :class="{ active: effectiveColorIndex === swatch.index, manual: manualColorIndex === swatch.index }"
                    :style="{ '--dotColor': `var(--uiNode${swatch.index}Mid)` }"
                    :title="swatch.label"
                    :aria-label="swatch.label"
                    :aria-pressed="manualColorIndex === swatch.index"
                    @click="selectNodeColor(swatch.index)">
                    <icon-check v-if="effectiveColorIndex === swatch.index" :size="12" />
                  </button>
                </div>
                <button
                  type="button"
                  class="resetColorButton"
                  :disabled="manualColorIndex === undefined"
                  @click="selectNodeColor(undefined)">
                  恢复自动颜色
                </button>
              </div>
            </el-popover>
          </el-dropdown-item>
          <el-dropdown-item divided command="delete" class="deleteNodeItem" :icon="IconTrash">删除节点</el-dropdown-item>
        </el-dropdown-menu>
      </template>
    </el-dropdown>
    <div
      v-if="!readOnly && (documentTarget || (topVisible && slotsVisible))"
      class="floatingSlot topSlot nodrag nopan nowheel"
      :style="{ width: typeof topWidth === 'number' ? `${topWidth}px` : topWidth }"
      @pointerdown.stop
      @mousedown.stop
      @dblclick.stop
      @keydown.stop
      @contextmenu.stop>
      <slot name="top">
        <el-card class="mediaToolbar" shadow="never" :bodyStyle="{ padding: '4px' }">
          <el-button
            :icon="IconFolderPlus"
            :disabled="!assetOutputs.length || !saveNodeToAssets"
            text
            title="添加到素材库"
            aria-label="添加到素材库"
            @click.stop="handleCommand('saveAsset')">添加到素材库</el-button>
          <slot name="topActions" />
          <slot name="topRightActions" />
          <el-button
            :tag="downloadUrl ? 'a' : 'button'"
            :href="downloadUrl || undefined"
            :download="downloadName"
            :icon="IconDownload"
            :disabled="!downloadUrl"
            :loading="downloading"
            :aria-busy="downloading"
            text
            :title="downloading ? '正在保存…' : '下载'"
            aria-label="下载"
            @downloadstate="downloading = $event.detail"
            @click.stop />
          <el-button
            v-if="fullscreenVisible"
            :icon="IconMaximize"
            :disabled="!downloadUrl"
            text
            title="全屏"
            aria-label="全屏"
            @click.stop="emit('fullscreen')" />
        </el-card>
      </slot>
    </div>
    <div
      v-if="!readOnly && $slots.bottom && (documentTarget || (bottomVisible && slotsVisible))"
      class="floatingSlot bottomSlot nodrag nopan nowheel"
      :style="{ width: typeof bottomWidth === 'number' ? `${bottomWidth}px` : bottomWidth }"
      @pointerdown.stop
      @mousedown.stop
      @dblclick.stop
      @keydown.stop
      @contextmenu.stop>
      <slot name="bottom" />
    </div>
    <div v-show="!documentTarget" class="titleBar">
      <span class="serialBadge" :aria-label="`节点编号 #${displaySerial}`">#{{ displaySerial }}</span>
      <component :is="icon" v-if="icon" class="titleIcon" :size="16" :stroke="1.75" aria-hidden="true" />
      <input
        v-if="editingLabel && !readOnly"
        ref="labelInput"
        v-model="labelDraft"
        class="labelInput nodrag nopan"
        aria-label="节点名称"
        @pointerdown.stop
        @mousedown.stop
        @dblclick.stop
        @keydown.stop
        @keydown.enter="confirmLabel"
        @keydown.esc.prevent="editingLabel = false"
        @blur="saveLabel" />
      <span
        v-else
        class="labelText"
        :tabindex="readOnly ? undefined : 0"
        :title="readOnly ? label : `${label}（双击编辑名称）`"
        @dblclick="!readOnly && ($event.stopPropagation(), editLabel())"
        @keydown.enter.stop.prevent="editLabel">
        {{ label }}
      </span>
      <div v-if="!readOnly" class="nodeActions nodrag nopan" @pointerdown.stop @mousedown.stop @dblclick.stop>
        <el-button class="touchNodeMenu" :icon="IconDots" text aria-label="节点操作" @click.stop="openMenu" />
        <el-button
          :icon="IconRefresh"
          :loading="loading || reloading"
          :disabled="loading || !reloadRemoteNode"
          text
          title="刷新节点"
          aria-label="刷新节点"
          @click.stop="reloadNode" />
        <el-button :icon="IconTrash" text title="移除节点" aria-label="移除节点" @click.stop="deleteNode" :loading="deleting" />
      </div>
    </div>
    <div class="cardContainer">
      <el-card
        class="contentCard"
        :class="{ selected: node.selected }"
        shadow="never"
        :bodyStyle="{ padding: '4px 12px 12px' }"
        :style="{ minHeight: `${cardHeight}px` }">
        <div v-if="isRunning" class="runningTrack" role="progressbar" aria-label="节点运行中">
          <span class="runningBar" aria-hidden="true" />
        </div>
        <div v-if="loading" class="loadingContent" role="status" aria-label="节点加载中">
          <icon-loader2 class="loadingIcon" :size="24" aria-hidden="true" />
          <span>加载中...</span>
        </div>
        <div v-else-if="previewReady || documentTarget" class="nodeBodySlot">
          <slot />
        </div>
      </el-card>
      <button
        v-for="corner in readOnly || documentTarget ? [] : resizeHandles"
        :key="corner.name"
        class="resizeHandle nodrag nopan"
        :class="[corner.kind, corner.name]"
        type="button"
        :aria-label="`调整节点${corner.label}`"
        @pointerdown.stop.prevent="startResize($event, corner)"
        @pointermove.stop="moveResize"
        @pointerup.stop="finishResize"
        @pointercancel="finishResize"
        @lostpointercapture="finishResize"
        @mousedown.stop
        @click.stop
        @dblclick.stop />
      <template v-for="group in handleGroups" :key="group.type">
        <handle
          v-for="(item, index) in group.items"
          :id="item.id"
          :key="item.id"
          v-show="!documentTarget"
          class="nodeHandle"
          :class="{
            connected: isHandleConnected(item),
            connectedNodeActive: isHandleNodeActive(item),
            linking: localStartHandle?.id === item.id && localStartHandle.type === group.type,
          }"
          :type="group.type"
          :connectable="!readOnly && !loading"
          :position="group.position"
          :isValidConnection="validateConnection"
          :data-connection-status="getHandleStatus(item)"
          :style="{ top: `${((index + 1) / (group.items.length + 1)) * 100}%` }"
          :title="`${item.label ?? item.id} · ${Array.isArray(item.dataType) ? item.dataType.join(' / ') : item.dataType}`"
          :aria-label="`${item.label ?? item.id} · ${Array.isArray(item.dataType) ? item.dataType.join(' / ') : item.dataType}`"
          @pointermove="moveHandle"
          @pointerleave="resetHandle"
          @pointercancel="resetHandle">
          <span class="handleDot" aria-hidden="true" />
        </handle>
      </template>
    </div>
  </div>
  </teleport>
</template>

<script setup lang="ts">
import { computed, inject, nextTick, onScopeDispose, ref, shallowRef, watch, watchEffect, type Component, type ShallowRef } from "vue";
import { Handle, Position, getTransformForBounds, pointToRendererPoint, useNode, useVueFlow, wheelDelta } from "@vue-flow/core";
import {
  IconRefresh,
  IconTrash,
  IconCopy,
  IconCopyPlus,
  IconFolderPlus,
  IconDownload,
  IconMaximize,
  IconLoader2,
  IconPalette,
  IconChevronRight,
  IconCheck,
  IconDots,
  IconPencil,
} from "@tabler/icons-vue";
import { ElCard, ElButton, ElDropdown, ElDropdownMenu, ElDropdownItem, ElPopover, ElMessage } from "element-plus";
import type { DropdownInstance } from "element-plus";
import { getCardScale, validateConnection } from "./connection";
import { useNodeEvent } from "./nodeEvent";
import type { NodeConnectionFeedback, NodeData, NodeHandle } from "./connection";
import type { NodeOutput } from "./values";
import type { NodeDocumentContext } from "./nodeDocument";

defineOptions({ inheritAttrs: false });

const topVisible = defineModel<boolean>("topVisible", { default: false });
const bottomVisible = defineModel<boolean>("bottomVisible", { default: false });
const emit = defineEmits<{ fullscreen: [] }>();
const downloading = ref(false);
const props = withDefaults(
  defineProps<
    NodeData & {
      icon?: Component;
      loading?: boolean;
      running?: boolean;
      readOnly?: boolean;
      previewReady?: boolean;
      topWidth?: string | number;
      bottomWidth?: string | number;
      downloadUrl?: string;
      downloadName?: string;
      fullscreenVisible?: boolean;
    }
  >(),
  {
    label: "未命名节点",
    handles: () => [],
    outputs: () => ({}),
    running: false,
    previewReady: true,
    readOnly: false,
    fullscreenVisible: true,
    topWidth: "20vw",
    bottomWidth: "20vw",
  }
);
const isRunning = computed(() => Boolean(props.loading || props.running));
const nodeColorOptions = [
  { index: 0, label: "琥珀" },
  { index: 1, label: "黄" },
  { index: 2, label: "黄绿" },
  { index: 3, label: "绿" },
  { index: 4, label: "翠绿" },
  { index: 5, label: "青绿" },
  { index: 6, label: "青" },
  { index: 7, label: "天蓝" },
  { index: 8, label: "蓝" },
  { index: 9, label: "靛" },
  { index: 10, label: "紫" },
  { index: 11, label: "粉" },
] as const;

const handleGroups = computed(() => [
  { type: "target" as const, position: Position.Left, items: props.handles.filter((item) => item.type === "target") },
  { type: "source" as const, position: Position.Right, items: props.handles.filter((item) => item.type === "source") },
]);
const cardScale = computed(() => getCardScale(node));
const cardHeight = computed(() => Math.ceil(Math.max(112 * cardScale.value, ...handleGroups.value.map((group) => (group.items.length + 1) * 44)) / 16) * 16);
const { id: nodeId, node } = useNode();
const batchHistory = inject<((action: () => Promise<void>) => Promise<void>) | undefined>("batchCanvasHistory", undefined);
const documentContext = inject<NodeDocumentContext | undefined>("nodeDocument", undefined);
const documentTarget = computed(() => props.readOnly ? undefined : documentContext?.targets.get(nodeId));
const skeletonElement = ref<HTMLElement>();
const canvasSize = shallowRef<{ width: string; height: string }>();
const colorMenuVisible = ref(false);

const displaySerial = computed(() => {
  const raw = Number((node as typeof node & { serial?: number }).serial);
  return Number.isInteger(raw) && raw > 0 ? raw : 1;
});
const manualColorIndex = computed(() => {
  const raw = Number((node as typeof node & { colorIndex?: number }).colorIndex);
  return Number.isInteger(raw) && raw >= 0 && raw < 12 ? raw : undefined;
});
const effectiveColorIndex = computed(() => manualColorIndex.value ?? (((displaySerial.value - 1) * 5) % 12));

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
  node: typeof node;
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
const nodeStyle = computed(() => (typeof node.style === "function" ? node.style(node) : node.style) ?? {});
const skeletonStyle = computed(() => {
  const colorVars = {
    "--uiNodeTint": `var(--uiNode${effectiveColorIndex.value}Tint)`,
    "--uiNodeText": `var(--uiNode${effectiveColorIndex.value}Text)`,
    "--uiNodeMid": `var(--uiNode${effectiveColorIndex.value}Mid)`,
    "--uiNodeSelected": `var(--uiNode${effectiveColorIndex.value}Selected)`,
    "--nodeCardScale": cardScale.value,
  };
  if (documentTarget.value) return colorVars;
  return {
    ...colorVars,
    ...(nodeStyle.value.width ? { width: "100%" } : {}),
    ...(nodeStyle.value.height ? { height: "100%", "--nodeMediaMaxHeight": "none" }
      : cardScale.value !== 1 ? { "--nodeMediaMaxHeight": `${240 * cardScale.value}px` } : {}),
  };
});
let documentLease: symbol | undefined;
function mountDocument(target: HTMLElement) {
  if (props.readOnly) throw new Error("只读节点不能挂载到工作区文档");
  const element = skeletonElement.value;
  if (!documentContext || !element || !target.isConnected) throw new Error("节点视图尚未就绪");
  if (!documentTarget.value) canvasSize.value = {
    width: `${element.offsetWidth || node.dimensions.width || 224}px`,
    height: `${element.offsetHeight || node.dimensions.height || 144}px`,
  };
  const lease = Symbol();
  documentLease = lease;
  // ACT: 只移动原节点的界面，保留工作台中的运行实例和尺寸；同一节点仅允许一个文档显示位置。
  documentContext.targets.set(nodeId, target);
  return () => {
    if (documentLease !== lease) return;
    documentLease = undefined;
    documentContext.targets.delete(nodeId);
    void nextTick(() => {
      if (!documentTarget.value) updateNodeInternals([nodeId]);
    });
  };
}
watch(() => props.loading, loading => {
  if (props.readOnly) return;
  if (loading) {
    if (documentContext?.mounts.get(nodeId) === mountDocument) documentContext.mounts.delete(nodeId);
  } else documentContext?.mounts.set(nodeId, mountDocument);
}, { immediate: true });
onScopeDispose(() => {
  finishResize();
  documentLease = undefined;
  if (documentContext?.mounts.get(nodeId) !== mountDocument) return;
  documentContext.mounts.delete(nodeId);
  documentContext.targets.delete(nodeId);
});
const selectionConnection = inject<ShallowRef<NodeConnectionFeedback | undefined> | undefined>("selectionConnection", undefined);
const nodeEvent = useNodeEvent();
if (!props.readOnly) node.isValidTargetPos = (...args) => !props.readOnly && nodeEvent.emit("canConnect", ...args);
const {
  d3Zoom,
  d3Selection,
  zoomActivationKeyCode,
  zoomOnPinch,
  snapGrid,
  setViewport,
  minZoom,
  maxZoom,
  viewport,
  vueFlowRef,
  addNodes,
  addEdges,
  toObject,
  getNodes,
  getSelectedNodes,
  findNode,
  updateNode,
  addSelectedNodes,
  removeSelectedElements,
  removeNodes,
  removeEdges,
  updateNodeInternals,
  connectionLookup,
  connectionStartHandle,
  connectionEndHandle,
  connectionStatus,
  onPaneClick,
  onPaneContextMenu,
  onSelectionContextMenu,
  onConnectStart,
  onMoveStart,
  onNodeContextMenu,
  onNodeDragStart,
  onNodeDragStop,
  onNodeClick,
  onSelectionStart,
  onSelectionEnd,
  userSelectionActive,
} = useVueFlow();
const localStartHandle = computed(() => (connectionStartHandle.value?.nodeId === nodeId ? connectionStartHandle.value : undefined));
const localEndHandle = computed(() => (connectionEndHandle.value?.nodeId === nodeId ? connectionEndHandle.value : undefined));
const localSelectionConnection = computed(() => (selectionConnection?.value?.nodeId === nodeId ? selectionConnection.value : undefined));
const connectedHandles = computed<Set<string>>((previous) => {
  const connected = new Set(
    props.handles.filter((item) => connectionLookup.value.get(`${nodeId}-${item.type}-${item.id}`)?.size).map((item) => `${item.type}-${item.id}`)
  );
  return previous?.size === connected.size && [...connected].every((key) => previous.has(key)) ? previous : connected;
});

function onMenuVisibleChange(visible: boolean) {
  if (!visible) colorMenuVisible.value = false;
}

function selectNodeColor(index?: number) {
  if (props.readOnly) return;
  if (index === undefined) Reflect.deleteProperty(node, "colorIndex");
  else Reflect.set(node, "colorIndex", index);
  colorMenuVisible.value = false;
  menu.value?.handleClose();
}

function openViewer() {
  // 与顶部"全屏"按钮同条件，复用各节点自身的查看器（图片预览、视频全屏、文本全屏）。
  if (!props.readOnly && !documentTarget.value && props.fullscreenVisible && props.downloadUrl) emit("fullscreen");
}

async function focusNode(event: MouseEvent) {
  if (documentTarget.value) return;
  const element = event.currentTarget as HTMLElement;
  await nextTick();
  const flowElement = vueFlowRef.value;
  if (!flowElement || !element.isConnected) return;
  const flowRect = flowElement.getBoundingClientRect();
  const agentWidth = Math.max(0, parseFloat(getComputedStyle(flowElement).getPropertyValue("--agentWidth")) || 0);
  const availableWidth = flowRect.width - agentWidth;
  if (availableWidth <= 0 || flowRect.height <= 0) return;
  const rects = [element, ...element.querySelectorAll<HTMLElement>(":scope > .floatingSlot")]
    .filter((item) => item.getClientRects().length)
    .map((item) => item.getBoundingClientRect());
  const left = Math.min(...rects.map((rect) => rect.left));
  const top = Math.min(...rects.map((rect) => rect.top));
  const origin = pointToRendererPoint({ x: left - flowRect.left, y: top - flowRect.top }, viewport.value);
  const targetViewport = getTransformForBounds(
    {
      ...origin,
      width: (Math.max(...rects.map((rect) => rect.right)) - left) / viewport.value.zoom,
      height: (Math.max(...rects.map((rect) => rect.bottom)) - top) / viewport.value.zoom,
    },
    availableWidth, flowRect.height, minZoom.value, maxZoom.value, 0.2
  );
  await setViewport(targetViewport, { duration: 300 });
}

let gestureScale: number | undefined;
function zoomCanvas(event: WheelEvent | (Event & { scale: number; clientX?: number; clientY?: number })) {
  if (event.type === "gestureend") gestureScale = undefined;
  else if (event.type === "gesturestart" && "scale" in event && Number.isFinite(event.scale) && event.scale > 0) {
    gestureScale = event.scale;
  }
  if (documentTarget.value || document.fullscreenElement || !d3Zoom.value || !d3Selection.value) return;
  let factor: number;
  if ("scale" in event) {
    if (!zoomOnPinch.value || !Number.isFinite(event.scale) || event.scale <= 0) return;
    factor = event.type === "gesturechange" && gestureScale !== undefined && gestureScale > 0 ? event.scale / gestureScale : 1;
    gestureScale = event.type === "gestureend" ? undefined : event.scale;
  } else {
    if (!(zoomActivationKeyCode.value === true || (event.ctrlKey && zoomOnPinch.value))) return;
    factor = gestureScale !== undefined && event.ctrlKey ? 1 : 2 ** wheelDelta(event);
  }
  const bounds = d3Selection.value.node()?.getBoundingClientRect();
  if (!bounds) return;
  event.preventDefault();
  event.stopPropagation();
  if (!Number.isFinite(factor) || factor <= 0 || factor === 1) return;
  const x = typeof event.clientX === "number" && (event.clientX || event.clientY) ? event.clientX : bounds.left + bounds.width / 2;
  const y = typeof event.clientY === "number" && (event.clientX || event.clientY) ? event.clientY : bounds.top + bounds.height / 2;
  d3Zoom.value.scaleBy(d3Selection.value, factor, [x - bounds.left, y - bounds.top]);
}

function startResize(event: PointerEvent, corner: ResizeHandle) {
  if (props.readOnly || documentTarget.value || event.button !== 0 || resize.value) return;
  if (findNode(nodeId) !== node) return;
  const action = () => new Promise<void>(resolve => {
    if (props.readOnly || documentTarget.value) return resolve();
    const element = event.currentTarget as HTMLElement;
    const host = skeletonElement.value;
    resize.value = {
      node, corner, element, pointerId: event.pointerId,
      clientX: event.clientX, clientY: event.clientY,
      position: { ...node.position },
      width: node.dimensions.width || host?.offsetWidth || 224,
      height: node.dimensions.height || host?.offsetHeight || 36 + cardHeight.value,
      resolve,
    };
    node.resizing = true;
    element.setPointerCapture(event.pointerId);
  });
  void (batchHistory ? batchHistory(action) : action()).catch(error => {
    finishResize();
    ElMessage.error(error instanceof Error ? error.message : "节点缩放失败");
  });
}

function moveResize(event: PointerEvent) {
  if (props.readOnly || documentTarget.value) return finishResize();
  const state = resize.value;
  if (!state || event.pointerId !== state.pointerId) return;
  if (findNode(nodeId) !== state.node) return finishResize();
  const [gridX = 16, gridY = 16] = snapGrid.value;
  const zoom = viewport.value.zoom || 1;
  const deltaX = (event.clientX - state.clientX) / zoom;
  const deltaY = (event.clientY - state.clientY) / zoom;
  const minWidth = Math.ceil(160 / gridX) * gridX;
  const minHeight = Math.ceil((36 + cardHeight.value) / gridY) * gridY;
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
  updateNode(nodeId, {
    position,
    style: { ...(typeof state.node.style === "object" ? state.node.style : {}), width: `${width}px`, height: `${height}px` },
  });
  state.node.dimensions = { width, height };
  updateNodeInternals([nodeId]);
}

function finishResize(event?: PointerEvent) {
  const state = resize.value;
  if (!state || (event && event.pointerId !== state.pointerId)) return;
  resize.value = undefined;
  state.node.resizing = false;
  if (state.element.hasPointerCapture(state.pointerId)) state.element.releasePointerCapture(state.pointerId);
  if (!documentTarget.value && findNode(nodeId) === state.node) updateNodeInternals([nodeId]);
  state.resolve();
}

watch([() => props.readOnly, documentTarget], ([readOnly, target]) => {
  if (!readOnly && !target) return;
  editingLabel.value = false;
  finishResize();
});

const slotsHiddenByInteraction = ref(false);
// ACT: 多选只操作节点；未选中的节点仍可通过 v-model 主动打开槽位。
const slotsVisible = computed(() => !slotsHiddenByInteraction.value && !resize.value && !node.dragging && !userSelectionActive.value && (!node.selected || getSelectedNodes.value.length <= 1));
watch(() => [node.selected, getSelectedNodes.value.length], () => {
  slotsHiddenByInteraction.value = false;
}, { flush: "sync" });
onSelectionStart(() => {
  slotsHiddenByInteraction.value = true;
});
onSelectionEnd(() => {
  slotsHiddenByInteraction.value = false;
});
onNodeDragStart(({ nodes }) => {
  if (nodes.some((item) => item.id === nodeId)) slotsHiddenByInteraction.value = true;
});
onNodeDragStop(() => {
  slotsHiddenByInteraction.value = false;
});
onNodeClick(({ node: clickedNode }) => {
  if (clickedNode.id === nodeId) slotsHiddenByInteraction.value = false;
});
const editingLabel = ref(false);
const labelDraft = ref("");
const labelInput = ref<HTMLInputElement>();

const reloadRemoteNode = inject<((type: string) => Promise<void>) | undefined>("reloadRemoteNode", undefined);
const reloading = ref(false);
const deleting = ref(false);
const menu = ref<DropdownInstance>();
const menuAnchor = shallowRef({ getBoundingClientRect: () => new DOMRect() });
onPaneClick(() => menu.value?.handleClose());
onPaneContextMenu(() => menu.value?.handleClose());
onSelectionContextMenu(() => menu.value?.handleClose());
onConnectStart(() => menu.value?.handleClose());
onMoveStart(() => menu.value?.handleClose());
onNodeContextMenu(({ event, node }) => {
  if (node.id === nodeId) void openMenu(event);
  else menu.value?.handleClose();
});

async function reloadNode() {
  if (props.readOnly || !reloadRemoteNode || reloading.value) return;
  reloading.value = true;
  try {
    await reloadRemoteNode(node.type);
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : "节点刷新失败");
  } finally {
    reloading.value = false;
  }
}

async function openMenu(event: MouseEvent | TouchEvent) {
  if (props.readOnly) return;
  event.preventDefault();
  if (documentTarget.value) event.stopPropagation();
  menu.value?.handleClose();
  const point = "changedTouches" in event ? event.changedTouches[0] : event;
  if (!point) return;
  menuAnchor.value = { getBoundingClientRect: () => new DOMRect(point.clientX, point.clientY, 0, 0) };
  await nextTick();
  menu.value?.handleOpen();
}

async function deleteNode() {
  if (props.readOnly || deleting.value) return;
  deleting.value = true;
  try {
    await nodeEvent.emit("delete");
    removeNodes(nodeId);
  } catch (error) {
    const message = (error as { response?: { data?: { message?: string } } })?.response?.data?.message;
    ElMessage.error(message || (error instanceof Error ? error.message : "节点删除失败"));
  } finally {
    deleting.value = false;
  }
}

const copyNodeToClipboard = inject<((node: { type?: string; data: NodeData }) => Promise<void>) | undefined>("copyNodeToClipboard", undefined);
const copyingToClipboard = ref(false);
const saveNodeToAssets = inject<((label: string, outputs: { label: string; output: NodeOutput }[]) => void) | undefined>(
  "saveNodeToAssets",
  undefined
);
const assetOutputs = computed(() =>
  props.handles.flatMap((handle) => {
    const output = props.outputs[handle.id];
    if (handle.type !== "source" || !output || (output.dataType === "STRING" && !output.value.trim())) return [];
    return [{ label: handle.label ?? handle.id, output }];
  })
);

async function handleCommand(command: string) {
  if (props.readOnly) return;
  if (command === "rename") { editLabel(); return; }
  if (command === "refresh") { await reloadNode(); return; }
  if (command === "preview") { openViewer(); return; }
  if (command === "colorMenu") {
    colorMenuVisible.value = !colorMenuVisible.value;
    return;
  }
  if (command === "saveAsset") saveNodeToAssets?.(props.label, assetOutputs.value);
  if (command === "clipboard" && copyNodeToClipboard && !copyingToClipboard.value) {
    copyingToClipboard.value = true;
    try {
      const patch = await nodeEvent.emit("copy");
      const data = { ...node.data, ...patch };
      await copyNodeToClipboard({ type: node.type, data });
      ElMessage.success("已复制到剪贴板");
    } catch (error) {
      ElMessage.error(error instanceof Error ? error.message : "节点复制失败");
    } finally {
      copyingToClipboard.value = false;
    }
  }
  if (command === "delete") void deleteNode();
  if (command === "copy" || command === "duplicate") {
    let data: NodeData;
    try {
      const patch = await nodeEvent.emit("copy");
      data = JSON.parse(JSON.stringify({ ...node.data, ...patch }));
    } catch (error) {
      ElMessage.error(error instanceof Error ? error.message : "节点复制失败");
      return;
    }
    if (findNode(nodeId) !== node) return;
    const id = crypto.randomUUID();
    const incomingEdges = command === "duplicate" ? toObject().edges.filter((edge) => edge.target === nodeId) : [];
    const copyPosition = { x: node.position.x, y: node.position.y + node.dimensions.height + 32 };
    const nearbyNodes = getNodes.value
      .filter(
        (item) =>
          item.parentNode === node.parentNode &&
          item.position.x < copyPosition.x + node.dimensions.width &&
          item.position.x + item.dimensions.width > copyPosition.x
      )
      .sort((a, b) => a.position.y - b.position.y);
    for (const item of nearbyNodes) {
      if (copyPosition.y < item.position.y + item.dimensions.height + 32 && copyPosition.y + node.dimensions.height + 32 > item.position.y)
        copyPosition.y = item.position.y + item.dimensions.height + 32;
    }
    removeSelectedElements();
    addNodes({
      id,
      zIndex: node.zIndex,
      type: node.type,
      position: copyPosition,
      style: typeof node.style === "object" && node.style ? { ...node.style } : undefined,
      data: { ...data, label: `${props.label} - 副本` },
      parentNode: node.parentNode,
    });
    await nextTick();
    addSelectedNodes([findNode(id)!]);
    addEdges(incomingEdges.map((edge) => ({ ...JSON.parse(JSON.stringify(edge)), id: crypto.randomUUID(), target: id, selected: false })));
  }
}

async function editLabel() {
  if (props.readOnly) return;
  labelDraft.value = props.label;
  editingLabel.value = true;
  await nextTick();
  labelInput.value?.select();
}

function saveLabel() {
  if (props.readOnly || !editingLabel.value) return;
  const label = labelDraft.value.trim();
  if (label) node.data.label = label;
  editingLabel.value = false;
}

function confirmLabel(event: KeyboardEvent) {
  if (props.readOnly || event.isComposing) return;
  event.preventDefault();
  saveLabel();
}

function moveHandle(event: PointerEvent) {
  if (event.pointerType === "touch") return;
  const element = event.currentTarget as HTMLElement;
  const rect = element.getBoundingClientRect();
  if (!rect.width || !rect.height) return;
  // 以 Handle 中心为原点，按工作台缩放还原距离，限制总偏移半径为 4px。
  const x = ((event.clientX - rect.left - rect.width / 2) / rect.width) * 14;
  const y = ((event.clientY - rect.top - rect.height / 2) / rect.height) * 14;
  const strength = Math.min(0.25, 4 / (Math.hypot(x, y) || 1));
  element.style.setProperty("--handleX", `${x * strength}px`);
  element.style.setProperty("--handleY", `${y * strength}px`);
}

function resetHandle(event: PointerEvent) {
  const element = event.currentTarget as HTMLElement;
  element.style.removeProperty("--handleX");
  element.style.removeProperty("--handleY");
}

function isHandleConnected(item: NodeHandle) {
  return connectedHandles.value.has(`${item.type}-${item.id}`);
}

function isHandleNodeActive(item: NodeHandle) {
  const connections = connectionLookup.value.get(`${nodeId}-${item.type}-${item.id}`);
  if (!connections?.size) return false;
  if (node.selected || node.dragging) return true;
  for (const connection of connections.values()) {
    const otherNode = findNode(item.type === "source" ? connection.target : connection.source);
    if (otherNode?.selected || otherNode?.dragging) return true;
  }
  return false;
}

function getHandleStatus(item: NodeHandle) {
  const selection = localSelectionConnection.value;
  if (selection?.handles.some((handle) => handle.id === item.id && handle.type === item.type)) return selection.status;
  const target = localEndHandle.value;
  return target?.id === item.id && target.type === item.type ? connectionStatus.value : null;
}

watchEffect(() => {
  if (props.readOnly || props.loading) return;
  // 仅同步端口快照供跨节点校验；端口状态由具体 node 维护。
  if (JSON.stringify(node.data.handles) !== JSON.stringify(props.handles)) node.data.handles = props.handles.map((item) => ({ ...item }));
});
watchEffect(() => {
  if (props.readOnly || props.loading) return;
  // 输出由 node 持有，工作台仅共享当前值；不使用 JSON 比较或触发端口重测。
  node.data.outputs = props.outputs;
});
// 比较内容，避免内联数组的新引用触发渲染循环。
watch(
  () => JSON.stringify([props.label, props.handles, props.readOnly]),
  () => {
    if (props.readOnly || props.loading) return;
    removeEdges((edges) =>
      edges.filter(
        (edge) =>
          (edge.source === nodeId && !props.handles.some((item) => item.type === "source" && item.id === edge.sourceHandle)) ||
          (edge.target === nodeId && !props.handles.some((item) => item.type === "target" && item.id === edge.targetHandle))
      )
    );
    if (!documentTarget.value) updateNodeInternals([nodeId]);
  },
  { flush: "post" }
);
</script>

<style scoped lang="scss">
.nodeSkeleton {
  position: relative;
  display: flex;
  flex-direction: column;
  box-sizing: border-box;
  width: calc(224px * var(--nodeCardScale, 1));
  min-width: 160px;
  color: var(--uiTextPrimary);
  text-align: left;

  &:not(.documentNode) {
    border-radius: var(--uiRadiusMd);
    background-color: var(--uiBgNode);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &.selected {
      background-color: var(--uiNodeSelected);
    }

    .cardContainer .contentCard {
      box-shadow: none;
    }
  }

  &.documentNode {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
    width: 100% !important;
    height: auto !important;
    min-width: 0;

    .floatingSlot {
      position: static;
      width: 100% !important;
      transform: none;

      &.topSlot { order: 0; }
      &.bottomSlot { order: 2; }
    }

    .cardContainer {
      order: 1;
      min-width: 0;

      .contentCard {
        border-radius: var(--uiRadiusMd);
        background-color: var(--uiBgNode);
        box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      }
    }
  }

  &:hover,
  &.selected,
  &.resizing {
    .cardContainer .resizeHandle.resizeCorner {
      opacity: 1;
    }
  }

  &:hover .titleBar .nodeActions,
  &.selected .titleBar .nodeActions {
    visibility: visible;
  }

  .floatingSlot {
    position: absolute;
    left: 50%;
    z-index: 2;
    transform: translate3d(-50%, 0, 0);
    backface-visibility: hidden;

    &:deep(.el-card) {
      position: relative;
      z-index: 0;
      box-sizing: border-box;
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiMaterialGlass);
      -webkit-backdrop-filter: blur(16px) saturate(140%);
      backdrop-filter: blur(16px) saturate(140%);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
      transform: translateZ(0);
      backface-visibility: hidden;
    }

    &.topSlot {
      bottom: calc(100% + 10px);
    }
    &.bottomSlot {
      top: calc(100% + 10px);
    }

    .mediaToolbar {
      &:deep(.el-card__body) {
        display: flex;
        align-items: center;
        gap: var(--uiSpace2);
      }

      &:deep(.el-button) {
        width: auto;
        min-width: 32px;
        height: 32px;
        margin: 0;
        padding: 0 8px;
        border-radius: var(--uiRadiusFull);
        text-decoration: none;
      }
    }
  }

  .titleBar {
    display: flex;
    flex-shrink: 0;
    box-sizing: border-box;
    height: 36px;
    min-height: 36px;
    align-items: center;
    gap: var(--uiSpace8);
    padding: 0 8px 0 10px;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    .serialBadge {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      flex-shrink: 0;
      height: 20px;
      min-width: 20px;
      padding: 0 6px;
      box-sizing: border-box;
      border-radius: var(--uiRadiusFull);
      background-color: var(--uiNodeTint);
      color: var(--uiNodeText);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontCaption);
      line-height: 20px;
      font-weight: 600;
      font-variant-numeric: tabular-nums;
      user-select: none;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);
    }

    .titleIcon {
      flex-shrink: 0;
      width: 16px;
      height: 16px;
      color: var(--uiTextSecondary);
    }

    .labelText {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      font-weight: 500;
      color: var(--uiTextPrimary);
      user-select: none;

      &:focus-visible {
        outline: none;
        border-radius: var(--uiRadiusSm);
        background: var(--uiBrandTintStrong);
      }
    }

    .labelInput {
      flex: 1;
      min-width: 0;
      width: 100%;
      height: 24px;
      padding: 0 6px;
      border: 0;
      border-radius: var(--uiRadiusSm);
      outline: none;
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      caret-color: var(--uiBrand);
      font: inherit;
      font-size: var(--uiFontBodySm);
      font-weight: 500;
      line-height: 18px;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

      &:focus {
        background: var(--uiBgElevated);
        box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
        caret-color: var(--uiBrand);
      }
    }

    .nodeActions {
      visibility: hidden;
      display: flex;
      flex-shrink: 0;
      gap: var(--uiSpace2);

      .el-button {
        width: 24px;
        height: 24px;
        margin: 0;
        padding: 0;
        border-radius: var(--uiRadiusFull);
      }
      .touchNodeMenu { display: none; }
    }
  }

  @media (pointer: coarse) {
    .titleBar {
      min-height: 44px;
      .nodeActions {
        visibility: visible;
        .el-button { display: none; }
        .touchNodeMenu { display: inline-flex; width: 40px; height: 40px; border-radius: var(--uiRadiusFull); }
      }
    }
  }

  &.selected .titleBar .serialBadge {
    background-color: var(--uiNodeMid);
    color: var(--uiOnNodeSolid);
  }

  .cardContainer {
    position: relative;
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;

    .contentCard {
      flex: 1;
      display: flex;
      flex-direction: column;
      min-height: 0;
      box-sizing: border-box;
      border: 0;
      border-radius: 0 0 var(--uiRadiusMd) var(--uiRadiusMd);
      background: transparent;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);

      &:deep(> .el-card__body) {
        flex: 1;
        display: flex;
        flex-direction: column;
        min-height: 0;
        box-sizing: border-box;
      }

      .runningTrack {
        position: relative;
        flex-shrink: 0;
        height: 3px;
        margin-bottom: var(--uiSpace4);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        overflow: hidden;

        .runningBar {
          position: absolute;
          inset: 0 auto 0 0;
          width: 42%;
          border-radius: var(--uiRadiusFull);
          background: var(--uiNodeMid);
          animation: nodeProgressSlide var(--uiDurationShimmer) var(--uiEaseInOut) infinite;

          @media (prefers-reduced-motion: reduce) {
            width: 100%;
            opacity: 0.72;
            animation: none;
          }
        }
      }

      .nodeBodySlot {
        flex: 1;
        display: flex;
        flex-direction: column;
        min-height: 0;
      }
    }

    .contentCard .loadingContent {
      flex: 1;
      display: flex;
      min-height: 84px;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace8);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);

      .loadingIcon {
        color: var(--uiBrand);
        animation: nodeLoading 1s linear infinite;
        @media (prefers-reduced-motion: reduce) {
          animation: none;
        }
      }
    }

    .resizeHandle {
      position: absolute;
      padding: 0;
      border: 0;
      background: transparent;
      touch-action: none;

      &.resizeEdge {
        z-index: 2;
        &.top { top: -4px; left: 6px; right: 6px; height: 8px; cursor: ns-resize; }
        &.right { top: 6px; right: -4px; bottom: 6px; width: 8px; cursor: ew-resize; }
        &.bottom { right: 6px; bottom: -4px; left: 6px; height: 8px; cursor: ns-resize; }
        &.left { top: 6px; bottom: 6px; left: -4px; width: 8px; cursor: ew-resize; }
      }

      &.resizeCorner {
        z-index: 3;
        width: 8px;
        height: 8px;
        border: 1.5px solid var(--uiNodeMid);
        border-radius: 2px;
        background: var(--uiBgNode);
        opacity: 0;

        &:focus-visible { outline: none; opacity: 1; }
        &.topLeft { top: -4px; left: -4px; cursor: nwse-resize; }
        &.topRight { top: -4px; right: -4px; cursor: nesw-resize; }
        &.bottomLeft { bottom: -4px; left: -4px; cursor: nesw-resize; }
        &.bottomRight { bottom: -4px; right: -4px; cursor: nwse-resize; }
      }
    }

    .nodeHandle {
      z-index: 4;
      display: flex;
      align-items: center;
      justify-content: center;
      width: 14px;
      height: 14px;
      border: 0;
      background: transparent;

      &.vue-flow__handle-left {
        left: -7px;
      }

      &.vue-flow__handle-right {
        right: -7px;
      }

      &::before {
        content: "";
        position: absolute;
        inset: -12px;
        border-radius: var(--uiRadiusFull);
      }

      .handleDot {
        pointer-events: none;
        width: 10px;
        height: 10px;
        box-sizing: border-box;
        border-radius: var(--uiRadiusFull);
        background-color: var(--uiBgNode);
        border: 2px solid var(--uiNodeMid);
        transform: translate(var(--handleX, 0px), var(--handleY, 0px));
        transition: transform var(--uiDurationFast) var(--uiEaseStandard), background-color var(--uiDurationFast) var(--uiEaseStandard), border-color var(--uiDurationFast) var(--uiEaseStandard);
      }

      &.connected .handleDot {
        background-color: var(--uiNodeMid);
        border-color: var(--uiNodeMid);
      }

      &:hover .handleDot,
      &.linking .handleDot,
      &.connecting .handleDot,
      &[data-connection-status="valid"] .handleDot {
        transform: translate(var(--handleX, 0px), var(--handleY, 0px)) scale(1.25);
      }

      &[data-connection-status="invalid"] {
        cursor: not-allowed;

        .handleDot {
          background-color: var(--uiDangerTint);
          border-color: var(--uiDangerIcon);
        }
      }

      @media (prefers-reduced-motion: reduce) {
        .handleDot {
          transform: none;
          transition: none;
        }
      }
    }
  }
}

.colorMenuTrigger {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;

  .currentColorDot {
    width: 10px;
    height: 10px;
    border-radius: var(--uiRadiusFull);
    margin-left: auto;
    flex-shrink: 0;
  }

  .submenuArrow {
    flex-shrink: 0;
    color: var(--uiTextSecondary);
  }
}

.nodeColorPalette {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace4);

  .colorGrid {
    display: grid;
    grid-template-columns: repeat(6, 1fr);
    gap: var(--uiSpace6);
  }

  .colorDotButton {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--dotColor);
    color: var(--uiOnNodeSolid);
    cursor: pointer;
    transition: transform var(--uiDurationFast) var(--uiEaseStandard);

    &:hover,
    &:focus-visible {
      outline: none;
      transform: scale(1.12);
    }

    &.active {
      box-shadow: 0 0 0 2px var(--uiBgElevated), 0 0 0 3.5px var(--dotColor);
    }
  }

  .resetColorButton {
    width: 100%;
    height: 28px;
    padding: 0 8px;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontLabel);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(:disabled) {
      background: var(--uiFillDefault);
    }

    &:focus-visible:not(:disabled) {
      outline: none;
      background: var(--uiBrandTintStrong);
    }

    &:disabled {
      color: var(--uiTextDisabled);
      cursor: not-allowed;
    }
  }
}

:global(.nodeContextMenu .deleteNodeItem:not(.is-disabled)) {
  color: var(--uiDangerText);
}
:global(.nodeContextMenu .deleteNodeItem:not(.is-disabled):hover),
:global(.nodeContextMenu .deleteNodeItem:not(.is-disabled):focus) {
  background-color: var(--uiDangerTint) !important;
  color: var(--uiDangerText) !important;
}

@keyframes nodeLoading {
  to {
    transform: rotate(360deg);
  }
}

@keyframes nodeProgressSlide {
  0% {
    transform: translateX(-100%);
  }
  100% {
    transform: translateX(240%);
  }
}
</style>
