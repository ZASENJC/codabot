<template>
  <el-dialog
    v-model="visible"
    :title="actionLabels[action]"
    :width="action === 'trim' ? '520px' : '300px'"
    alignCenter
    appendToBody
    destroyOnClose
    :closeOnClickModal="!processing"
    :closeOnPressEscape="!processing"
    :showClose="!processing"
    @closed="clearPreview">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="info"><icon-movie /></span>
      <span :id="titleId" :class="titleClass">{{ actionLabels[action] }}</span>
    </template>
    <div class="videoActionPanel nodrag nopan nowheel" @pointerdown.stop @mousedown.stop @dblclick.stop @keydown.stop>
      <template v-if="action === 'trim'">
        <video ref="preview" class="clipPreview" :src="src" controls playsinline preload="metadata" aria-label="截取片段预览" @loadedmetadata="readDuration" @timeupdate="readTime" @play="playSelection" @error="duration = 0" />
        <div class="clipTimeline" :class="{ unavailable: processing || !duration }">
          <div class="timelineHeader">
            <span>拖动左右边界，选择保留的片段</span>
            <span class="sourceDuration">原视频 {{ formatTime(duration) }}</span>
          </div>
          <div class="timelineBody">
            <div ref="track" class="frameTrack" @pointerdown="seekTrack">
              <div class="filmstrip" aria-hidden="true">
                <div v-for="index in frameCount" :key="index" class="frameCell">
                  <img v-if="frames[index - 1]" :src="frames[index - 1]" alt="" draggable="false" />
                </div>
              </div>
              <div class="discardedArea" :style="{ left: 0, width: `${startPercent}%` }" />
              <div class="discardedArea" :style="{ left: `${endPercent}%`, right: 0 }" />
              <div class="selectedArea" :style="{ left: `${startPercent}%`, width: `${Math.max(0, endPercent - startPercent)}%` }" />
              <div v-if="duration" class="playhead" :style="{ left: `${Math.min(100, currentTime / duration * 100)}%` }" aria-hidden="true" />
              <button
                v-for="edge in (['start', 'end'] as const)"
                :key="edge"
                type="button"
                class="trimHandle"
                :class="{ startHandle: edge === 'start', endHandle: edge === 'end', dragging: dragging === edge }"
                :style="{ left: `${edge === 'start' ? startPercent : endPercent}%` }"
                role="slider"
                :aria-label="edge === 'start' ? '片段开始边界' : '片段结束边界'"
                aria-orientation="horizontal"
                :aria-valuemin="edge === 'start' ? 0 : start + minimumLength"
                :aria-valuemax="edge === 'start' ? Math.max(0, end - minimumLength) : clipLimit"
                :aria-valuenow="edge === 'start' ? start : end"
                :aria-valuetext="Number.isFinite(edge === 'start' ? start : end) ? `${(edge === 'start' ? start : end).toFixed(2)} 秒` : '未设置'"
                :disabled="processing || disabled || !duration"
                @pointerdown.stop.prevent="beginDrag($event, edge)"
                @pointermove.stop.prevent="moveDrag"
                @pointerup="endDrag"
                @pointercancel="endDrag"
                @lostpointercapture="endDrag"
                @keydown="changeBoundary($event, edge)">
                <span aria-hidden="true" />
              </button>
            </div>
            <div class="timeRuler" aria-hidden="true"><span v-for="index in 5" :key="index">{{ formatTime(duration * (index - 1) / 4) }}</span></div>
          </div>
        </div>
        <div class="clipTimes">
          <label><span>开始时间</span><input v-model.number="start" class="timeInput" type="number" min="0" :max="clipLimit" step="0.01" :disabled="processing || !duration" aria-label="片段开始时间" @input="seekPreview(($event.target as HTMLInputElement).valueAsNumber)" /><span>秒</span></label>
          <label><span>结束时间</span><input v-model.number="end" class="timeInput" type="number" min="0" :max="clipLimit" step="0.01" :disabled="processing || !duration" aria-label="片段结束时间" @input="seekPreview(($event.target as HTMLInputElement).valueAsNumber)" /><span>秒</span></label>
          <span class="selectionDuration">时长 {{ validRange ? (end - start).toFixed(2) : '—' }} 秒</span>
        </div>
        <p v-if="!validRange" class="actionHint">请选择有效的起止时间。</p>
      </template>
      <div v-if="processing" class="processingStatus" role="status" aria-live="polite">
        <el-progress :percentage="100" :indeterminate="true" :showText="false" />
        <span>{{ cancelling ? '正在取消并清理文件…' : '正在处理视频…' }}</span>
      </div>
    </div>
    <template #footer>
      <el-button :disabled="cancelling" @click="processing ? cancel() : visible = false">{{ processing ? '取消处理' : '取消' }}</el-button>
      <el-button type="primary" :loading="processing" :disabled="disabled || !file || (action === 'trim' && !validRange)" @click="run">{{ actionLabels[action] }}</el-button>
    </template>
  </el-dialog>
