<template>
  <section class="canvas" aria-label="媒体画布" @dblclick="openAt" @contextmenu="openAt" @dragover.prevent @drop.prevent="drop">
    <canvasSurface :controller="canvas" :snapToGrid="snap" :onlyRenderVisibleElements="!measuring"
      :defaultViewport="initial.viewport" :defaultEdgeOptions="edgeOptions" :isValidConnection="valid"
      :class="{ edgesHidden: !showEdges }" @paneClick="menu = undefined"
      @moveStart="menu = undefined" @moveEnd="schedule" @nodeDragStop="commit"
      @init="ready" @nodesInitialized="afterMeasure" @edgeDoubleClick="disconnect">
      <template #node-card="{ id, data, selected }">
        <boardNode :card="data" :icon="icons[data.kind as NodeKind]" :name="names[data.kind as NodeKind]"
          :preview="!distant || measuring || selected" :single="single" :incoming="inputs.has(id)" :outgoing="outgoing.has(id)"
          @edit="schedule" @change="commit" @copy="duplicate(id)" @remove="remove(id)" @error="emit('notice', $event)">
          <template #editor>
            <component v-if="generationForm" :is="generationForm" :card="data" :sources="sources(id)"
              :account="account" :models="models" :loading="loading" @edit="schedule" @login="emit('login')"
              @generate="generate(id, $event)" @recover="track(data, 'recover')" @retry="track(data, 'submit')"
              @reorder="reorder(id, $event)" @remove="removeReference(id, $event)" />
            <button v-else-if="formFailed" class="loadForm" @click="loadForm">重新加载生成表单</button>
          </template>
        </boardNode>
      </template>
      <canvasEmpty v-if="initialized && !flow.nodes.value.length" :actions="emptyActions" @create="add($event as NodeKind)" />
      <canvasControls ref="tools" :controller="canvas" :binding="key[1]" :arrange="arrange" :batchHistory="batchHistory"
        v-model:snapEnabled="snap" v-model:showEdges="showEdges" @error="emit('notice', $event)" />
    </canvasSurface>
    <div class="controls history">
      <button aria-label="撤销" title="撤销" :disabled="!canUndo || active" @click="canvas.run('undo')"><icon-arrow-back-up /></button>
      <button aria-label="重做" title="重做" :disabled="!canRedo || active" @click="canvas.run('redo')"><icon-arrow-forward-up /></button>
    </div>
    <nav class="controls tools" aria-label="添加节点">
      <button v-for="kind in kinds" :key="kind" @click="add(kind)" :title="toolName(kind)">
        <component :is="icons[kind]" />{{ toolName(kind) }}
      </button>
    </nav>
    <div v-if="menu" class="controls menu" aria-label="添加节点" :style="{ left: menu.left + 'px', top: menu.top + 'px' }">
      <button v-for="kind in kinds" :key="kind" @click="add(kind, menu?.point)">
        <component :is="icons[kind]" />{{ toolName(kind) }}
      </button>
    </div>
    <input ref="picker" hidden type="file" multiple :accept="accepted" @change="importPicked">
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, onScopeDispose, ref, shallowRef, watch } from "vue";
import { useCanvasHost } from "@coda/canvas/host";
import canvasSurface from "@coda/canvas/surface";
import { useHistory } from "@coda/canvas/history";
import { canvasAction } from "@coda/canvas/shortcuts";
import { useVueFlow, type Connection, type Edge, type GraphEdge, type XYPosition } from "@vue-flow/core";
import { IconMusicBolt, IconCameraAi, IconPhoto, IconPhotoAi, IconVolume, IconFileText, IconArrowBackUp,
  IconArrowForwardUp, IconMovie } from "@tabler/icons-vue";
