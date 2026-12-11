<template>
  <div
    ref="canvasElement"
    class="canvas"
    :class="{ edgesHidden: !showEdges, handMode, multiSelectionMode: flow.multiSelectionActive.value }"
    :data-edge-mode="generalSettings.canvasEdgeColorMode"
    :style="{ '--canvasEdgeColor': generalSettings.canvasEdgeColor }"
    @wheel.capture="zoomCanvas"
    @gesturestart.capture="zoomCanvas"
    @gesturechange.capture="zoomCanvas"
    @gestureend.capture="zoomCanvas"
    @pointerdown.capture="updateCanvasSelection"
    @click.capture="updateCanvasSelection"
    @auxclick.capture="preventMiddleClick"
    @pointermove="pointerPosition = { x: $event.clientX, y: $event.clientY }; if (!$event.buttons) updateCanvasSelection($event)"
    @pointerleave="pointerPosition = undefined"
    @dragover="dragFilesOver"
    @drop="dropFiles">
    <vue-flow
      :id="runtimeKey"
      :onlyRenderVisibleElements="false"
      :nodesDraggable="true"
      :nodeTypes="nodeTypes"
      :snapToGrid="snapEnabled"
      :snapGrid="[16, 16]"
      :minZoom="0.2"
      :maxZoom="8"
      :nodesConnectable="true"
      :connectionMode="ConnectionMode.Strict"
      :nodesFocusable="false"
      :edgesFocusable="false"
      :edgesUpdatable="false"
      :elevateNodesOnSelect="true"
      :elevateEdgesOnSelect="false"
      :disable-keyboard-a11y="true"
      :selectNodesOnDrag="false"
      :autoPanOnNodeDrag="false"
      :autoPanOnConnect="false"
      :zoomOnDoubleClick="false"
      :zoomOnScroll="false"
      :zoomOnPinch="active && !settingsVisible"
      :panOnScroll="active && !settingsVisible && !defaultWheelZoom"
      :panOnScrollSpeed="1"
      :panOnDrag="handMode || isMobile || touchInput ? true : defaultDragPan ? [0, 1] : [1]"
      :panOnScrollMode="PanOnScrollMode.Free"
      :deleteKeyCode="null"
      :selectionKeyCode="active && !settingsVisible && !handMode && !isMobile && !touchInput && selectionKeyPressed"
      :selectionMode="SelectionMode.Partial"
      :multiSelectionKeyCode="null"
      :zoomActivationKeyCode="zoomKeyPressed ? true : null"
      :panActivationKeyCode="null"
      v-model="flowData"
      @connect="addEdges"
      @edgeClick="showEdgeDisconnect"
      @paneClick="edgeDisconnect = undefined"
      @moveStart="edgeDisconnect = undefined"
      :defaultEdgeOptions="defaultEdgeOptions">
      <template v-for="type in remoteNodeTypes" :key="type" #[`node-${type}`]="nodeProps">
        <remoteNode
          v-bind="nodeProps"
          :component="nodeTypes[type]"
          :error="nodeErrors[type]"
          :loading="nodeLoads.has(type) || (nodeListLoading && !nodeTypes[type] && !nodeErrors[type])" />
      </template>
      <div class="canvasDots vue-flow__container" :style="canvasDotsStyle" aria-hidden="true" />
      <div v-if="fileDropCount" class="fileDropHint vue-flow__container" role="status">
        <span>松开导入 {{ fileDropCount }} 个文件到画布</span>
      </div>
      <canvasEmpty
        v-if="active && !settingsVisible && project?.directory && canvasReady && !flow.getNodes.value.length"
        :availableNodes="availableNodes"
        @create="createEmptyNode" />
      <canvasMenu
        ref="canvasMenuRef"
        v-model:canvasId="canvasId"
        v-model:libraryVisible="libraryVisible"
        :active="active"
        :directory="project?.directory"
        :initialCanvasId="initialCanvasId"
        :activateCanvas="activateCanvas"
        :flushSave="flushCanvases ?? flushCanvasSave"
        :refreshing="refreshing"
        @refresh="$emit('refresh')">
        <libraryPanel v-model="libraryVisible" :directory="project?.directory" />
      </canvasMenu>
      <canvasControls
        ref="canvasControlsRef"
        v-model:snapEnabled="snapEnabled"
        v-model:showEdges="showEdges"
        :canvasId="canvasId"
        :directory="project?.directory"
        :batchHistory="canvasHistory.batch"
        @update:showEdges="edgeDisconnect = undefined" />
      <nodeMenu
        :key="JSON.stringify(['nodeMenu', project?.directory, canvasId])"
        ref="nodeMenuRef"
        :remoteNodes="availableNodes"
        :pasteNode="pasteClipboardNode"
        :uploadFiles="canvasId && project?.directory ? selectFiles : undefined"
        :canUndo="canUndo"
        :canRedo="canRedo"
        :selectionBusy="selectionToolbarRef?.busy"
        :batchHistory="canvasHistory.batch"
        @duplicateSelection="selectionToolbarRef?.operate('duplicate')"
        @history="canvasHistory.commit"
        @undo="changeHistory('undo')"
        @redo="changeHistory('redo')" />
      <selectionToolbar
        :key="JSON.stringify(['selectionToolbar', project?.directory, canvasId])"
        ref="selectionToolbarRef"
        :batchHistory="canvasHistory.batch"
        :getSignal="() => canvasController.signal"
        :disabled="!canvasId || !project?.directory" />
      <nodeSearch ref="nodeSearchRef" :disabled="!active || settingsVisible || !canvasId || !project?.directory" />
    </vue-flow>
    <teleport to="body">
      <el-button
        v-if="edgeDisconnect && findEdge(edgeDisconnect.id)"
        class="edgeDisconnect"
        type="danger"
        circle
        aria-label="断开连接"
        title="断开连接"
        :style="{ left: `${edgeDisconnect.x}px`, top: `${edgeDisconnect.y}px` }"
        @click.stop="
          removeEdges(edgeDisconnect.id);
          edgeDisconnect = undefined;
        "
        @mouseleave="edgeDisconnect = undefined">
        <icon-unlink :size="16" />
      </el-button>
    </teleport>
    <component
      :is="imageEditor"
      v-if="imageEditor && canvasImageEditor"
      v-model:open="canvasImageEditor.open"
      :src="canvasImageEditor.src"
      :title="canvasImageEditor.title"
      :directory="project?.directory"
      :sourcePath="canvasImageEditor.sourcePath"
      saveLabel="生成图片节点"
      gridSplitLabel="切分为图片节点"
      :onSave="saveCanvasEditorResult"
      :onGridSplit="splitCanvasEditorResult"
      @close="canvasImageEditor = undefined" />
  </div>
</template>

<script setup lang="ts">
import { computed, markRaw, nextTick, onBeforeUnmount, onMounted, onScopeDispose, provide, ref, shallowReactive, shallowRef, toRef, watch } from "vue";
import axios from "axios";
import { debounce } from "lodash-es";
import { ElMessage } from "element-plus";
import { IconUnlink } from "@tabler/icons-vue";
import * as vueRuntime from "vue";
import * as vueFlowRuntime from "@vue-flow/core";
import * as elementPlusRuntime from "element-plus";
import * as threeRuntime from "three";
import * as modelIconsRuntime from "@coda/model-icons";
import "element-plus/dist/index.css";
import {
  VueFlow,
  PanOnScrollMode,
  ConnectionMode,
  SelectionMode,
  useVueFlow,
  wheelDelta,
  isMacOs,
  isNode,
  type Node,
  type Edge,
  type GraphEdge,
  type EdgeMouseEvent,
  type NodeTypesObject,
  type XYPosition,
} from "@vue-flow/core";
import { useCanvasTools } from "./useCanvasTools";
import type { CanvasContext } from "@coda/contracts/canvas";
import { loadNodeComponent, rejectObsoleteNodeAi } from "./loadNodeComponent";
import { useCanvasHistory } from "./useCanvasHistory";
import { copyNodeToClipboard, copyNodesToClipboard, nodeClipboardCommand, readClipboardNodes } from "./nodeClipboard";
import nodeMenu from "./components/nodeMenu.vue";
import remoteNode from "./components/remoteNode.vue";
import canvasMenu from "./components/canvasMenu.vue";
import canvasControls from "./components/canvasControls.vue";
import canvasEmpty from "./components/canvasEmpty.vue";
import libraryPanel from "./components/libraryPanel.vue";
import groupNode from "./components/groupNode.vue";
import selectionToolbar from "./components/selectionToolbar.vue";
import nodeSearch from "./components/nodeSearch.vue";
import { finishGroupDrag, getSelectionTree } from "./selectionNodes";
import type { NodeOutput } from "@coda/nodes-scaffold/values";
import type { NodeConnectionFeedback, NodeHandle } from "@coda/nodes-scaffold/connection";
import { useNodeEvent } from "@coda/nodes-scaffold/nodeEvent";
import type { NodeDocumentContext, NodeDocumentState } from "@coda/nodes-scaffold/nodeDocument";
import { useNodeToolsContext } from "@coda/nodes-scaffold/nodeTools";
import { setNodeAiHostFallback, type NodeAiHost } from "@coda/nodes-scaffold/nodeAi";
import { workspaceAudioTranscription } from "../../../audioTranscription";
import { getShortcutBindings, shortcutLabel, shortcutMatches, shortcutPressed } from "../../../canvasShortcuts";
import { createClipboardMediaFile, dropCanvasFiles, getClipboardMediaFiles, importCanvasFiles, importLocalCanvasFiles, isCanvasFileDrag } from "./canvasDrop";
import "@vue-flow/core/dist/style.css";
import "@vue-flow/core/dist/theme-default.css";
import "@vue-flow/minimap/dist/style.css";
import { useHost, type TextSnapshot, type WorkbenchFileDropEvent } from "../../../host";