</template>

<script setup lang="ts">
import { computed, inject, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { useNode, useVueFlow, type Node } from "@vue-flow/core";
import { ElButton, ElDialog, ElMessage, ElProgress } from "element-plus";
import { IconMovie } from "@tabler/icons-vue";
import { useNodeFiles, useNodeFfmpeg, useNodeEvent, type WorkspaceFiles, type NodeMediaValue } from "@coda/nodes-scaffold/runtime";
import { showNodeError } from "@coda/node-shared/showNodeError";
import { processVideo } from "../videoProcessing";

const props = defineProps<{ file?: NodeMediaValue; src: string; disabled?: boolean }>();
const { node } = useNode();
const { addNodes, addEdges, removeNodes, findNode, getNodes, nodeTypes, removeSelectedElements, addSelectedNodes, nodesSelectionActive, fitView, setCenter } = useVueFlow();
const files = useNodeFiles();
const loadFfmpeg = useNodeFfmpeg();
const nodeEvent = useNodeEvent();
const getCanvas = inject<(() => { id: string } | undefined) | undefined>("canvas", undefined);
const batchHistory = inject<(action: () => Promise<void>) => Promise<void>>("batchCanvasHistory", action => action());
const actionLabels = { extractAudio: "提取音轨", separate: "分离音视频", trim: "截取片段" };
const action = ref<keyof typeof actionLabels>("trim");
const visible = ref(false);
const processing = ref(false);
const creatingAnalysis = ref(false);
const cancelling = ref(false);
const preview = ref<HTMLVideoElement>();
const duration = ref(0);
const start = ref(0);
const end = ref(0);
const track = ref<HTMLDivElement>();
const currentTime = ref(0);
const frames = ref<string[]>([]);
const frameCount = 10;
const dragging = ref<"start" | "end">();
const clipLimit = computed(() => duration.value < 0.01 ? duration.value : Math.floor(duration.value * 100) / 100);
const minimumLength = computed(() => Math.min(0.01, clipLimit.value));
const startPercent = computed(() => duration.value && Number.isFinite(start.value) ? Math.min(100, Math.max(0, start.value / duration.value * 100)) : 0);
const endPercent = computed(() => duration.value && Number.isFinite(end.value) ? Math.min(100, Math.max(0, end.value / duration.value * 100)) : 100);
const validRange = computed(() => Number.isFinite(start.value) && Number.isFinite(end.value) && start.value >= 0 && end.value > start.value && end.value <= duration.value);
let controller: AbortController | undefined;
let job: Promise<void> | undefined;
let thumbnailVideo: HTMLVideoElement | undefined;
let thumbnailTimer: number | undefined;
let drag: { pointerId: number; target: HTMLElement; x: number; time: number; width: number } | undefined;

function cancel() {
  if (!controller) return;
  cancelling.value = true;
  controller.abort();
}

function reset() {
  cancel();
  clearPreview();
  visible.value = false;
  duration.value = 0;
}

watch(() => props.file?.url, reset, { flush: "sync" });
watch(() => props.src, reset, { flush: "sync" });
watch(() => props.disabled, disabled => { if (disabled) reset(); }, { flush: "sync" });
watch(() => getCanvas?.()?.id, reset, { flush: "sync" });
watch(visible, value => { if (!value) clearPreview(); });
onBeforeUnmount(() => { cancel(); clearPreview(); });
nodeEvent.on("save", reason => {
  if (reason === "reload" && processing.value) throw new Error("视频处理中，请完成或取消后再刷新节点");
});
nodeEvent.on("delete", async () => { cancel(); await job; });

function open(value: keyof typeof actionLabels) {
  if (processing.value || creatingAnalysis.value || props.disabled || !props.file) return;
  action.value = value;
  duration.value = start.value = end.value = 0;
  currentTime.value = 0;
  frames.value = [];
  visible.value = true;
  if (value !== "trim") run();
}

async function createFrameAnalysis() {
  if (processing.value || creatingAnalysis.value || props.disabled || !props.file) return;
  const type = "remote-frameAnalysisNode";
  const canvasId = getCanvas?.()?.id;
  const source = props.file.url;
  const nodeId = crypto.randomUUID();
  creatingAnalysis.value = true;
  try {
    if (!nodeTypes?.value?.[type]) throw new Error("请先启用逐帧拉片节点插件");
    if (findNode(node.id) !== node) throw new Error("原视频节点已变化，请重新操作");
    const width = Math.max(240, node.dimensions.width || 320);
    const x = node.computedPosition.x + (node.dimensions.width || 320) + 80;
    let y = node.computedPosition.y;
    for (const other of [...getNodes.value].sort((left, right) => left.computedPosition.y - right.computedPosition.y)) {
      const position = other.computedPosition;
      if (position.x < x + width && position.x + (other.dimensions.width || 320) > x
        && position.y < y + 320 && position.y + (other.dimensions.height || 300) > y) {
        y = position.y + (other.dimensions.height || 300) + 40;
      }
    }
    await batchHistory(async () => {
      try {
        // 组内视频使用绝对坐标，新拉片节点直接放到工作台，不继承父组的相对位置。
        addNodes({ id: nodeId, type, position: { x, y }, data: { label: `${node.data.label || "视频"} · 逐帧拉片` } });
        await nextTick();
        if (getCanvas?.()?.id !== canvasId || findNode(node.id) !== node || props.file?.url !== source
          || !nodeTypes?.value?.[type] || !findNode(nodeId)) throw new Error("工作台或视频已变化，请重新操作");
        addEdges({ id: crypto.randomUUID(), source: node.id, sourceHandle: "video", target: nodeId, targetHandle: "in" });
      } catch (error) {
        removeNodes(nodeId, true, false);
        throw error;
      }
    });
    const created = findNode(nodeId);
    if (!created || getCanvas?.()?.id !== canvasId) return;
    removeSelectedElements();
    addSelectedNodes([created]);
    nodesSelectionActive.value = false;
    await nextTick();
    if (findNode(nodeId) !== created || getCanvas?.()?.id !== canvasId) return;
    if (!await fitView({ nodes: [nodeId], padding: 0.4, maxZoom: 1, duration: 200 })) {
      await setCenter(x + width / 2, y + 160, { zoom: 1, duration: 200 });
    }
  } catch (error) {
    showNodeError(error, "创建逐帧拉片节点失败");
  } finally {
    creatingAnalysis.value = false;
  }
}

defineExpose({ open, processing, createFrameAnalysis, creatingAnalysis });

function readDuration(event: Event) {
  const value = (event.currentTarget as HTMLVideoElement).duration;
  duration.value = Number.isFinite(value) && value > 0 ? value : 0;
  end.value = clipLimit.value;
  if (duration.value) loadThumbnails();
}

function formatTime(value: number) {
  const centiseconds = Math.max(0, Math.floor(value * 100));
  return `${String(Math.floor(centiseconds / 6000)).padStart(2, "0")}:${(centiseconds % 6000 / 100).toFixed(2).padStart(5, "0")}`;
}

function stopThumbnails() {
  clearTimeout(thumbnailTimer);
  if (!thumbnailVideo) return;
  thumbnailVideo.onloadeddata = thumbnailVideo.onseeked = thumbnailVideo.onerror = null;
  thumbnailVideo.removeAttribute("src");
  thumbnailVideo.load();
  thumbnailVideo = undefined;
}

function loadThumbnails() {
  stopThumbnails();
  frames.value = [];
  const source = thumbnailVideo = document.createElement("video");
  const canvas = document.createElement("canvas");
  canvas.width = 160;
  canvas.height = 96;
  const context = canvas.getContext("2d");
  if (!context) return void stopThumbnails();
  // ACT: 只采样 10 张小图，缩略图数量与内存不随视频时长增长，不生成逐帧缓存。
  const seekFrame = () => {
    clearTimeout(thumbnailTimer);
    thumbnailTimer = window.setTimeout(stopThumbnails, 15000);
    const time = Math.min(duration.value * (frames.value.length + 0.5) / frameCount, Math.max(0, duration.value - 0.001));
    if (source.readyState >= 2 && Math.abs(source.currentTime - time) < 0.000001) captureFrame();
    else source.currentTime = time;
  };
  const captureFrame = () => {
    try {
      const scale = Math.max(canvas.width / source.videoWidth, canvas.height / source.videoHeight);
      context.drawImage(source, (canvas.width - source.videoWidth * scale) / 2, (canvas.height - source.videoHeight * scale) / 2, source.videoWidth * scale, source.videoHeight * scale);
      frames.value.push(canvas.toDataURL("image/jpeg", 0.75));
      if (frames.value.length === frameCount) stopThumbnails();
      else seekFrame();
    } catch { stopThumbnails(); }
  };
  source.onloadeddata = seekFrame;
  source.onseeked = captureFrame;
  source.onerror = stopThumbnails;
  source.muted = true;
  source.preload = "auto";
  source.src = props.src;
  thumbnailTimer = window.setTimeout(stopThumbnails, 15000);
  source.load();
}

function clearPreview() {
  preview.value?.pause();
  stopThumbnails();
  endDrag();
}

function seekPreview(value: number) {
  if (!preview.value || !duration.value || !Number.isFinite(value)) return;
  preview.value.pause();
  preview.value.currentTime = Math.min(Math.max(0, duration.value - 0.001), Math.max(0, value));
  currentTime.value = preview.value.currentTime;
}

function readTime() {
  if (!preview.value) return;
  currentTime.value = preview.value.currentTime;
  if (!preview.value.paused && validRange.value && currentTime.value >= end.value) preview.value.pause();
}

function playSelection() {
  if (preview.value && validRange.value && (preview.value.currentTime < start.value || preview.value.currentTime >= end.value)) preview.value.currentTime = start.value;
}

function setBoundary(edge: "start" | "end", value: number) {
  if (processing.value || props.disabled || !duration.value || !Number.isFinite(value) || !Number.isFinite(start.value) || !Number.isFinite(end.value)) return;
  const rounded = Math.round(value * 100) / 100;
  if (edge === "start") start.value = Math.max(0, Math.min(end.value - minimumLength.value, rounded));
  else end.value = Math.min(clipLimit.value, Math.max(start.value + minimumLength.value, rounded));
  if (duration.value >= 0.01 && edge === "start") start.value = Number(start.value.toFixed(2));
  if (duration.value >= 0.01 && edge === "end") end.value = Number(end.value.toFixed(2));
  seekPreview(edge === "start" ? start.value : end.value);
}

function beginDrag(event: PointerEvent, edge: "start" | "end") {
  const width = track.value?.getBoundingClientRect().width;
  if (event.button !== 0 || drag || !width || processing.value || props.disabled || !duration.value) return;
  const target = event.currentTarget as HTMLElement;
  drag = { pointerId: event.pointerId, target, x: event.clientX, time: edge === "start" ? start.value : end.value, width };
  dragging.value = edge;
  target.setPointerCapture(event.pointerId);
  seekPreview(drag.time);
}

function moveDrag(event: PointerEvent) {
  if (!drag || !dragging.value || event.pointerId !== drag.pointerId) return;
  setBoundary(dragging.value, drag.time + (event.clientX - drag.x) / drag.width * duration.value);
}

function endDrag(event?: PointerEvent) {
  if (!drag || (event && event.pointerId !== drag.pointerId)) return;
  const previous = drag;
  drag = undefined;
  dragging.value = undefined;
  if (previous.target.hasPointerCapture(previous.pointerId)) previous.target.releasePointerCapture(previous.pointerId);
}

function changeBoundary(event: KeyboardEvent, edge: "start" | "end") {
  const step = event.shiftKey ? 1 : 0.1;
  const time = edge === "start" ? start.value : end.value;
  const values: Record<string, number> = { ArrowLeft: time - step, ArrowDown: time - step, ArrowRight: time + step, ArrowUp: time + step, Home: 0, End: clipLimit.value };
  if (!(event.key in values)) return;
  event.preventDefault();
  setBoundary(edge, values[event.key]!);
}

function seekTrack(event: PointerEvent) {
  if (event.button !== 0 || processing.value || props.disabled || !duration.value || !track.value) return;
  const rect = track.value.getBoundingClientRect();
  if (rect.width) seekPreview(Math.max(start.value, Math.min(end.value, (event.clientX - rect.left) / rect.width * duration.value)));
}

function run() {
  if (processing.value || props.disabled || !props.file || (action.value === "trim" && !validRange.value)) return;
  job = process();
}

async function process() {
  const operation = action.value;
  const requiredTypes = operation === "extractAudio" ? ["remote-audioNode"] : operation === "trim" ? ["remote-videoNode"] : ["remote-videoNode", "remote-audioNode"];
  if (requiredTypes.some(type => !nodeTypes?.value?.[type])) return void ElMessage.error("请先启用所需的视频或音频节点插件");
  const source = props.file!.url;
  const clipStart = start.value;
  const clipEnd = end.value;
  const current = controller = new AbortController();
  processing.value = true;
  cancelling.value = false;
  preview.value?.pause();
  const outputs = requiredTypes.map(type => {
    const id = crypto.randomUUID();
    const audio = type === "remote-audioNode";
    return { id, type, audio, base: `assets/${id}/${audio ? "audio" : "video"}` };
  });
  const createdDirectories: string[] = [];
  let workspace: WorkspaceFiles | undefined;
  let committed = false;
  try {
    workspace = files.getWorkspaceFiles();
    const ffmpeg = await loadFfmpeg(current.signal);
    current.signal.throwIfAborted();
    await workspace.mkdir("assets").catch(error => { if (error?.response?.data?.data?.code !== "EEXIST") throw error; });
    for (const output of outputs) {
      current.signal.throwIfAborted();
      const directory = `assets/${output.id}`;
      await workspace.mkdir(directory);
      createdDirectories.push(directory);
    }
    current.signal.throwIfAborted();
    const media = await processVideo(ffmpeg, source, {
      action: operation,
      audioBase: outputs.find(output => output.audio)?.base,
      videoBase: outputs.find(output => !output.audio)?.base,
      start: clipStart,
      end: clipEnd,
    }, current.signal);
    current.signal.throwIfAborted();
    const width = Math.max(320, media.width && media.height ? 240 * media.width / media.height + 18 : 320);
    const x = node.computedPosition.x + node.dimensions.width + 80;
    const height = outputs.length * 320;
    let y = node.computedPosition.y;
    for (const other of [...getNodes.value].sort((left, right) => left.computedPosition.y - right.computedPosition.y)) {
      const position = other.computedPosition;
      if (position.x < x + width && position.x + other.dimensions.width > x && position.y < y + height && position.y + other.dimensions.height > y) y = position.y + other.dimensions.height + 40;
    }
    const nodes: Node[] = outputs.map((output, index) => ({
      id: output.id,
      type: output.type,
      position: { x, y: y + index * 320 },
      data: {
        label: `${node.data.label || "视频"} · ${output.audio ? "音轨" : operation === "separate" ? "静音视频" : `${clipStart.toFixed(2)}–${clipEnd.toFixed(2)} 秒`}`,
        outputs: { [output.audio ? "audio" : "video"]: { dataType: output.audio ? "AUDIO" : "VIDEO", value: { url: (output.audio ? media.audio : media.video)!.path, mimeType: (output.audio ? media.audio : media.video)!.mimeType } } },
      },
    }));
    await batchHistory(async () => {
      current.signal.throwIfAborted();
      if (findNode(node.id) !== node || requiredTypes.some(type => !nodeTypes?.value?.[type])) throw new Error("工作台节点已变化，请重新处理");
      addNodes(nodes);
      committed = true;
    });
    visible.value = false;
    ElMessage.success(`${actionLabels[operation]}完成，已生成 ${nodes.length} 个节点`);
  } catch (error) {
    if (!current.signal.aborted) showNodeError(error, `${actionLabels[operation]}失败`);
  } finally {
    if (!committed && workspace) {
      const results = await Promise.allSettled(createdDirectories.map(path => workspace!.remove(path, true)));
      if (results.some(result => result.status === "rejected" && result.reason?.response?.data?.data?.code !== "ENOENT")) ElMessage.error("部分临时媒体文件清理失败");
    }
    if (current.signal.aborted) visible.value = false;
    processing.value = cancelling.value = false;
    controller = undefined;
  }
}
</script>

<style scoped lang="scss">
.videoActionPanel {
  .clipPreview { display: block; width: 100%; height: min(30vh, 300px); background: var(--uiOnNodeSolid); border-radius: var(--uiRadiusMd); object-fit: contain; }
  .clipTimeline {
    margin-top: var(--uiSpace20);
    padding: var(--uiSpace16) 18px var(--uiSpace12);
    border: 0;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
    &.unavailable { opacity: 0.55; }
    .timelineHeader {
      display: flex;
      justify-content: space-between;
      flex-wrap: wrap;
      gap: var(--uiSpace8);
      margin-bottom: var(--uiSpace16);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontLabel);
      .sourceDuration { color: var(--uiTextSecondary); font-variant-numeric: tabular-nums; }
    }
    .timelineBody {
      margin: 0 var(--uiSpace16);
      .frameTrack {
        position: relative;
        height: 64px;
        cursor: crosshair;
        touch-action: none;
        user-select: none;
        .filmstrip {
          display: flex;
          height: 100%;
          overflow: hidden;
          border-radius: var(--uiRadiusSm);
          background: var(--uiFillStrong);
          .frameCell {
            flex: 1;
            min-width: 0;
            border-right: 1px solid color-mix(in oklch, var(--uiBgFixedWhite) 12%, transparent);
            background: linear-gradient(135deg, transparent, color-mix(in oklch, var(--uiOnNodeSolid) 12%, transparent));
            img { display: block; width: 100%; height: 100%; object-fit: cover; }
          }
        }
        .discardedArea { position: absolute; top: 0; bottom: 0; background: var(--uiScrimStrong); pointer-events: none; }
        .selectedArea { position: absolute; top: 0; bottom: 0; box-sizing: border-box; border-block: 3px solid var(--uiBrand); background: color-mix(in oklch, var(--uiBrand) 8%, transparent); pointer-events: none; }
        .playhead {
          position: absolute;
          z-index: 2;
          top: -5px;
          bottom: -5px;
          width: 2px;
          background: var(--uiBgFixedWhite);
          box-shadow: 0 0 3px var(--uiScrimStrong);
          pointer-events: none;
          &::before { position: absolute; top: 0; left: -3px; width: 8px; height: 7px; border-radius: 2px; background: var(--uiBgFixedWhite); content: ""; }
        }
        .trimHandle {
          position: absolute;
          z-index: 3;
          top: 0;
          display: grid;
          place-items: center;
          width: 16px;
          height: 100%;
          padding: 0;
          border: 0;
          background: var(--uiBrand);
          color: var(--uiTextOnBrand);
          cursor: ew-resize;
          touch-action: none;
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard);
          &.startHandle { transform: translateX(-100%); border-radius: var(--uiRadiusSm) 0 0 var(--uiRadiusSm); }
          &.endHandle { border-radius: 0 var(--uiRadiusSm) var(--uiRadiusSm) 0; }
          &:hover, &.dragging { background: var(--uiBrandFillHover); }
          &:focus-visible { outline: none; background: var(--uiBrandFillPressed); }
          &:disabled { cursor: not-allowed; }
          span { width: 3px; height: 22px; border-radius: var(--uiRadiusFull); background: currentColor; opacity: 0.85; }
        }
      }
      .timeRuler { display: flex; justify-content: space-between; gap: var(--uiSpace4); margin-top: var(--uiSpace12); color: var(--uiTextSecondary); font-size: var(--uiFontCaption); font-variant-numeric: tabular-nums; }
    }
  }
  .clipTimes {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace12) var(--uiSpace24);
    margin-top: var(--uiSpace16);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    label {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      white-space: nowrap;
      .timeInput {
        box-sizing: border-box;
        width: 96px;
        height: 32px;
        padding: 0 10px;
        border: 0;
        border-radius: var(--uiRadiusControl);
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
        caret-color: var(--uiBrand);
        font: inherit;
        font-variant-numeric: tabular-nums;
        text-align: center;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);
        &:hover:not(:disabled) { background: var(--uiFillStrong); }
        &:focus { outline: none; background: var(--uiBgElevated); box-shadow: var(--uiSurfaceRim), var(--uiShadowNode); }
        &:disabled { color: var(--uiTextDisabled); cursor: not-allowed; }
      }
    }
    .selectionDuration { margin-left: auto; font-variant-numeric: tabular-nums; white-space: nowrap; }
  }
  .actionHint { margin: var(--uiSpace16) 0; color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); }
  .processingStatus {
    display: grid;
    gap: var(--uiSpace10);
    margin: var(--uiSpace16) 0 0;
    span { color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); }
  }
  @media (max-width: 560px) {
    .clipTimeline {
      padding-inline: var(--uiSpace8);
      .timelineBody .timeRuler span:nth-child(even) { visibility: hidden; }
    }
  }
}
</style>