import canvasControls from "@coda/canvas/canvasControls";
import canvasEmpty from "@coda/canvas/canvasEmpty";
import boardNode from "./boardNode.vue";
import { nodeColorIndex } from "@coda/tokens";
import type { WebMediaClient } from "./canvasHost";
import { accepts, isGenerator, sourceBlob, saveBoard, type Board, type BoardKey, type Card, type Graph, type NodeKind } from "./board";
import { referenceFormats, referenceError, referenceKind } from "./references";
import type { Account, Model, Parameters, Task } from "./types";
import type { arrangeCanvas } from "@coda/canvas/arrangeCanvas";

const props = defineProps<{ initial: Board; boardKey: BoardKey; media?: WebMediaClient; account: Account | null; models: Model[]; loading: boolean; recovered: boolean }>();
const emit = defineEmits<{ login: []; notice: [cause: unknown]; saved: [key: BoardKey, revision: number] }>();
const flow = useVueFlow({ id: crypto.randomUUID() });
const generators = ["picture", "music", "video"] as const;
const kinds = ["text", "image", ...generators] as const;
const names = { text: "文本", image: "参考图", audio: "参考音频", clip: "参考视频", picture: "图片生成", music: "音乐生成", video: "视频生成" };
const icons = { text: IconFileText, image: IconPhoto, audio: IconVolume, clip: IconMovie, picture: IconPhotoAi, music: IconMusicBolt, video: IconCameraAi };
const emptyActions = generators.map(type => ({ type, label: names[type], icon: icons[type] }));
const tools = ref<InstanceType<typeof canvasControls>>();
const showEdges = ref(true);
const single = computed(() => !flow.userSelectionActive.value && flow.getSelectedNodes.value.length === 1);
const outgoing = computed(() => new Set(flow.edges.value.map(edge => edge.source)));
const edgeOptions = {
  type: "simplebezier",
  class: ({ sourceNode, targetNode }: GraphEdge) => {
    const index = nodeColorIndex(sourceNode.data.serial, (sourceNode as { colorIndex?: number }).colorIndex);
    return "edgeColor" + index + (sourceNode.selected || targetNode.selected ? " edgeNodeActive" : "");
  },
};
const accepted = Object.values(referenceFormats).flat().join(",");
const toolName = (kind: NodeKind) => kind === "image" ? "参考素材" : names[kind];
const initialized = ref(false);
const snap = ref(false);
const menu = ref<{ left: number; top: number; point: XYPosition }>();
const picker = ref<HTMLInputElement>();
const distant = computed(() => flow.viewport.value.zoom < 0.4);
const active = computed(() => flow.nodes.value.some(node => node.data.task?.state === "running"));
const controller = new AbortController();
const { signal } = controller;
const key = props.boardKey;
const media = props.media;
let nextSerial = props.initial.nextSerial;
let revision = props.initial.revision;
let selectedPoint: XYPosition | undefined;
let focusAfterMeasure: string | undefined;

function afterMeasure() {
  const node = focusAfterMeasure && flow.findNode(focusAfterMeasure);
  if (!node) return;
  focusAfterMeasure = undefined;
  const zoom = Math.max(0.65, Math.min(1, flow.viewport.value.zoom));
  void flow.setCenter(node.position.x + node.dimensions.width / 2, node.position.y + node.dimensions.height / 2, { zoom });
}

const generationForm = shallowRef<typeof import("./generationForm.vue")["default"]>();
const formFailed = ref(false);
const measuring = ref(false);
const needsForm = computed(() => flow.getSelectedNodes.value.some(node => isGenerator(node.data.kind)));
let loadingForm: Promise<void> | undefined;
function loadForm() {
  if (generationForm.value || loadingForm) return;
  formFailed.value = false;
  loadingForm = import("./generationForm.vue").then(module => {
    generationForm.value = module.default;
  }).catch(cause => {
    formFailed.value = true;
    if (!signal.aborted) emit("notice", cause);
  }).finally(() => { loadingForm = undefined; });
}
watch(needsForm, needed => { if (needed) loadForm(); });