const { isMobile, isDesktop, touchInput, isWeb, pane, readClipboardFiles, readClipboardText, writeClipboardImage, effectiveCloudSite, generalSettings, useWorkspaceFiles, prepareCloudProject, anonymousData, ai, onFileDrop, components: { imageEditor } } = useHost();

const props = withDefaults(defineProps<{
  active?: boolean;
  settingsVisible?: boolean;
  runtimeKey?: string;
  initialCanvasId?: string;
  activateCanvas?: (canvasId: string, signal?: AbortSignal) => Promise<void>;
  resolveCanvasContext?: (canvasId: string) => CanvasContext | undefined;
  flushCanvases?: (action?: () => Promise<void>) => Promise<void>;
  refreshing?: boolean;
}>(), { active: true, settingsVisible: false });
defineEmits<{ refresh: [] }>();
const workspaceStore = useHost().workspace;
const project = toRef(workspaceStore, "project");

const canvasElement = ref<HTMLElement>();
const flowData = ref<(Node | Edge)[]>([]);
const canvasId = ref("");
const nodeMenuRef = ref<InstanceType<typeof nodeMenu>>();
const canvasMenuRef = ref<InstanceType<typeof canvasMenu>>();
const canvasControlsRef = ref<InstanceType<typeof canvasControls>>();
const selectionToolbarRef = ref<InstanceType<typeof selectionToolbar>>();
const nodeSearchRef = ref<InstanceType<typeof nodeSearch>>();
const nodeTypes = shallowRef<NodeTypesObject>({ canvasGroup: markRaw(groupNode) });
const nodeConfigs = shallowRef<Record<string, Record<string, unknown>>>({});
const nodeOptions = ref<{ type: string; label: string }[]>([]);
const nodeLoads = shallowReactive(new Map<string, Promise<void>>());
const nodeReloads = new Set<string>();
const nodeErrors = ref<Record<string, string>>({});
const availableNodes = computed(() => nodeOptions.value.filter(node => nodeTypes.value[node.type] && !nodeErrors.value[node.type]));
const nodeListLoading = ref(true);
const remoteNodeTypes = computed(() => [
  ...new Set((flowData.value as { type?: string }[]).map((item) => item.type).filter((type): type is string => !!type?.startsWith("remote-"))),
]);
let loadRequest = 0;
const snapEnabled = ref(false);
const zoomKeyPressed = ref(false);
const panKeyPressed = ref(false);
const selectionKeyPressed = ref(false);
const defaultWheelZoom = computed(() => getShortcutBindings(generalSettings.value.canvasShortcuts.zoom).includes("None"));
const defaultDragPan = computed(() => getShortcutBindings(generalSettings.value.canvasShortcuts.pan).includes("None"));
const selectedTool = defineModel<"move" | "hand">("selectedTool", { default: "move" });
const handMode = computed(() => props.active && !props.settingsVisible && (selectedTool.value === "hand" || panKeyPressed.value));
let pointerPosition: XYPosition | undefined;
const pressedCodes = new Set<string>();
let gestureScale: number | undefined;
let spaceTap = false;
let copyingNodes = false;
const showEdges = ref(true);
const libraryVisible = ref(false);
const edgeDisconnect = ref<{ id: string; x: number; y: number }>();
const flow = useVueFlow(props.runtimeKey);
const nodeDocument: NodeDocumentContext = { targets: shallowReactive(new Map()), mounts: new Map(), states: shallowReactive(new Map()) };
const canvasDirty = ref(false);
const canvasSaveError = ref("");
const documentObservers = new Set<() => void>();
onScopeDispose(() => { for (const release of documentObservers) release(); });
provide("nodeDocument", nodeDocument);
onScopeDispose(anonymousData.observeCanvas(() => props.active && canvasId.value
  ? { nodes: flow.nodes.value, edgeCount: flow.edges.value.length }
  : undefined));
let dragCopy: ReturnType<InstanceType<typeof selectionToolbar>["startDragCopy"]>;
flow.onNodeDragStart(({ event, nodes }) => {
  dragCopy = undefined;
  if (!props.active || props.settingsVisible) return;
  const shortcuts = generalSettings.value.canvasShortcuts;
  const withEdges = shortcutPressed(event, shortcuts.duplicateOnDrag, pressedCodes);
  if (withEdges || shortcutPressed(event, shortcuts.copyOnDrag, pressedCodes)) {
    dragCopy = selectionToolbarRef.value?.startDragCopy(nodes, withEdges);
  }
});
flow.onNodeDrag(() => dragCopy?.update());
flow.onNodeDragStop(({ nodes }) => {
  const copy = dragCopy;
  dragCopy = undefined;
  if (copy) copy.finish();
  else finishGroupDrag(flow.getNodes.value, nodes);
});
const canvasHistory = useCanvasHistory(
  flow,
  () => project.value?.directory && canvasId.value ? JSON.stringify([project.value.directory, canvasId.value]) : "",
  () => canvasMenuRef.value?.openCanvasList(),
);
const { canUndo, canRedo } = canvasHistory;
provide("batchCanvasHistory", canvasHistory.batch);
const getNodeTools = useNodeToolsContext();
const { addNodes, addEdges, removeEdges, findEdge, findNode, toObject, viewport, screenToFlowCoordinate } = flow;
// 以 CSS radial-gradient 平铺替代全屏 SVG pattern，拉动窗口大小时不触发整窗 SVG 重光栅化。
const canvasDotsStyle = computed(() => {
  const { x, y, zoom } = viewport.value;
  const gap = Math.max(1, 20 * zoom);
  const radius = Math.max(0.5, 0.5 * zoom);
  return {
    backgroundImage: `radial-gradient(circle, var(--uiCanvasDot) ${radius.toFixed(2)}px, transparent ${(radius + 0.35).toFixed(2)}px)`,
    backgroundSize: `${gap.toFixed(2)}px ${gap.toFixed(2)}px`,
    backgroundPosition: `${(x % gap).toFixed(2)}px ${(y % gap).toFixed(2)}px`,
  };
});
provide("copyNodeToClipboard", async (node: Parameters<typeof copyNodeToClipboard>[0]) => {
  const directory = project.value?.directory;
  if (!directory) throw new Error("请先选择工作目录");
  if (await copyImageNodeToClipboard(directory, node)) return;
  await copyNodeToClipboard(node, directory);
});
provide("retainNodeFiles", true);
provide("selectionConnection", shallowRef<NodeConnectionFeedback>());

type CanvasImageEditorRequest = {
  src: string;
  title?: string;
  sourcePath?: string;
  nodeId?: string;
  label?: string;
};
const canvasImageEditor = ref<(CanvasImageEditorRequest & { open: boolean }) | undefined>();

function openCanvasImageEditor(request: CanvasImageEditorRequest) {
  if (!request.src) return;
  canvasImageEditor.value = { ...request, open: true };
}

async function saveCanvasEditorResult(payload: { blob: Blob; mimeType: string; summary: string }) {
  const directory = project.value?.directory;
  const current = canvasImageEditor.value;
  if (!directory || !current) return;
  const files = useWorkspaceFiles(directory);
  const sourceNode = current.nodeId ? findNode(current.nodeId) : undefined;
  if (sourceNode && nodeTypes.value["remote-imageNode"]) {
    const newId = crypto.randomUUID();
    const folder = `assets/${newId}`;
    const filePath = `${folder}/${crypto.randomUUID()}.png`;
    await files.mkdir(folder, true);
    await files.write(filePath, payload.blob, false);
    const width = sourceNode.dimensions.width || 280;
    const height = sourceNode.dimensions.height || 240;
    const x = sourceNode.computedPosition.x + width + 80;
    let y = sourceNode.computedPosition.y;
    for (const other of [...flow.getNodes.value].sort((left, right) => left.computedPosition.y - right.computedPosition.y)) {
      if (other.computedPosition.x < x + width && other.computedPosition.x + (other.dimensions.width || 240) > x && other.computedPosition.y < y + height && other.computedPosition.y + (other.dimensions.height || 200) > y) {
        y = other.computedPosition.y + (other.dimensions.height || 200) + 40;
      }
    }
    const baseLabel = current.label || current.title || "图片";
    const suffix = payload.summary && payload.summary !== "原图" ? ` - ${payload.summary}` : " - 编辑";
    await canvasHistory.batch(async () => {
      addNodes([{
        id: newId,
        type: "remote-imageNode",
        position: { x, y },
        data: {
          label: `${baseLabel}${suffix}`,
          outputs: { image: { dataType: "IMAGE", value: { url: filePath, mimeType: payload.mimeType || "image/png" } } },
        },
      }]);
      addEdges([{
        id: crypto.randomUUID(),
        source: sourceNode.id,
        sourceHandle: "image",
        target: newId,
        targetHandle: "in",
      }]);
    });
    return;
  }
  const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
  await files.mkdir("assets/edited", true);
  await files.write(`assets/edited/edited-${stamp}-${crypto.randomUUID().slice(0, 6)}.png`, payload.blob, false);
}

async function splitCanvasEditorResult(payload: { rows: number; columns: number; tiles: { row: number; column: number; blob: Blob }[] }) {
  const directory = project.value?.directory;
  const current = canvasImageEditor.value;
  if (!directory || !current) return;
  const files = useWorkspaceFiles(directory);
  const sourceNode = current.nodeId ? findNode(current.nodeId) : undefined;
  if (sourceNode && nodeTypes.value["remote-imageNode"]) {
    const baseX = sourceNode.computedPosition.x + (sourceNode.dimensions.width || 280) + 80;
    const baseY = sourceNode.computedPosition.y;
    const stepX = 320;
    const stepY = 300;
    const baseLabel = current.label || current.title || "图片";
    const createdNodes: Node[] = [];
    const createdEdges: Edge[] = [];
    for (const tile of payload.tiles) {
      const tileId = crypto.randomUUID();
      const folder = `assets/${tileId}`;
      const filePath = `${folder}/${crypto.randomUUID()}.png`;
      await files.mkdir(folder, true);
      await files.write(filePath, tile.blob, false);
      createdNodes.push({
        id: tileId,
        type: "remote-imageNode",
        position: { x: baseX + (tile.column - 1) * stepX, y: baseY + (tile.row - 1) * stepY },
        data: {
          label: `${baseLabel} (${tile.row}-${tile.column})`,
          outputs: { image: { dataType: "IMAGE", value: { url: filePath, mimeType: "image/png" } } },
        },
      });
      createdEdges.push({
        id: crypto.randomUUID(),
        source: sourceNode.id,
        sourceHandle: "image",
        target: tileId,
        targetHandle: "in",
      });
    }
    await canvasHistory.batch(async () => {
      addNodes(createdNodes);
      addEdges(createdEdges);
    });
    return;
  }
  await files.mkdir("assets/edited", true);
  const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
  for (const tile of payload.tiles) {
    await files.write(`assets/edited/grid-${stamp}-r${tile.row}c${tile.column}.png`, tile.blob, false);
  }
}

if (imageEditor) provide("openImageEditor", openCanvasImageEditor);
let canvasController = new AbortController();
let workspaceController = new AbortController();
const createCanvasContext = useCanvasTools({
  availableNodes,
  flushSave: flushCanvasSave,
  menu() {
    if (!canvasMenuRef.value) throw new Error("工作台菜单尚未就绪");
    return canvasMenuRef.value;
  },
  getCanvasBinding: () => ({ id: canvasId.value, signal: canvasController.signal }),
  resolveCanvasContext: id => props.resolveCanvasContext?.(id),
});
function getCanvasContext() {
  return canvasId.value || canvasMenuRef.value?.initialized ? createCanvasContext(canvasId.value, canvasController.signal, workspaceController.signal) : undefined;
}
const canvasReady = computed(() => !!canvasId.value && !nodeListLoading.value && nodeLoads.size === 0);
provide("canvas", getCanvasContext);
defineExpose({ canvasId, canvasReady, getCanvasContext, addNodeAtPointer, readDocumentNode, saveDocumentNode, mountDocumentNode, observeDocumentNode, prepareCanvasDelete, flushSave: flushCanvasSave, cancelSave: cancelCanvasSave,
  openNodeSearch: () => nodeSearchRef.value?.open(),
  addCanvas: (name?: string, signal?: AbortSignal) => canvasMenuRef.value?.addCanvas(name, signal),
  getCanvases: (signal?: AbortSignal) => {
    if (!canvasMenuRef.value) throw new Error("工作台菜单尚未就绪");
    return canvasMenuRef.value.getCanvases(signal);
  },
  syncCanvasPath: (previous: string, target: string) => canvasMenuRef.value?.syncCanvasPath(previous, target),
  getMentionNodes: () => flow.nodes.value, findMentionNode: flow.findNode,
  getRetainedNodes: canvasHistory.getRetainedNodes,
  prepareRefresh: () => Promise.all(flow.getNodes.value.map(node => useNodeEvent(node.id, flow).emit("save", "reload"))),
  get canvasListReady() { return canvasMenuRef.value?.initialized ?? false; },
  get saveBusy() { return savePaused; }, get loadError() { return canvasMenuRef.value?.loadError ?? ""; },
});

async function prepareCanvasDelete() {
  const directory = project.value?.directory;
  const fileName = canvasId.value;
  const nodes = [...flow.getNodes.value];
  const signal = AbortSignal.any([workspaceController.signal, canvasController.signal]);
  function checkCanvas() {
    signal.throwIfAborted();
    if (!directory || directory !== project.value?.directory || !fileName || fileName !== canvasId.value) {
      throw new Error("工作区或工作台已切换，请重新删除");
    }
  }
  checkCanvas();
  await nextTick();
  checkCanvas();
  // 宿主已暂停工作台保存；这里只执行节点生命周期，文件删除成功后由宿主取消保存并卸载。
  for (const node of nodes) {
    if (flow.findNode(node.id) !== node) throw new Error("工作台节点已变化，请重新删除");
    await useNodeEvent(node.id, flow).emit("delete");
    checkCanvas();
    if (flow.findNode(node.id) !== node) throw new Error("工作台节点已变化，请重新删除");
  }
  if (flow.getNodes.value.length !== nodes.length || nodes.some(node => flow.findNode(node.id) !== node)) {
    throw new Error("工作台节点已变化，请重新删除");
  }
}

type DocumentNodeData = { label?: string; handles?: NodeHandle[]; outputs?: Record<string, NodeOutput | undefined>; textPath?: string };

function checkDocumentDirectory(directory: string) {
  if (!directory || directory !== project.value?.directory) throw new Error("工作目录已切换，请重新打开节点");
}

function observeDocumentNode(directory: string, canvasPath: string, nodeId: string, onState: (state: NodeDocumentState) => void) {
  checkDocumentDirectory(directory);
  if (canvasId.value !== canvasPath || !findNode(nodeId)) throw new Error("节点不存在，请刷新文件树");
  const stop = watch((): NodeDocumentState => {
    const node = findNode(nodeId);
    const state = nodeDocument.states.get(nodeId);
    return { dirty: !!node && (canvasDirty.value || !!state?.dirty),
      error: state?.error || canvasSaveError.value || (node && nodeErrors.value[node.type]) || "", deleted: !node };
  }, onState, { immediate: true, flush: "sync" });
  const release = () => { stop(); documentObservers.delete(dispose); };
  const dispose = () => { onState({ dirty: false, error: "", deleted: true }); release(); };
  documentObservers.add(dispose);
  return {
    release,
    async flushSave() {
      checkDocumentDirectory(directory);
      if (!findNode(nodeId)) throw new Error("节点已删除，请刷新文件树");
      await flushCanvasSave();
    },
  };
}

async function mountDocumentNode(directory: string, canvasPath: string, nodeId: string, target: HTMLElement) {
  checkDocumentDirectory(directory);
  if (canvasId.value !== canvasPath) throw new Error("工作台已切换，请重新打开节点");
  await nextTick();
  checkDocumentDirectory(directory);
  const node = findNode(nodeId);
  if (!node) throw new Error("节点已删除，请刷新文件树");
  if (nodeErrors.value[node.type]) throw new Error(nodeErrors.value[node.type]);
  const mount = nodeDocument.mounts.get(nodeId);
  if (!mount) throw new Error("当前节点未提供文档视图，请确认节点正常加载并更新节点插件");
  const release = mount(target);
  try {
    await nextTick();
    checkDocumentDirectory(directory);
    if (!target.isConnected || !target.querySelector(".documentNode")) throw new Error("节点文档视图加载失败，请重新打开节点");
    return release;
  } catch (error) {
    release();
    throw error;
  }
}

function documentHandles(node: Node<DocumentNodeData>) {
  const handles = node.data?.handles;
  if (Array.isArray(handles) && handles.length) {
    return handles.filter(
      (handle) =>
        handle &&
        typeof handle.id === "string" &&
        handle.type === "source" &&
        (Array.isArray(handle.dataType) ? handle.dataType.includes("STRING") : handle.dataType === "STRING")
    );
  }
  return Object.entries(node.data?.outputs ?? {}).flatMap(([id, output]) => (output?.dataType === "STRING" ? [{ id, label: id }] : []));
}

async function readDocumentCanvas(directory: string, canvasPath: string, nodeId: string) {
  checkDocumentDirectory(directory);
  const files = useWorkspaceFiles(directory);
  const snapshot = await files.readTextSnapshot(canvasPath);
  const canvas = JSON.parse(snapshot.text) as { codaCanvas?: boolean; nodes?: Node<DocumentNodeData>[] };
  checkDocumentDirectory(directory);
  if (canvas?.codaCanvas !== true || !Array.isArray(canvas.nodes)) throw new Error("文件不是有效工作台");
  const node = canvas.nodes.find((item) => item && item.id === nodeId);
  if (!node) throw new Error("节点已删除，请刷新文件树");
  if (node.data !== undefined && (!node.data || typeof node.data !== "object" || Array.isArray(node.data))) throw new Error("节点数据无效");
  const liveNode = canvasId.value === canvasPath ? findNode(nodeId) : undefined;
  if (canvasId.value === canvasPath && !liveNode) throw new Error("节点已删除，请刷新文件树");
  const textPath = node.data?.textPath;
  if (
    textPath !== undefined &&
    (typeof textPath !== "string" ||
      !textPath.trim() ||
      /^(?:[a-z][a-z\d+.-]*:|[\\/])/i.test(textPath) ||
      textPath.includes("\0") ||
      textPath.split(/[\\/]/).includes(".."))
  )
    throw new Error("文本文件路径必须位于工作区内");
  return { files, canvas, snapshot, node, liveNode, textPath };
}

async function readDocumentNode(directory: string, canvasPath: string, nodeId: string) {
  checkDocumentDirectory(directory);
  await flushCanvasSave();
  const { files, node, liveNode, textPath } = await readDocumentCanvas(directory, canvasPath, nodeId);
  const source = liveNode ?? node;
  const handles = documentHandles(source);
  const storedText = textPath === undefined ? undefined : await files.readText(textPath);
  checkDocumentDirectory(directory);
  return {
    label: typeof source.data?.label === "string" ? source.data.label : nodeId,
    outputs: handles.map((handle) => {
      const output = source.data?.outputs?.[handle.id];
      return {
        id: handle.id,
        label: handle.label || handle.id,
        text: output?.dataType === "STRING" && typeof output.value === "string" ? output.value : storedText ?? "",
      };
    }),
  };
}