const arrange: typeof arrangeCanvas = async (store, layoutSignal) => {
  const { arrangeCanvas } = await import("@coda/canvas/arrangeCanvas");
  layoutSignal?.throwIfAborted();
  measuring.value = true;
  try {
    return await arrangeCanvas(store, layoutSignal);
  } finally {
    measuring.value = false;
  }
};

async function batchHistory(action: () => Promise<void>) {
  await action();
  if (!signal.aborted) commit();
}

function graph(): Graph {
  return {
    nodes: flow.nodes.value.map(node => {
      const style = typeof node.style === "object" ? node.style : undefined;
      return {
        id: node.id, position: { ...node.position }, type: "card", data: node.data as Card,
        label: typeof node.label === "string" ? node.label : undefined,
        colorIndex: (node as { colorIndex?: number }).colorIndex,
        style: { width: style?.width, height: style?.height },
      };
    }),
    edges: flow.edges.value.map(({ id, source, target }) => ({ id, source, target })),
  };
}

let timer: number | undefined;
let dirty = false;
let writes = 0;
let saving = Promise.resolve();
function schedule() {
  if (!initialized.value || signal.aborted) return;
  dirty = true;
  window.clearTimeout(timer);
  timer = window.setTimeout(() => void flush().catch(cause => emit("notice", cause)), 250);
}

function snapshot(): Board {
  return { ...graph(), nextSerial, revision, viewport: { ...flow.viewport.value } };
}

function flush() {
  window.clearTimeout(timer);
  if (!dirty) return saving;
  dirty = false;
  writes++;
  const state = snapshot();
  saving = saving.catch(() => {}).then(async () => {
    await saveBoard(key, { ...state, revision });
    revision++;
    emit("saved", key, revision);
  }).catch(cause => {
    dirty = true;
    throw cause;
  }).finally(() => { writes--; });
  return saving;
}
const canvas = useCanvasHost({
  flow,
  prepareEdge,
  changed: commit,
  flush,
  savePending: () => { void flush().catch(cause => emit("notice", cause)); },
  history: direction => restore(direction === "undo" ? -1 : 1),
  arrange: () => { void tools.value?.arrangeNodes(); },
  fit,
});
defineExpose({ flush: canvas.flush, snapshot, hasNodes: () => flow.nodes.value.length > 0 });

const history = useHistory<Graph>();
const { canUndo, canRedo } = history;
function commit() {
  history.commit(graph());
  schedule();
}

function apply(snapshot: Graph) {
  flow.setNodes(snapshot.nodes.map(node => ({ ...node, position: { ...node.position } })));
  flow.setEdges(snapshot.edges.map(edge => ({ ...edge })));
}

function restore(delta: -1 | 1) {
  const snapshot = history.peek(delta);
  if (!snapshot || active.value) return;
  apply(snapshot);
  history.accept(delta, snapshot);
  schedule();
}

async function ready() {
  if (initialized.value) return;
  apply(props.initial);
  await nextTick();
  history.commit(graph());
  initialized.value = true;
  if (props.recovered) schedule();
  for (const node of flow.nodes.value) {
    if (node.data.task?.state === "running") void track(node.data, "resume");
  }
}

function openAt(event: MouseEvent) {
  if (!(event.target as Element).classList.contains("vue-flow__pane")) return;
  event.preventDefault();
  const { clientX: x, clientY: y } = event;
  menu.value = {
    left: Math.min(x, innerWidth - 154), top: Math.min(y, innerHeight - 192),
    point: flow.project({ x, y }),
  };
}

function fit() {
  if (flow.nodes.value.length) void flow.fitView({ padding: 0.24, maxZoom: 1 });
  else void flow.setViewport({ x: 0, y: 0, zoom: 1 });
}