async function saveDocumentNode(directory: string, canvasPath: string, nodeId: string, handleId: string, text: string, expectedText?: string) {
  checkDocumentDirectory(directory);
  await flushCanvasSave(async () => {
    const { files, canvas, snapshot, node, liveNode, textPath } = await readDocumentCanvas(directory, canvasPath, nodeId);
    if (!documentHandles(liveNode ?? node).some((handle) => handle.id === handleId)) throw new Error("文本输出已删除，请重新打开节点");
    if (expectedText !== undefined) {
      const output = (liveNode ?? node).data?.outputs?.[handleId];
      const currentText = output?.dataType === "STRING" && typeof output.value === "string" ? output.value : textPath === undefined ? "" : await files.readText(textPath);
      checkDocumentDirectory(directory);
      if (currentText !== expectedText) throw new Error("文档内容已变化，请重新读取后编辑");
    }
    if (liveNode?.type === "remote-textNode") {
      await getNodeTools().call({ nodeId, name: "node:setText", args: { text } }, canvasController.signal);
      checkDocumentDirectory(directory);
      // 节点工具已同步输出并排队保存；等待期间用户可能继续编辑，不能再写入旧文本快照。
      return;
    }
    if (liveNode && canvasId.value === canvasPath && findNode(nodeId) === liveNode) {
      const output = liveNode.data.outputs?.[handleId];
      if (output?.dataType === "STRING") output.value = text;
      else if (textPath === undefined) (liveNode.data.outputs ??= {})[handleId] = { dataType: "STRING", value: text };
    }
    canvasMenuRef.value?.syncDocumentNode(canvasPath, nodeId, handleId, text, textPath === undefined);
    if (textPath !== undefined) {
      await files.write(textPath, text);
    } else {
      const data = (node.data ??= {});
      const output = data.outputs?.[handleId];
      if (output?.dataType === "STRING") output.value = text;
      else (data.outputs ??= {})[handleId] = { dataType: "STRING", value: text };
      const nextRevision = await files.writeTextSnapshot(canvasPath, `${JSON.stringify(canvas, null, 2)}\n`, snapshot);
      canvasSnapshots.set(directory, canvasPath, { revision: nextRevision, encoding: snapshot.encoding });
    }
    checkDocumentDirectory(directory);
  });
}

function showEdgeDisconnect({ event, edge }: EdgeMouseEvent) {
  if (!(event instanceof MouseEvent)) return;
  event.stopPropagation();
  edgeDisconnect.value = { id: edge.id, x: event.clientX, y: event.clientY };
}

function dragFilesOver(event: DragEvent) {
  if (!props.active || props.settingsVisible || !canvasId.value || !project.value?.directory || !isCanvasFileDrag(event)) return;
  if (!(event.target instanceof Element) || !event.target.closest(".vue-flow__pane")) return;
  event.preventDefault();
  event.dataTransfer!.dropEffect = "copy";
  return true;
}

async function dropFiles(event: DragEvent) {
  const directory = project.value?.directory;
  if (!directory || !dragFilesOver(event)) return;
  try {
    await canvasHistory.batch(() => dropCanvasFiles(event, { directory, availableNodes: availableNodes.value, signal: canvasController.signal, flow }));
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : "文件导入失败");
  }
}

// 系统文件拖放：桌面外壳接管后 HTML5 drop 收不到本机文件，改由外壳事件按坐标命中当前画布的空白处。
const fileDropCount = ref(0);
let fileDropPaths: string[] = [];

function fileDropPoint(event: WorkbenchFileDropEvent) {
  if (!props.active || props.settingsVisible || !canvasId.value || !project.value?.directory) return;
  const ratio = window.devicePixelRatio || 1;
  const point = { x: event.x / ratio, y: event.y / ratio };
  const element = document.elementFromPoint(point.x, point.y);
  if (!element || !canvasElement.value?.contains(element) || !element.closest(".vue-flow__pane")) return;
  return point;
}

function handleShellFileDrop(event: WorkbenchFileDropEvent) {
  if (event.phase === "enter") fileDropPaths = event.paths;
  const point = event.phase === "leave" ? undefined : fileDropPoint(event);
  const paths = event.phase === "drop" && event.paths.length ? event.paths : fileDropPaths;
  fileDropCount.value = point && event.phase !== "drop" ? paths.length : 0;
  if (event.phase === "drop" || event.phase === "leave") fileDropPaths = [];
  const directory = project.value?.directory;
  if (event.phase !== "drop" || !point || !paths.length || !directory) return;
  const context = { directory, availableNodes: availableNodes.value, signal: canvasController.signal, flow };
  void canvasHistory.batch(() => importLocalCanvasFiles(paths, screenToFlowCoordinate(point), context)).catch(error => {
    if (!context.signal.aborted) ElMessage.error(error instanceof Error ? error.message : "文件导入失败");
  });
}

function selectFiles(position: { x: number; y: number }) {
  const directory = project.value?.directory;
  if (!props.active || props.settingsVisible || !canvasId.value || !directory) return;
  const context = { directory, availableNodes: availableNodes.value, signal: canvasController.signal, flow };
  const input = document.createElement("input");
  input.type = "file";
  input.multiple = true;
  input.onchange = async () => {
    const files = Array.from(input.files ?? []);
    if (!files.length || context.signal.aborted) return;
    try {
      await canvasHistory.batch(() => importCanvasFiles(files, position, context));
    } catch (error) {
      ElMessage.error(error instanceof Error ? error.message : "文件导入失败");
    }
  };
  input.click();
}

function createEmptyNode(type: string) {
  if (!props.active || props.settingsVisible || !project.value?.directory || !canvasReady.value || flow.getNodes.value.length) return;
  const rect = canvasElement.value?.getBoundingClientRect();
  if (!rect) return;
  const center = screenToFlowCoordinate({ x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 });
  void nodeMenuRef.value?.addNode(type, { x: center.x - 200, y: center.y - 160 });
}