function add(kind: NodeKind, point?: XYPosition, file?: File, params?: Parameters) {
  menu.value = undefined;
  if (!initialized.value) return;
  if (kind === "image" && !file) {
    selectedPoint = point;
    return picker.value?.click();
  }
  const center = flow.project({ x: innerWidth / 2, y: innerHeight / 2 });
  const width = kind === "music" ? Math.min(450, innerWidth * 0.88) : 280;
  const position = point ?? { x: center.x - width / 2, y: center.y - 132 };
  const existing = flow.nodes.value;
  let neighbor;
  while ((neighbor = existing.find(node =>
    position.x < node.position.x + (node.dimensions.width || (node.data.kind === "music" ? 450 : 280)) + 24 &&
    position.x + width + 24 > node.position.x &&
    position.y < node.position.y + (node.dimensions.height || 228) + 24 &&
    position.y + 252 > node.position.y))) {
    position.x = neighbor.position.x + (neighbor.dimensions.width || (neighbor.data.kind === "music" ? 450 : 280)) + 48;
  }
  const data: Card = { kind, serial: nextSerial++, file, params: params ?? { modelId: "", prompt: "" }, outputs: [] };
  const id = crypto.randomUUID();
  flow.addNodes({ id, type: "card", data, position });
  const created = flow.findNode(id);
  if (created) flow.addSelectedNodes([created]);
  commit();
  const zoom = flow.viewport.value.zoom;
  if (zoom < 0.4 || position.x + width > center.x + innerWidth / (2 * zoom) || position.y + 228 > center.y + innerHeight / (2 * zoom)) {
    focusAfterMeasure = id;
  }
}

function duplicate(id: string) {
  const card = flow.findNode<Card>(id)?.data;
  if (card) add(card.kind, undefined, card.file ?? card.image, { ...card.params });
}

function importFiles(files: File[], point?: XYPosition) {
  for (const file of files) {
    const error = referenceError([file]);
    if (error) {
      emit("notice", error);
      continue;
    }
    const type = referenceKind(file.type);
    const kind = type === "audio" ? "audio" : type === "video" ? "clip" : "image";
    add(kind, point && { ...point }, file);
  }
}
function importPicked() {
  if (!picker.value?.files) return;
  importFiles([...picker.value.files], selectedPoint);
  picker.value.value = "";
}
function drop(event: DragEvent) {
  importFiles(Array.from(event.dataTransfer?.files ?? []), flow.project({ x: event.clientX, y: event.clientY }));
}

function remove(id?: string) {
  const nodes = id ? [id] : flow.getSelectedNodes.value.map(node => node.id);
  const edges = id ? [] : flow.getSelectedEdges.value;
  if (nodes.some(key => flow.findNode(key)?.data.task?.state === "running")) return;
  if (!nodes.length && !edges.length) return;
  flow.removeEdges(edges);
  flow.removeNodes(nodes);
  commit();
}

function disconnect({ edge }: { edge: Edge }) {
  canvas.disconnect(edge.id);
}

function valid(connection: Connection) {
  const { source, target } = connection;
  const from = flow.findNode<Card>(source)?.data;
  const to = flow.findNode<Card>(target)?.data.kind;
  if (!from || source === target || !to || !isGenerator(to)) return false;
  if (from.kind === "text") return true;
  const blob = sourceBlob(from);
  return !!blob && accepts[to].includes(blob.type.split("/")[0]!);
}

function prepareEdge(connection: Connection) {
  if (!valid(connection)) return;
  if (flow.edges.value.some(edge => edge.source === connection.source && edge.target === connection.target)) return;
  return { ...connection, id: crypto.randomUUID() };
}

const inputs = computed(() => {
  const result = new Map<string, Card[]>();
  for (const edge of flow.edges.value) {
    const card = flow.findNode<Card>(edge.source)?.data;
    if (!card) continue;
    const list = result.get(edge.target) ?? [];
    list.push(card);
    result.set(edge.target, list);
  }
  return result;
});
function sources(id: string) {
  return inputs.value.get(id) ?? [];
}

function removeReference(id: string, serial: number) {
  const edge = flow.edges.value.find(item => item.target === id && flow.findNode(item.source)?.data.serial === serial);
  if (edge) canvas.disconnect(edge.id);
}

function reorder(id: string, order: number[]) {
  const edges = flow.edges.value.filter(edge => edge.target === id);
  const bySerial = new Map(edges.map(edge => [flow.findNode(edge.source)?.data.serial, edge]));
  if (order.length !== edges.length || new Set(order).size !== edges.length || order.some(serial => !bySerial.has(serial))) return;
  let index = 0;
  flow.setEdges(flow.edges.value.map(edge => edge.target === id ? bySerial.get(order[index++])! : edge));
  commit();
}

function update(card: Card, task: Task) {
  if (task.state === "done" || task.state === "failed") card.pending = undefined;
  card.task = task;
  schedule();
}

function generate(id: string, params: Parameters) {
  const card = flow.findNode<Card>(id)?.data;
  if (!media || !card || !isGenerator(card.kind) || card.task?.state === "running") return;
  const references = sources(id).filter(item => item.kind !== "text").map(sourceBlob);
  if (references.some(file => !file)) return emit("notice", "请检查已连接的参考素材");
  const error = referenceError(references, card.kind);
  if (error) return emit("notice", error);
  card.params.modelId = params.modelId;
  card.pending = { requestId: crypto.randomUUID(), params: { ...params }, files: references };
  void track(card, "submit");
}

async function track(card: Card, action: "submit" | "recover" | "resume") {
  if (!media || signal.aborted || !isGenerator(card.kind)) return;
  if (action !== "resume" && card.task?.state === "running") return;
  const pending = action === "submit" ? card.pending : undefined;
  const requestId = pending?.requestId ?? card.task?.requestId;
  if (!requestId || (action === "submit" && !pending)) return;
  const modelId = pending?.params.modelId ?? card.task?.modelId;
  update(card, { requestId, modelId, state: "running" });
  let waitingForSave = !!pending;
  try {
    if (pending) await canvas.flush();
    waitingForSave = false;
    const { task, outputs } = pending
      ? await media.submit({ requestId }, { params: pending.params, files: pending.files, kind: card.kind }, signal)
      : await media.resume({ requestId, modelId, recover: action === "recover" }, signal);
    if (signal.aborted || card.task?.requestId !== requestId) return;
    if (outputs.length) {
      card.outputIndex = card.outputs.length;
      card.outputs.push(...outputs);
    }
    update(card, { ...task, modelId });
  } catch (cause) {
    if (signal.aborted || card.task?.requestId !== requestId) return;
    update(card, { requestId, modelId, state: waitingForSave ? "failed" : "unknown", message: (cause as Error).message });
  }
}

function shortcuts(event: KeyboardEvent) {
  if (event.isComposing || document.querySelector("dialog[open], [popover]:popover-open")) return;
  if (event.key === "Escape") {
    menu.value = undefined;
    flow.removeSelectedElements();
  }
  if (event.defaultPrevented && event.key.startsWith("Arrow") &&
      (event.target as HTMLElement).matches(".vue-flow__node, .vue-flow__nodesselection-rect")) {
    void nextTick(() => { if (!signal.aborted) commit(); });
    return;
  }
  if ((event.target as HTMLElement).closest("textarea,input,select,[contenteditable=true]")) return;
  const action = event.key === "Delete" ? "delete" : canvasAction(event);
  if (action === "delete") remove();
  else if (!action || !canvas.run(action)) return;
  event.preventDefault();
}

function beforeLeave(event: BeforeUnloadEvent) {
  if (!dirty && writes === 0) return;
  void flush().catch(cause => emit("notice", cause));
  event.preventDefault();
  event.returnValue = true;
}

onMounted(() => {
  window.addEventListener("keydown", shortcuts);
  window.addEventListener("beforeunload", beforeLeave);
});
onScopeDispose(() => {
  controller.abort();
  window.clearTimeout(timer);
  window.removeEventListener("keydown", shortcuts);
  window.removeEventListener("beforeunload", beforeLeave);
});
</script>