function addNodeAtPointer() {
  if (!props.active || props.settingsVisible || !project.value?.directory || !canvasReady.value) return;
  const rect = canvasElement.value?.getBoundingClientRect();
  if (!rect) return;
  const position = pointerPosition ?? { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
  void nodeMenuRef.value?.openMenu(new MouseEvent("contextmenu", { clientX: position.x, clientY: position.y }), true);
}

async function changeHistory(direction: "undo" | "redo") {
  try {
    await canvasHistory[direction]();
    edgeDisconnect.value = undefined;
  } catch (error) {
    ElMessage.error(
      axios.isAxiosError<{ message?: string }>(error)
        ? error.response?.data.message || "恢复工作台失败"
        : error instanceof Error
        ? error.message
        : "恢复工作台失败"
    );
  }
}

const nextNodeSerial = ref(1);
provide("nextNodeSerial", nextNodeSerial);
type CanvasSnapshotEntry = Pick<TextSnapshot, "revision" | "encoding">;
const canvasSnapshotMap = new Map<string, CanvasSnapshotEntry>();
function canvasSnapshotKey(directory: string, fileName: string) {
  return `${directory}\0${fileName}`;
}
function deleteDirectorySnapshots(directory: string) {
  const prefix = `${directory}\0`;
  for (const key of canvasSnapshotMap.keys()) {
    if (key.startsWith(prefix)) canvasSnapshotMap.delete(key);
  }
}
const canvasSnapshots = {
  get: (directory: string, fileName: string) => canvasSnapshotMap.get(canvasSnapshotKey(directory, fileName)),
  set: (directory: string, fileName: string, snapshot: CanvasSnapshotEntry) => {
    canvasSnapshotMap.set(canvasSnapshotKey(directory, fileName), snapshot);
  },
  move: (directory: string, previous: string, target: string) => {
    if (!directory || previous === target) return;
    const prevKey = canvasSnapshotKey(directory, previous);
    const snapshot = canvasSnapshotMap.get(prevKey);
    if (!snapshot) return;
    canvasSnapshotMap.delete(prevKey);
    canvasSnapshotMap.set(canvasSnapshotKey(directory, target), snapshot);
  },
};
provide("canvasSnapshots", canvasSnapshots);
let activeCanvasBinding = { directory: "", fileName: "" };
let saving = Promise.resolve();
let flushing = Promise.resolve();
let saveError: unknown;
let savePaused = false;
let saveCancelled = false;
let changedWhilePaused = false;
let saveRevision = 0;
const saveCanvas = debounce((directory: string, fileName: string) => {
  if (!directory || !fileName || activeCanvasBinding.directory !== directory || activeCanvasBinding.fileName !== fileName) return;
  const flow = toObject();
  const revision = saveRevision;
  const serialWatermark = nextNodeSerial.value;
  // ACT: 同页保存按顺序完成，防止慢请求覆盖后续修改；带文件版本校验防止跨端或跨浏览器静默覆盖。
  saving = saving.then(async () => {
    if (saveCancelled) return;
    try {
      const files = useWorkspaceFiles(directory);
      const payload = {
        codaCanvas: true,
        nextNodeSerial: serialWatermark,
        data: { nextNodeSerial: serialWatermark },
        nodes: flow.nodes,
        edges: flow.edges,
        viewport: flow.viewport,
      };
      const snapshot = canvasSnapshots.get(directory, fileName);
      if (!snapshot) throw new Error("工作台文件版本未知，请重新打开工作台");
      const nextRevision = await files.writeTextSnapshot(fileName, `${JSON.stringify(payload, null, 2)}\n`, snapshot);
      canvasSnapshots.set(directory, fileName, { revision: nextRevision, encoding: snapshot.encoding });
      if (project.value?.directory === directory) {
        saveError = undefined;
        canvasSaveError.value = "";
        if (revision === saveRevision) canvasDirty.value = false;
      }
    } catch (err) {
      if (saveCancelled) return;
      if (project.value?.directory === directory) {
        saveError = err;
        canvasSaveError.value = axios.isAxiosError<{ message?: string }>(err) ? err.response?.data.message || err.message : err instanceof Error ? err.message : "工作台保存失败";
      }
      ElMessage.error(
        axios.isAxiosError<{ message?: string }>(err)
          ? err.response?.data.message || "工作台保存失败"
          : err instanceof Error
          ? err.message
          : "工作台保存失败"
      );
    }
  });
}, 500);

// 实时保存：任何改动 500ms 后写盘；窗口隐藏或关闭时把还在等待的改动立刻写出，不留到下次防抖。
function flushOnHide() {
  if (document.visibilityState === "hidden") saveCanvas.flush();
}
document.addEventListener("visibilitychange", flushOnHide);
window.addEventListener("pagehide", saveCanvas.flush);
onBeforeUnmount(() => {
  document.removeEventListener("visibilitychange", flushOnHide);
  window.removeEventListener("pagehide", saveCanvas.flush);
});

function scheduleCanvasSave() {
  if (saveCancelled || !activeCanvasBinding.directory || !activeCanvasBinding.fileName) return;
  if (project.value?.directory !== activeCanvasBinding.directory || canvasId.value !== activeCanvasBinding.fileName) return;
  canvasDirty.value = true;
  saveRevision++;
  if (savePaused) {
    changedWhilePaused = true;
    return;
  }
  saveCanvas(activeCanvasBinding.directory, activeCanvasBinding.fileName);
}

function scheduleCanvasChange() {
  scheduleCanvasSave();
  canvasHistory.record();
}

const elementSaveWatchers = new Map<Node | Edge, () => void>();
const nodeRuntimeFields = new Set([
  "data",
  "computedPosition",
  "handleBounds",
  "selected",
  "dimensions",
  "isParent",
  "resizing",
  "dragging",
  "events",
]);
const edgeRuntimeFields = new Set(["data", "selected", "sourceNode", "targetNode", "sourceX", "sourceY", "targetX", "targetY", "events"]);
// ACT: 仅增删、替换元素时扫描列表；位移与 data 各自监听，单个节点变化不遍历其余节点。
watch(
  () => [...flow.nodes.value, ...flow.edges.value],
  (elements) => {
    const current = new Set<Node | Edge>(elements);
    for (const [element, stop] of elementSaveWatchers) {
      if (!current.has(element)) {
        stop();
        elementSaveWatchers.delete(element);
      }
    }
    for (const element of elements) {
      if (isNode(element)) {
        const typedNode = element as Node & { serial?: number; colorIndex?: number };
        if (typedNode.type === "canvasGroup") {
          if ("serial" in typedNode) Reflect.deleteProperty(typedNode, "serial");
          if ("colorIndex" in typedNode) Reflect.deleteProperty(typedNode, "colorIndex");
        } else {
          const currentSerial = Number(typedNode.serial);
          if (Number.isInteger(currentSerial) && currentSerial > 0) {
            if (currentSerial >= nextNodeSerial.value) nextNodeSerial.value = currentSerial + 1;
          } else {
            typedNode.serial = nextNodeSerial.value++;
          }
        }
      }
      if (elementSaveWatchers.has(element)) continue;
      // 与 toObject 排除的运行态字段保持一致，其他自定义持久字段仍参与自动保存。
      const runtimeFields = isNode(element) ? nodeRuntimeFields : edgeRuntimeFields;
      const stopFields = watch(
        () =>
          Object.keys(element)
            .filter((key) => !runtimeFields.has(key))
            .map((key) => Reflect.get(element, key)),
        scheduleCanvasChange,
        { deep: true, flush: "post" }
      );
      const stopData = watch(() => element.data, scheduleCanvasSave, { deep: true, flush: "post" });
      const stopName = isNode(element)
        ? watch(
            () => element.data?.label,
            () => canvasHistory.record(),
            { flush: "post" }
          )
        : () => {};
      elementSaveWatchers.set(element, () => {
        stopFields();
        stopData();
        stopName();
      });
    }
    scheduleCanvasChange();
  },
  { immediate: true, flush: "post" }
);
onScopeDispose(() => elementSaveWatchers.forEach((stop) => stop()));
watch(() => [viewport.value.x, viewport.value.y, viewport.value.zoom], scheduleCanvasSave, { flush: "post" });

watch(
  [() => project.value?.directory, canvasId],
  ([directory, fileName], [previousDirectory, previousFileName]) => {
    if (directory !== previousDirectory) {
      if (!savePaused) saveCanvas.flush();
      saveCanvas.cancel();
      activeCanvasBinding = { directory: directory ?? "", fileName: "" };
      changedWhilePaused = false;
      saveError = undefined;
      canvasSaveError.value = "";
      canvasDirty.value = false;
      if (canvasId.value) canvasId.value = "";
      workspaceController.abort(new Error("工作区已切换，本轮工作台操作已停止"));
      workspaceController = new AbortController();
      if (previousDirectory) {
        void saving.finally(() => {
          if (project.value?.directory !== previousDirectory) deleteDirectorySnapshots(previousDirectory);
        });
      }
    } else {
      if (fileName !== previousFileName && !savePaused) saveCanvas.flush();
      activeCanvasBinding = { directory: directory ?? "", fileName: fileName ?? "" };
    }
    edgeDisconnect.value = undefined;
    dragCopy = undefined;
    pointerPosition = undefined;
    resetCanvasKeys();
    // 同一实例只在重新装载工作台时失效；重命名仅更新保存路径。
    if (directory !== previousDirectory || !fileName || !previousFileName) {
      canvasController.abort(new Error("工作台已重新加载，本次工作台调用已停止"));
      canvasController = new AbortController();
    }
  },
  { flush: "sync" }
);

// ACT: 切换显示面板不会卸载工作台；仅清理交互，不中断本轮工具调用。
watch(() => props.active, (active) => {
  if (!active) libraryVisible.value = false;
  edgeDisconnect.value = undefined;
  dragCopy = undefined;
  pointerPosition = undefined;
  resetCanvasKeys();
}, { flush: "sync" });

function flushCanvasSave(action?: () => Promise<void>): Promise<void> {
  // ACT: 完整保存及其文件操作串行执行，重命名暂停期间的显式保存也必须等待。
  const next = flushing.then(() => saveCanvasState(action)).then(() => { canvasSaveError.value = ""; }, error => {
    canvasSaveError.value = axios.isAxiosError<{ message?: string }>(error) ? error.response?.data.message || error.message : error instanceof Error ? error.message : "工作台保存失败";
    throw error;
  });
  flushing = next.catch(() => {});
  return next;
}

async function saveCanvasState(action?: () => Promise<void>) {
  if (saveCancelled) throw new Error("工作台保存已取消");
  const directory = project.value?.directory;
  const currentMatches = () => !!directory && project.value?.directory === directory && activeCanvasBinding.directory === directory && !!activeCanvasBinding.fileName && canvasId.value === activeCanvasBinding.fileName;
  await Promise.all(flow.getNodes.value.map((node) => useNodeEvent(node.id, flow).emit("save")));
  await nextTick();
  if (saveCancelled) throw new Error("工作台保存已取消");
  if (saveError && currentMatches()) saveCanvas(activeCanvasBinding.directory, activeCanvasBinding.fileName);
  if (action) savePaused = true;
  try {
    let revision: number;
    do {
      if (saveCancelled) throw new Error("工作台保存已取消");
      revision = saveRevision;
      if (changedWhilePaused) {
        if (currentMatches()) saveCanvas(activeCanvasBinding.directory, activeCanvasBinding.fileName);
        changedWhilePaused = false;
      }
      saveCanvas.flush();
      await saving;
      if (saveError) throw saveError;
      if (directory && project.value?.directory !== directory) break;
      // 工作台写入期间节点可能完成生成，等新增落盘后重新保存变化。
      await Promise.all(flow.getNodes.value.map((node) => useNodeEvent(node.id, flow).emit("save")));
      await nextTick();
    } while (revision !== saveRevision);
    if (saveCancelled) throw new Error("工作台保存已取消");
    await action?.();
  } finally {
    if (action && !saveCancelled) {
      savePaused = false;
      if (changedWhilePaused && currentMatches()) saveCanvas(activeCanvasBinding.directory, activeCanvasBinding.fileName);
      changedWhilePaused = false;
    }
  }
}

function cancelCanvasSave() {
  saveCancelled = true;
  savePaused = true;
  changedWhilePaused = false;
  saveCanvas.cancel();
}
function canUseCanvasClipboard(event: Event) {
  const target = event.target;
  // 分屏时只有活动分区接管落在 body 上的复制粘贴。
  return props.active && (!pane || pane.isActive()) && !event.defaultPrevented && !props.settingsVisible && !!canvasId.value && !!project.value?.directory
    && target instanceof Element
    && !target.closest("input, textarea, select, button, [contenteditable]:not([contenteditable='false']), [role='textbox'], [role='slider'], [role='dialog'], #agentPanel, #taskLogPanel")
    && (target === document.body || target === document.documentElement || canvasElement.value?.contains(target));
}

function beforeClipboard(event: Event) {
  if (!canUseCanvasClipboard(event)) return;
  if (event.type === "beforecopy" && (!flow.getSelectedNodes.value.length || window.getSelection()?.toString())) return;
  // ACT: WKWebView 通过 beforecopy/beforepaste 判定非输入区能否使用原生编辑菜单。
  event.preventDefault();
}

function copyNode(event: ClipboardEvent) {
  if (!canUseCanvasClipboard(event) || !flow.getSelectedNodes.value.length || window.getSelection()?.toString()) return;
  event.preventDefault();
  void copySelectedNodes();
}

function imageOutput(data: { outputs?: Record<string, NodeOutput | undefined> } | undefined) {
  for (const output of Object.values(data?.outputs ?? {})) {
    if (output?.dataType !== "IMAGE" || !output.value || typeof output.value !== "object") continue;
    if (typeof output.value.url === "string" && output.value.url) return output.value;
  }
}

async function copyImageNodeToClipboard(directory: string, node: Parameters<typeof copyNodeToClipboard>[0]) {
  const output = imageOutput(node.data);
  if (!output) return false;
  const content = await useWorkspaceFiles(directory).read(output.url);
  await writeClipboardImage(new Blob([content], { type: output.mimeType || "image/png" }));
  return true;
}

async function copySelectedNodes() {
  if (copyingNodes || !project.value?.directory) return;
  const nodes = getSelectionTree(flow.getSelectedNodes.value, flow.getNodes.value);
  if (!nodes.length) return;
  const directory = project.value.directory;
  const signal = canvasController.signal;
  copyingNodes = true;
  try {
    if (nodes.length === 1 && await copyImageNodeToClipboard(directory, { data: nodes[0]!.data ?? {} })) {
      ElMessage.success("已复制图片");
      return;
    }
    const ids = new Set(nodes.map(node => node.id));
    const snapshot = toObject();
    const savedNodes = new Map(snapshot.nodes.map(node => [node.id, node]));
    const copies = await Promise.all(nodes.map(async node => {
      const patch = await useNodeEvent(node.id, flow).emit("copy");
      const saved = savedNodes.get(node.id)!;
      const parentNode = ids.has(saved.parentNode ?? "") ? saved.parentNode : undefined;
      return { ...saved, data: { ...saved.data, ...patch }, parentNode,
        ...(saved.parentNode && !parentNode ? { extent: undefined, expandParent: false } : {}),
        position: parentNode ? { ...saved.position } : { x: node.computedPosition.x, y: node.computedPosition.y } };
    }));
    signal.throwIfAborted();
    if (nodes.some(node => findNode(node.id) !== node)) throw new Error("节点已变化，请重新复制");
    const edges = snapshot.edges.filter(edge => ids.has(edge.source) && ids.has(edge.target));
    await copyNodesToClipboard(copies, edges, directory);
  } catch (error) {
    if (!signal.aborted) ElMessage.error(error instanceof Error ? error.message : "节点复制失败");
  } finally {
    copyingNodes = false;
  }
}

async function pasteNode(event: ClipboardEvent) {
  if (!canUseCanvasClipboard(event)) return;
  const text = event.clipboardData?.getData("text/plain") ?? "";
  if (nodeClipboardCommand.test(text)) {
    event.preventDefault();
    await pasteNodeAtCenter(text);
    return;
  }
  const canvasSignal = canvasController.signal;
  let files = getClipboardMediaFiles(event);
  if (files.length || text.trim()) event.preventDefault();
  // ACT: 部分 WebView 不向 paste 事件暴露剪贴板文件，桌面端回退到原生剪贴板读取。
  if (!files.length && isDesktop) files = await readClipboardFiles().catch(() => []);
  if (canvasSignal.aborted) return;
  if (!files.length && text.trim()) files = [new File([text], "粘贴文本.txt", { type: "text/plain" })];
  if (!files.length) return;
  event.preventDefault();
  const position = pastePosition();
  if (position) await importCanvasContent(files, position);
}

function pastePosition() {
  const rect = canvasElement.value?.getBoundingClientRect();
  if (!rect) return;
  const point = pointerPosition && pointerPosition.x >= rect.left && pointerPosition.x <= rect.right && pointerPosition.y >= rect.top && pointerPosition.y <= rect.bottom
    ? pointerPosition
    : { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
  return screenToFlowCoordinate(point);
}

async function pasteNodeAtCenter(command?: string) {
  const position = pastePosition();
  if (position) await pasteClipboardNode(position, command);
}

async function importCanvasContent(files: File[], position: { x: number; y: number }) {
  const directory = project.value?.directory;
  if (!directory) return false;
  const canvasSignal = canvasController.signal;
  try {
    await canvasHistory.batch(() => importCanvasFiles(files, position, { directory, availableNodes: availableNodes.value, signal: canvasSignal, flow }));
    return true;
  } catch (error) {
    if (!canvasSignal.aborted) ElMessage.error(error instanceof Error ? error.message : "剪贴板内容导入失败");
    return false;
  }
}

async function pasteClipboardNode(position: { x: number; y: number }, command?: string) {
  if (!props.active || !canvasId.value || !project.value?.directory) return false;
  const canvasSignal = canvasController.signal;
  try {
    const directory = project.value.directory;
    const text = command ?? (await readClipboardText());
    const snapshot = await readClipboardNodes(text, directory);
    if (canvasSignal.aborted) return false;
    if (snapshot) {
      if (snapshot.nodes.some(node => node.type !== "canvasGroup" && !availableNodes.value.some(item => item.type === node.type))) {
        throw new Error("请先安装并启用对应的节点插件");
      }
      const ids = new Map(snapshot.nodes.map(node => [node.id, crypto.randomUUID()]));
      const roots = snapshot.nodes.filter(node => !node.parentNode);
      const left = Math.min(...roots.map(node => node.position.x));
      const top = Math.min(...roots.map(node => node.position.y));
      await canvasHistory.batch(async () => {
        flow.removeSelectedElements();
        addNodes(snapshot.nodes.map(node => {
          const { serial: _serial, colorIndex: _colorIndex, ...restNode } = node as Node & { serial?: number; colorIndex?: number };
          return {
            ...restNode,
            id: ids.get(node.id)!,
            parentNode: ids.get(node.parentNode ?? ""),
            selected: true,
            position: node.parentNode ? node.position : { x: position.x + node.position.x - left, y: position.y + node.position.y - top },
          };
        }));
        await nextTick();
        if (canvasSignal.aborted) return;
        addEdges(snapshot.edges.map(edge => ({ ...edge, id: crypto.randomUUID(), source: ids.get(edge.source)!, target: ids.get(edge.target)! })));
      });
      return true;
    }
    const files = await readClipboardFiles().catch((error): File[] => {
      if (text.trim()) return [];
      throw error;
    });
    if (canvasSignal.aborted) return false;
    if (!files.length && text.trim()) files.push(new File([text], "粘贴文本.txt", { type: "text/plain" }));
    if (!files.length) throw new Error("剪贴板中没有可粘贴的节点、文本、图片、视频或音频");
    return await importCanvasContent(files, position);
  } catch (error) {
    const pasteShortcut = generalSettings.value.canvasShortcuts.paste;
    const clipboardMessage = getShortcutBindings(pasteShortcut).some(binding => /^(Ctrl|Meta)\+KeyV$/.test(binding))
      ? `无法读取剪贴板，请在工作台上按 ${shortcutLabel(pasteShortcut)} 粘贴`
      : "无法读取剪贴板，请允许浏览器访问剪贴板";
    if (!canvasSignal.aborted)
      ElMessage.error(
        error instanceof DOMException && error.name === "NotAllowedError" ? clipboardMessage : error instanceof Error ? error.message : "剪贴板内容粘贴失败"
      );
    return false;
  }
}
function clearGesture() {
  gestureScale = undefined;
}

function zoomCanvas(event: WheelEvent | (Event & { scale: number; clientX?: number; clientY?: number })) {
  if (event.type === "gestureend") gestureScale = undefined;
  else if (event.type === "gesturestart" && "scale" in event && Number.isFinite(event.scale) && event.scale > 0) {
    gestureScale = event.scale;
  }
  if (!props.active || props.settingsVisible || document.fullscreenElement || flow.userSelectionActive.value) return;
  const target = event.target instanceof Element ? event.target : event.target instanceof globalThis.Node ? event.target.parentElement : null;
  if (!target || !target.closest(".vue-flow") || target.closest(".vue-flow__panel, .vue-flow__minimap")) return;
  let factor: number;
  let point = pointerPosition;
  if ("scale" in event) {
    if (!Number.isFinite(event.scale) || event.scale <= 0) return;
    factor = event.type === "gesturechange" && gestureScale !== undefined && gestureScale > 0 ? event.scale / gestureScale : 1;
    gestureScale = event.type === "gestureend" ? undefined : event.scale;
    if (typeof event.clientX === "number" && typeof event.clientY === "number" && (event.clientX || event.clientY)) {
      point = { x: event.clientX, y: event.clientY };
    }
  } else {
    // ACT: Chromium 捏合发送 Ctrl+wheel，但不发送 Control 按键；WebKit 使用上方原生 gesture 事件。
    const pinching = event.ctrlKey && !pressedCodes.has("ControlLeft") && !pressedCodes.has("ControlRight");
    // 无需按键的滚轮缩放让节点控件保留自己的滚动；显式缩放快捷键及捏合仍沿用原行为。
    if (defaultWheelZoom.value && !pinching && !zoomKeyPressed.value
      && target.closest(".nowheel, input, textarea, select, [contenteditable]:not([contenteditable='false']), [role='slider']")) return;
    if (!pinching && !shortcutPressed(event, generalSettings.value.canvasShortcuts.zoom, pressedCodes)) {
      if (!event.ctrlKey) return;
      // 实体 Ctrl 未绑定缩放时，阻止 Vue Flow 和节点骨架将它误判为捏合。
      factor = 1;
    } else if (pinching && gestureScale !== undefined) {
      factor = 1;
    } else if (pinching) {
      factor = 2 ** (-event.deltaY * (event.deltaMode === 1 ? 0.05 : 0.02));
    } else {
      // ACT: @vue-flow/core 的 wheelDelta 在 macOS 下若检测到 event.ctrlKey 会额外乘以 10（误判为捏合微步）；非捏合的实体 Ctrl 滚轮缩放需剔除该倍数，保留标准滚轮速度。
      const delta = wheelDelta(event) / (event.ctrlKey && isMacOs() ? 10 : 1);
      factor = 2 ** delta;
    }
    point = { x: event.clientX, y: event.clientY };
  }
  const zoom = flow.d3Zoom.value;
  const selection = flow.d3Selection.value;
  if (!zoom || !selection) return;
  event.preventDefault();
  event.stopPropagation();
  if (!Number.isFinite(factor) || factor <= 0 || factor === 1) return;
  const bounds = selection.node()?.getBoundingClientRect();
  if (!bounds) return;
  point ??= { x: bounds.left + bounds.width / 2, y: bounds.top + bounds.height / 2 };
  selection.call<[number, [number, number], Event]>(zoom.scaleBy, factor, [point.x - bounds.left, point.y - bounds.top], event);
}

function preventMiddleClick(event: MouseEvent) {
  if (event.button === 1) event.preventDefault();
}

function updateCanvasSelection(event: MouseEvent | KeyboardEvent) {
  if (event.type === "pointerdown") spaceTap = false;
  // 失焦期间可能漏掉修饰键；不能在按下到抬起之间改变已命中的选区，避免 click 落到工作台清空选择。
  if (event.type === "pointerdown" && event.target instanceof Element && event.target.closest(".vue-flow__nodesselection-rect")) return;
  flow.multiSelectionActive.value = props.active && !props.settingsVisible && !handMode.value
    && shortcutPressed(event, generalSettings.value.canvasShortcuts.multiSelection, pressedCodes);
}

function updateCanvasKeys(event: KeyboardEvent) {
  if (event.type === "keydown") {
    pressedCodes.add(event.code);
  } else pressedCodes.delete(event.code);
  // 工作台留在后台（所在层 inert）或分屏时不是活动分区，焦点落在 body 上，不能把其他页面的按键当成画布操作。
  if (!props.active || props.settingsVisible || canvasElement.value?.closest("[inert]") || (pane && !pane.isActive())) return resetCanvasKeys();
  const target = event.target;
  const shortcuts = generalSettings.value.canvasShortcuts;
  const inCanvas =
    target instanceof Element &&
    !target.closest("[role='dialog'], #agentPanel, #taskLogPanel") &&
    (target === document.body || target === document.documentElement || canvasElement.value?.contains(target));
  // None 只配置默认鼠标手势，不能触发会禁用节点交互的临时抓手或节点内部缩放。
  zoomKeyPressed.value = !event.isComposing && shortcutPressed(event, getShortcutBindings(shortcuts.zoom).filter(binding => binding !== "None").join(" / "), pressedCodes);
  selectionKeyPressed.value = !event.isComposing && shortcutPressed(event, shortcuts.selection, pressedCodes);
  if (!selectionKeyPressed.value && !flow.userSelectionActive.value) flow.userSelectionRect.value = null;
  const editing =
    !(target instanceof Element) ||
    !!target.closest("input, textarea, select, button, [contenteditable]:not([contenteditable='false']), [role='textbox'], [role='slider']");
  panKeyPressed.value = !!inCanvas && !editing && !event.isComposing
    && shortcutPressed(event, getShortcutBindings(shortcuts.pan).filter(binding => binding !== "None").join(" / "), pressedCodes);
  updateCanvasSelection(event);
  // 选中单个卡片时轻按空格切换媒体播放；按住期间有指针操作（如平移拖动）则不触发，输入与控件内保留原生空格。
  if (event.code === "Space" && !event.repeat) {
    if (event.type === "keydown") spaceTap = !!inCanvas && !editing && !event.isComposing && !event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey;
    else if (spaceTap) {
      spaceTap = false;
      const selected = flow.getSelectedNodes.value;
      if (selected.length === 1) useNodeEvent(selected[0]!.id, flow).emit("togglePlayback");
    }
  }
  if (event.type === "keyup" || event.defaultPrevented || event.isComposing || !inCanvas || editing) return;
  const action = ([
    "group", "mergeGroup", "ungroup", "addNode", "moveTool", "handTool", "arrange", "search",
    "delete", "copy", "paste", "undo", "redo", "zoomIn", "zoomOut", "fitView",
  ] as const).find((action) =>
    shortcutMatches(event, shortcuts[action])
  );
  if (!action) {
    const nativeClipboardKey = (event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey
      && (event.code === "KeyV" || event.code === "KeyC" && flow.getSelectedNodes.value.length && !window.getSelection()?.toString());
    if (panKeyPressed.value || nativeClipboardKey || spaceTap) event.preventDefault();
    return;
  }
  if (!canvasId.value || !project.value?.directory) return;
  if (action === "copy" && (!flow.getSelectedNodes.value.length || window.getSelection()?.toString())) return;
  // 桌面快捷键直接复用原生剪贴板桥接；浏览器 Ctrl/Cmd+V 保留原生事件，避免额外读取权限。
  if (!isDesktop && action === "paste" && event.code === "KeyV" && (event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey) return;
  event.preventDefault();
  if (event.repeat) return;
  if (action === "delete") {
    const nodes = [...flow.getSelectedNodes.value];
    const menu = nodeMenuRef.value;
    if (!menu || !nodes.some((node) => node.deletable !== false)) return;
    void canvasHistory
      .batch(() => menu.deleteSelection(nodes))
      .catch((error) => {
        ElMessage.error(error instanceof Error ? error.message : "节点删除失败");
      });
    return;
  }
  if (action === "copy") void copySelectedNodes();
  else if (action === "paste") void pasteNodeAtCenter();
  else if (action === "undo" || action === "redo") void changeHistory(action);
  else if (action === "group" || action === "mergeGroup" || action === "ungroup") {
    void selectionToolbarRef.value?.operate(action);
  } else if (action === "addNode") addNodeAtPointer();
  else if (action === "moveTool" || action === "handTool") selectedTool.value = action === "handTool" ? "hand" : "move";
  else if (action === "arrange") void canvasControlsRef.value?.arrangeNodes();
  else if (action === "search") nodeSearchRef.value?.open();
  else void flow[action]();
}

function resetCanvasKeys() {
  pressedCodes.clear();
  spaceTap = false;
  gestureScale = undefined;
  zoomKeyPressed.value = false;
  panKeyPressed.value = false;
  selectionKeyPressed.value = getShortcutBindings(generalSettings.value.canvasShortcuts.selection).includes("None");
  flow.multiSelectionActive.value = false;
  if (!flow.userSelectionActive.value) flow.userSelectionRect.value = null;
}

watch([() => props.active, () => props.settingsVisible, () => generalSettings.value.canvasShortcuts], resetCanvasKeys, { deep: true, flush: "sync", immediate: true });

// 宿主在安装插件后派发（lib/desktopProtocol.ts 声明事件类型）。
function refreshInstalled(event: Event) {
  const { type, name } = (event as CustomEvent<{ type: string; name: string }>).detail;
  if (type === "node") void loadRemoteNodes(name);
}

const refreshNodeConfig = () => { void loadRemoteNodes(); };
let stopFileDrop: (() => void) | undefined;

onMounted(() => {
  // 在捕获阶段同步修饰键，避免节点编辑器截断 keydown/keyup 后缩放状态丢失或卡住。
  window.addEventListener("keydown", updateCanvasKeys, true);
  window.addEventListener("keyup", updateCanvasKeys, true);
  window.addEventListener("blur", resetCanvasKeys);
  window.addEventListener("gestureend", clearGesture, true);
  window.addEventListener("coda:plugin-installed", refreshInstalled);
  window.addEventListener("coda:node-config-updated", refreshNodeConfig);
  document.addEventListener("paste", pasteNode);
  document.addEventListener("copy", copyNode);
  document.addEventListener("beforecopy", beforeClipboard);
  document.addEventListener("beforepaste", beforeClipboard);
  stopFileDrop = onFileDrop(handleShellFileDrop);
  void loadRemoteNodes();
});
onBeforeUnmount(() => {
  window.removeEventListener("keydown", updateCanvasKeys, true);
  window.removeEventListener("keyup", updateCanvasKeys, true);
  window.removeEventListener("blur", resetCanvasKeys);
  window.removeEventListener("gestureend", clearGesture, true);
  window.removeEventListener("coda:plugin-installed", refreshInstalled);
  window.removeEventListener("coda:node-config-updated", refreshNodeConfig);
  document.removeEventListener("paste", pasteNode);
  document.removeEventListener("copy", copyNode);
  document.removeEventListener("beforecopy", beforeClipboard);
  document.removeEventListener("beforepaste", beforeClipboard);
  stopFileDrop?.();
  workspaceController.abort(new Error("工作区已关闭"));
  canvasController.abort(new Error("工作台已关闭"));
  saveCanvas.flush();
  loadRequest++;
});

const nodeWindow = window as typeof window & {
  codaNodeHost?: { vue: typeof vueRuntime; vueFlow: typeof vueFlowRuntime; elementPlus: typeof elementPlusRuntime; three: typeof threeRuntime; modelIcons: typeof modelIconsRuntime };
  codaNodes?: NodeTypesObject;
};
nodeWindow.codaNodeHost = Object.defineProperty({
  vue: vueRuntime, vueFlow: vueFlowRuntime, elementPlus: elementPlusRuntime, three: threeRuntime, modelIcons: modelIconsRuntime,
}, "ai", { get: rejectObsoleteNodeAi });
provide("nodeConfig", (nodeType: string) => nodeConfigs.value[nodeType] ?? {});
const getWorkspaceFiles = () => {
  const directory = project.value?.directory;
  if (!directory) throw new Error("请先选择工作目录");
  return useWorkspaceFiles(directory);
};
const getWorkspaceDirectory = () => {
  const directory = project.value?.directory;
  if (!directory) throw new Error("请先选择工作目录");
  return directory;
};
const nodeAiHost: NodeAiHost = {
  siteId: effectiveCloudSite,
  run: ai.run,
  async prepare(directory: string) {
    const prepared = await prepareCloudProject(directory);
    workspaceStore.updateManifest(directory, prepared.manifest);
    return { projectId: prepared.manifest.projectId, siteId: prepared.siteId };
  },
};
setNodeAiHostFallback({
  host: nodeAiHost,
  workspaceFiles: getWorkspaceFiles,
  workspaceDirectory: getWorkspaceDirectory,
});
provide("workspaceFiles", getWorkspaceFiles);
provide("workspaceDirectory", getWorkspaceDirectory);
provide("nodeAiHost", nodeAiHost);
if (!isWeb) provide("nodeAsrHost", workspaceAudioTranscription);
provide("reloadRemoteNode", (type: string) => {
  const name = type.replace(/^remote-/, "");
  if (!type.startsWith("remote-") || !/^[a-z][a-zA-Z0-9]*$/.test(name)) throw new Error("节点类型无效");
  return loadNode(name, `/api/nodes/files?name=${name}`, true);
});

async function loadNode(name: string, url: string, force = false): Promise<void> {
  const nodeType = `remote-${name}`;
  const signal = canvasController.signal;
  const pending = nodeLoads.get(nodeType);
  if (pending) {
    if (!force) return pending;
    await pending.catch(() => {});
  }
  if (!force && nodeTypes.value[nodeType] && !nodeErrors.value[nodeType]) return;
  if (force) {
    signal.throwIfAborted();
    // ACT: 复用工作台修订号收敛等待期间的编辑；持续修改工作台时延后刷新，不额外维护节点修订状态。
    let revision: number;
    do {
      revision = saveRevision;
      await Promise.all(flow.getNodes.value.filter(node => node.type === nodeType).map(node => useNodeEvent(node.id, flow).emit("save", "reload")));
      await nextTick();
      signal.throwIfAborted();
    } while (revision !== saveRevision);
    const loading = nodeLoads.get(nodeType);
    if (loading) return loading;
  }
  delete nodeErrors.value[nodeType];
  const nodeLoad = loadNodeComponent(name, url, force)
    .then((remoteNode) => {
      // 同类型节点共享组件，运行错误由每个节点自己的边界显示。
      nodeTypes.value = { ...nodeTypes.value, [nodeType]: markRaw(remoteNode) };
    })
    .catch((error) => {
      nodeErrors.value[nodeType] = error instanceof Error ? error.message : String(error);
      throw error;
    })
    .finally(() => nodeLoads.delete(nodeType));
  nodeLoads.set(nodeType, nodeLoad);
  return nodeLoad;
}

async function loadRemoteNodes(reloadName?: string) {
  if (reloadName) nodeReloads.add(reloadName);
  const requestId = ++loadRequest;
  const signal = canvasController.signal;
  nodeListLoading.value = true;
  try {
    const { data } = await axios.get<{ code: number; data: { name: string; displayName: string; url: string; enabled?: boolean; config?: Record<string, unknown> }[] }>(
      "/api/nodes/get",
      { headers: { "Cache-Control": "no-cache", "x-coda-workspace": "1" } }
    );
    if (requestId !== loadRequest) return;
    if (data.code !== 200 || !Array.isArray(data.data)) throw new Error("节点列表格式错误");
    const nodes = data.data.filter(node => {
      if (!node || typeof node.name !== "string" || !/^[a-z][a-zA-Z0-9]*$/.test(node.name) || node.url !== `/api/nodes/files?name=${node.name}`) {
        console.error("节点地址无效", node);
        return false;
      }
      return true;
    });
    nodeConfigs.value = Object.fromEntries(nodes.map(node => [`remote-${node.name}`, node.config ?? {}]));
    const enabledNodes = nodes.filter(node => node.enabled !== false);
    // 节点各自加载完成后即可出现在菜单中，不等待其他节点的脚本。
    nodeOptions.value = enabledNodes.map(node => ({ type: `remote-${node.name}`, label: node.displayName }))
      .sort((left, right) => left.type.localeCompare(right.type));
    // ACT: 安装事件合并到最新列表请求，避免连续更新不同节点时丢失较早的刷新名称。
    const reloadNames = new Set(nodeReloads);
    nodeReloads.clear();
    await Promise.all(
      enabledNodes.map(async (node) => {
        const nodeType = `remote-${node.name}`;
        try {
          if (nodeTypes.value[nodeType] && !nodeErrors.value[nodeType] && !reloadNames.has(node.name)) return;
          await loadNode(node.name, node.url, reloadNames.has(node.name));
        } catch (error) {
          console.error("加载远端节点失败", node, error);
          // 保存拒绝时旧组件仍可用，不从节点菜单中移除；脚本加载错误仍排除。
          if (nodeTypes.value[nodeType] && !nodeErrors.value[nodeType]) {
            if (reloadNames.has(node.name) && !signal.aborted) ElMessage.warning({
              message: `${node.displayName}已安装，但当前节点无法刷新。请等待任务结束后，点击节点右上角的刷新按钮。`,
              grouping: true,
            });
          }
        }
      })
    );
  } catch (error) {
    if (requestId === loadRequest) console.error("获取远端节点列表失败", error);
  } finally {
    if (requestId === loadRequest) nodeListLoading.value = false;
  }
}

function getNodeColorIndex(node?: { serial?: unknown; colorIndex?: unknown }) {
  const colorIndex = Number(node?.colorIndex);
  if (Number.isInteger(colorIndex) && colorIndex >= 0 && colorIndex < 12) return colorIndex;
  const serial = Number(node?.serial);
  return Number.isInteger(serial) && serial > 0 ? ((serial - 1) * 5) % 12 : 0;
}

const defaultEdgeOptions = markRaw({
  type: "simplebezier",
  animated: false,
  class: ({ sourceNode, targetNode }: GraphEdge) => {
    const colorClass = `edgeColor${getNodeColorIndex(sourceNode as Node & { serial?: number; colorIndex?: number })}`;
    if (!sourceNode.selected && !sourceNode.dragging && !targetNode.selected && !targetNode.dragging) return colorClass;
    return [
      colorClass,
      "edgeNodeActive",
      generalSettings.value.canvasEdgeColorMode !== "none" && "edgeActive",
      generalSettings.value.canvasEdgeAnimationEnabled && "animated",
    ].filter(Boolean).join(" ");
  },
  focusable: false,
  selectable: false,
  updatable: false,
  interactionWidth: 40,
});
</script>

<style lang="scss" scoped>
.canvas {
  width: 100%;
  height: 100%;
  background-color: var(--uiBgAppNested, var(--uiBgCanvas));

  &.handMode :deep(.vue-flow__transformationpane),
  &.handMode :deep(.vue-flow__transformationpane *) {
    pointer-events: none !important;
  }

  :deep(.vue-flow__pane.selection) {
    cursor: default;
  }

  :deep(.vue-flow__pane.draggable),
  &.handMode :deep(.vue-flow__pane) {
    cursor: grab;
  }

  :deep(.vue-flow__pane.dragging) {
    cursor: grabbing;
  }

  :deep(.vue-flow__node),
  :deep(.vue-flow__node.draggable),
  :deep(.vue-flow__node.draggable.dragging) {
    cursor: pointer;
  }

  &.edgesHidden :deep(.vue-flow__edges:not(:has(.edgeNodeActive))) {
    display: none;
  }
  &.edgesHidden :deep(.vue-flow__handle:not(.connectedNodeActive)) {
    // Vue Flow 仍会测量隐藏端口，必须保留布局以免零尺寸污染连线坐标。
    visibility: hidden !important;
  }

  // 桌面 WebKit 在框选时可能触发原生文本选择绘制；工作台内容除少数输入控件外整体不可选。
  .canvasDots {
    z-index: 0;
    pointer-events: none;
  }

  // 系统文件拖到画布空白处时的轻提示：整块淡蓝铺底加居中说明，不拦截命中测试。
  .fileDropHint {
    z-index: 4;
    display: flex;
    align-items: center;
    justify-content: center;
    pointer-events: none;
    background: color-mix(in srgb, var(--uiBrand) 6%, transparent);
    animation: fileDropFade var(--uiDurationFast, 120ms) var(--uiEaseStandard, ease-out);

    span {
      padding: 8px 16px;
      border-radius: var(--uiRadiusFull);
      color: var(--uiBrandText);
      background: var(--uiBrandTint);
      font-size: var(--uiFontLabel);
      font-weight: 500;
    }
  }

  :deep(.vue-flow) {
    user-select: none;
  }
  :deep(.vue-flow input),
  :deep(.vue-flow textarea),
  :deep(.vue-flow [contenteditable="true"]) {
    user-select: text;
  }

  @for $i from 0 through 11 {
    :deep(.vue-flow__edge.edgeColor#{$i}) {
      --edgeSourceColor: var(--uiNode#{$i}Mid);
    }
  }

  :deep(.vue-flow__edge .vue-flow__edge-path) {
    stroke: var(--edgeSourceColor, var(--uiBorderControl));
    stroke-width: 1.5px;
    transition: stroke-width var(--uiDurationFast) var(--uiEaseStandard);
  }

  &[data-edge-mode="custom"] :deep(.vue-flow__edge .vue-flow__edge-path) {
    stroke: var(--canvasEdgeColor);
  }

  &[data-edge-mode="none"] :deep(.vue-flow__edge .vue-flow__edge-path) {
    stroke: var(--uiBorderControl);
  }

  :deep(.vue-flow__edge:hover .vue-flow__edge-path),
  :deep(.vue-flow__edge.edgeNodeActive .vue-flow__edge-path) {
    stroke-width: 2.5px;
  }

  :deep(.vue-flow__edge.animated .vue-flow__edge-path) {
    stroke-dasharray: 6 6;
  }

  :deep(.vue-flow__connection-path) {
    stroke: var(--uiBrand);
    stroke-width: 1.5px;
    stroke-dasharray: 4 4;
  }

  &:has(.selectionConnection) :deep(.vue-flow__node:not(.selected) .nodeHandle.target .handleDot) {
    transform: scale(1.25);
  }

  :deep(.vue-flow__selection) {
    border: 1px solid var(--uiBrand);
    border-radius: var(--uiRadiusSm);
    background: color-mix(in oklch, var(--uiBrand) 6%, transparent);
  }

  :deep(.vue-flow__nodesselection-rect) {
    box-sizing: content-box;
    padding: 8px;
    margin: -8px;
    border: 0;
    border-radius: var(--uiRadiusMd);
    background: transparent;
  }

  &.multiSelectionMode :deep(.vue-flow__nodesselection-rect) {
    pointer-events: none;
  }
}
.edgeDisconnect {
  position: fixed;
  z-index: var(--uiZPopover);
  width: 32px;
  height: 32px;
  padding: 0;
  transform: translate(-50%, -50%);
}

@keyframes fileDropFade {
  from { opacity: 0; }
}

@media (prefers-reduced-motion: reduce) {
  .canvas .fileDropHint { animation: none; }
}
</style>
