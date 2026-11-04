<template>
  <teleport to="body">
    <section
      v-if="mode"
      v-show="!minimized"
      ref="panel"
      class="audioEditPanel"
      role="dialog"
      aria-modal="false"
      :aria-labelledby="titleId"
      :style="panelStyle"
      @keydown.esc.prevent="minimize">
      <div class="dragBar" aria-hidden="true" />
      <header class="panelHeader" @pointerdown="startMove" @pointermove="move" @pointerup="endMove" @pointercancel="endMove" @lostpointercapture="endMove">
        <icon-wave-sine class="headerIcon" :size="18" aria-hidden="true" />
        <h2 :id="titleId">音频编辑</h2>
        <span class="sourceLabel">{{ node.data.label || "音频" }}</span>
        <div class="headerActions">
          <button type="button" class="iconButton" title="最小化" aria-label="最小化音频编辑" @click="minimize"><icon-minus :size="16" aria-hidden="true" /></button>
          <button type="button" class="iconButton" title="关闭" aria-label="关闭音频编辑" :disabled="closing" :aria-busy="closing" @click="close().catch(() => {})"><icon-x :size="16" aria-hidden="true" /></button>
        </div>
      </header>
      <div class="toolTabs" role="group" aria-label="音频工具">
        <button v-for="item in tools" :key="item.id" type="button" :aria-pressed="mode === item.id" :disabled="closing" @click="mode = item.id">{{ item.label }}</button>
      </div>
      <div class="panelBody">
        <musicAudioWorkbench v-if="inputFiles" ref="workbench" :tool="mode" :files="inputFiles" @output="saveOutput" @closeError="showCloseError" />
        <p v-else role="status">正在读取音频…</p>
      </div>
    </section>
    <button
      v-if="mode && minimized"
      ref="ball"
      type="button"
      class="audioEditBall"
      :style="{ bottom: `${ballBaseBottom + Math.max(0, balls.indexOf(ballId)) * 56}px` }"
      :title="`展开音频编辑：${node.data.label || '音频'}`"
      :aria-label="`展开音频编辑：${node.data.label || '音频'}`"
      @click="restore">
      <icon-wave-sine :size="22" aria-hidden="true" />
    </button>
  </teleport>
</template>

<script setup lang="ts">
import { computed, inject, nextTick, onBeforeUnmount, reactive, ref, shallowRef, useId, watch } from "vue";
import { useNode, useVueFlow } from "@vue-flow/core";
import { ElMessage } from "element-plus";
import { IconMinus, IconWaveSine, IconX } from "@tabler/icons-vue";
import { useNodeFiles, useNodeFfmpeg, type NodeMediaValue, type WorkspaceFiles } from "@coda/nodes-scaffold/runtime";
import musicAudioWorkbench from "@coda/node-shared/musicAudioWorkbench";
import { showNodeError } from "@coda/node-shared/showNodeError";

type Tool = "editor" | "converter" | "transform" | "spectrum";
type AudioFile = { name: string; bytes: Uint8Array; mimeType: string };
const props = defineProps<{ file?: NodeMediaValue; src: string; disabled?: boolean; target?: HTMLElement }>();
const emit = defineEmits<{ pause: [] }>();
const { node } = useNode();
const { addNodes, findNode, getNodes, nodeTypes } = useVueFlow();
const files = useNodeFiles();
const prepareFfmpeg = useNodeFfmpeg();
const getCanvas = inject<(() => { id: string } | undefined) | undefined>("canvas", undefined);
const batchHistory = inject<(action: () => Promise<void>) => Promise<void>>("batchCanvasHistory", action => action());
const mode = ref<Tool>();
const compatibilityMode = computed<"clip" | "speed" | undefined>(() => undefined);
const tools: { id: Tool; label: string }[] = [{ id: "editor", label: "剪辑" }, { id: "transform", label: "变速变调" }, { id: "converter", label: "格式转换" }, { id: "spectrum", label: "频谱分析" }];
const titleId = useId();
const panel = ref<HTMLElement>();
const ball = ref<HTMLButtonElement>();
const minimized = ref(false);
const position = ref<{ x: number; y: number }>();
const panelStyle = computed(() => position.value ? { left: `${position.value.x}px`, top: `${position.value.y}px` } : { visibility: "hidden" as const });
// 各节点插件独立打包，最小化顺序挂在页面全局，悬浮球从左下角依次向上排列。
const ballsKey = Symbol.for("coda.audioEditBalls");
const host = globalThis as typeof globalThis & { [ballsKey]?: symbol[] };
const balls = host[ballsKey] ??= reactive<symbol[]>([]);
const ballId = Symbol();
// 画布左下控件最高到距底 112px（窄画布时上移），悬浮球从其上方 16px 起排，避免重叠。
const ballBaseBottom = 128;
let moving: { pointerId: number; x: number; y: number; left: number; top: number } | undefined;
const inputFiles = shallowRef<File[]>();
const workbench = ref<InstanceType<typeof musicAudioWorkbench>>();
const closing = ref(false);
const processing = computed(() => !!mode.value || closing.value);
let workspace: WorkspaceFiles | undefined;
let generation = 0;
let outputJob: Promise<void> = Promise.resolve();
let closeJob: Promise<void> | undefined;
let reportedCloseError: unknown;

function showCloseError(error: unknown) {
  if (reportedCloseError === error) return;
  reportedCloseError = error;
  showNodeError(error, "音频工具清理失败");
}

function releaseBall() {
  const index = balls.indexOf(ballId);
  if (index >= 0) balls.splice(index, 1);
}

function minimize() {
  if (!balls.includes(ballId)) balls.push(ballId);
  minimized.value = true;
  void nextTick(() => ball.value?.focus());
}

function restore() {
  releaseBall();
  minimized.value = false;
  void nextTick(() => panel.value?.querySelector<HTMLElement>("button")?.focus());
}

function clampPosition(x: number, y: number) {
  const width = panel.value?.offsetWidth ?? 0;
  return { x: Math.round(Math.min(window.innerWidth - 96, Math.max(96 - width, x))), y: Math.round(Math.min(window.innerHeight - 48, Math.max(0, y))) };
}

async function placePanel() {
  await nextTick();
  const element = panel.value;
  if (!element) return;
  // 内容随加载变高，顶部按 84vh 最大高度预留，保证展开后仍完整显示。
  position.value = clampPosition((window.innerWidth - element.offsetWidth) / 2, window.innerHeight * 0.08);
  element.querySelector<HTMLElement>("button")?.focus();
}

function startMove(event: PointerEvent) {
  // 窄屏为底部弹层，不支持拖动；标题栏按钮保留原有点击。
  if (event.button !== 0 || moving || !position.value || window.matchMedia("(max-width: 760px)").matches || (event.target as Element).closest("button")) return;
  moving = { pointerId: event.pointerId, x: event.clientX, y: event.clientY, left: position.value.x, top: position.value.y };
  (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
}

function move(event: PointerEvent) {
  if (!moving || event.pointerId !== moving.pointerId) return;
  position.value = clampPosition(moving.left + event.clientX - moving.x, moving.top + event.clientY - moving.y);
}

function endMove(event: PointerEvent) {
  if (!moving || event.pointerId !== moving.pointerId) return;
  moving = undefined;
  const target = event.currentTarget as HTMLElement;
  if (target.hasPointerCapture(event.pointerId)) target.releasePointerCapture(event.pointerId);
}

async function open(value: Tool | "clip" | "speed") {
  if (mode.value && !closing.value) return restore();
  if (processing.value || props.disabled || !props.file || !props.src) return;
  const source = props.file;
  const token = ++generation;
  reportedCloseError = undefined;
  emit("pause");
  mode.value = value === "clip" ? "editor" : value === "speed" ? "transform" : value;
  position.value = undefined;
  void placePanel();
  try {
    const current = files.getWorkspaceFiles();
    workspace = current;
    const bytes = await current.read(source.url);
    if (token !== generation) return;
    inputFiles.value = [new File([bytes], source.url.split(/[\\/]/).at(-1) || "audio", { type: source.mimeType })];
  } catch (error) {
    if (token === generation) {
      showNodeError(error, "音频读取失败");
      mode.value = undefined;
      workspace = undefined;
    }
  }
}

function close() {
  if (closeJob) return closeJob;
  ++generation;
  closing.value = true;
  closeJob = (async () => {
    let failure: unknown;
    const instance = workbench.value;
    await nextTick();
    try { await (instance ?? workbench.value)?.dispose(); } catch (error) { failure = error; showCloseError(error); }
    await outputJob;
    inputFiles.value = undefined;
    mode.value = undefined;
    minimized.value = false;
    releaseBall();
    workspace = undefined;
    if (failure) throw failure;
  })().finally(() => { closing.value = false; closeJob = undefined; });
  return closeJob;
}

async function cancelAndWait() { await close(); }
watch(() => props.file?.url, () => { if (mode.value) void close().catch(() => {}); }, { flush: "sync" });
watch(() => props.disabled, value => { if (value && mode.value) void close().catch(() => {}); }, { flush: "sync" });
watch(() => getCanvas?.()?.id, () => { if (mode.value) void close().catch(() => {}); }, { flush: "sync" });
function onIdentityChange() { if (mode.value) void close().catch(() => {}); }
window.addEventListener("coda:account-authenticated", onIdentityChange);
window.addEventListener("coda:cloud-site-changed", onIdentityChange);
onBeforeUnmount(() => {
  window.removeEventListener("coda:account-authenticated", onIdentityChange);
  window.removeEventListener("coda:cloud-site-changed", onIdentityChange);
  void close().catch(() => {});
});
defineExpose({ open, mode: compatibilityMode, processing, cancelAndWait });

function saveOutput(file: AudioFile) {
  const current = workspace;
  const token = generation;
  if (!current || closing.value) return;
  outputJob = outputJob.then(() => persistOutput(current, file, token)).catch(error => showNodeError(error, "音频结果保存失败"));
}

async function persistOutput(current: WorkspaceFiles, file: AudioFile, token: number) {
  if (token !== generation) return;
  if (!nodeTypes?.value?.["remote-audioNode"]) throw new Error("请先启用音频节点插件");
  const id = crypto.randomUUID();
  const extension = file.name.match(/\.[a-zA-Z0-9]{1,10}$/)?.[0].toLowerCase();
  if (!extension || !file.mimeType.startsWith("audio/") || !file.bytes.byteLength) throw new Error("音频结果无效");
  await prepareFfmpeg();
  if (token !== generation) return;
  const path = `assets/${id}/audio${extension}`;
  let created = false;
  let committed = false;
  try {
    await current.mkdir("assets").catch(error => { if (error?.response?.data?.data?.code !== "EEXIST") throw error; });
    if (token !== generation) return;
    await current.mkdir(`assets/${id}`);
    created = true;
    await current.writeAudioResult(path, new Blob([new Uint8Array(file.bytes)], { type: file.mimeType }));
    if (token !== generation) return;
    const x = node.computedPosition.x + node.dimensions.width + 80;
    const height = node.dimensions.height || 200;
    let y = node.computedPosition.y;
    for (const other of [...getNodes.value].sort((left, right) => left.computedPosition.y - right.computedPosition.y)) {
      const position = other.computedPosition;
      if (position.x < x + 360 && position.x + other.dimensions.width > x && position.y < y + height && position.y + other.dimensions.height > y) y = position.y + other.dimensions.height + 40;
    }
    await batchHistory(async () => {
      if (token !== generation || findNode(node.id) !== node || !nodeTypes?.value?.["remote-audioNode"]) throw new Error("工作台节点已变化，请重新处理");
      addNodes([{ id, type: "remote-audioNode", position: { x, y }, data: { label: `${node.data.label || "音频"} · ${file.name}`, outputs: { audio: { dataType: "AUDIO", value: { url: path, mimeType: file.mimeType } } } } }]);
      committed = true;
    });
    ElMessage.success("已在右侧生成新的音频节点");
  } finally {
    if (created && !committed) await current.remove(`assets/${id}`, true).catch(error => {
      if (error?.response?.data?.data?.code !== "ENOENT") showNodeError(error, "临时音频清理失败");
    });
  }
}
</script>

<style scoped lang="scss">
.audioEditPanel {
  position: fixed;
  z-index: 2000;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12, 12px);
  box-sizing: border-box;
  width: min(900px, calc(100vw - 24px));
  max-height: 84vh;
  padding: 20px;
  border-radius: var(--uiRadiusLg, 18px);
  background: var(--uiBgElevated, var(--el-bg-color-overlay));
  box-shadow: var(--uiShadowDialog, var(--el-box-shadow-dark));
  color: var(--uiTextPrimary, var(--el-text-color-primary));

  .dragBar { display: none; }

  .panelHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8, 8px);
    min-width: 0;
    cursor: move;
    user-select: none;
    touch-action: none;

    .headerIcon { flex-shrink: 0; color: var(--uiBrand, var(--el-color-primary)); }
    h2 { margin: 0; font-size: var(--uiFontTitleSm, 15px); line-height: var(--uiLineTitleSm, 22px); font-weight: 600; white-space: nowrap; }
    .sourceLabel { flex: 1; min-width: 0; overflow: hidden; color: var(--uiTextSecondary, var(--el-text-color-secondary)); font-size: var(--uiFontBodySm, 12px); text-overflow: ellipsis; white-space: nowrap; }
    .headerActions { display: flex; gap: 4px; }
  }

  .iconButton {
    display: inline-grid;
    place-items: center;
    width: 30px;
    height: 30px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull, 9999px);
    background: transparent;
    color: var(--uiTextSecondary, var(--el-text-color-secondary));
    cursor: pointer;
    transition: background-color var(--uiDurationFast, 140ms) var(--uiEaseStandard, ease);

    &:hover:not(:disabled) { background: var(--uiFillDefault, var(--el-fill-color)); color: var(--uiTextPrimary, var(--el-text-color-primary)); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }
  }

  .toolTabs {
    display: inline-flex;
    align-self: flex-start;
    gap: 2px;
    padding: 3px;
    border-radius: var(--uiRadiusFull, 9999px);
    background: var(--uiFillDefault, var(--el-fill-color));

    button {
      height: 28px;
      padding: 0 14px;
      border: 0;
      border-radius: var(--uiRadiusFull, 9999px);
      background: transparent;
      color: var(--uiTextSecondary, var(--el-text-color-regular));
      font: inherit;
      font-size: var(--uiFontBodySm, 12px);
      font-weight: 500;
      cursor: pointer;
      transition: background-color var(--uiDurationFast, 140ms) var(--uiEaseStandard, ease), color var(--uiDurationFast, 140ms) var(--uiEaseStandard, ease);

      &:hover:not(:disabled) { color: var(--uiTextPrimary, var(--el-text-color-primary)); }
      &[aria-pressed="true"] { background: var(--uiBgElevated, var(--el-bg-color)); color: var(--uiTextPrimary, var(--el-text-color-primary)); box-shadow: var(--uiShadowNode, var(--el-box-shadow-lighter)); }
      &:disabled { opacity: 0.4; cursor: not-allowed; }
    }
  }

  .panelBody { min-height: 0; overflow-y: auto; overscroll-behavior: contain; }
  button:focus-visible { outline: 2px solid var(--uiBrandFill, var(--el-color-primary)); outline-offset: 2px; }

  @media (max-width: 760px) {
    left: 0 !important;
    top: auto !important;
    bottom: 0;
    width: 100%;
    max-height: 90dvh;
    padding: 12px 16px calc(16px + env(safe-area-inset-bottom));
    border-radius: var(--uiRadiusLg, 18px) var(--uiRadiusLg, 18px) 0 0;

    .dragBar { display: block; align-self: center; width: 36px; height: 4px; border-radius: var(--uiRadiusFull, 9999px); background: var(--uiBorderDefault, var(--el-border-color)); }
    .panelHeader { cursor: default; }
  }
}

.audioEditBall {
  position: fixed;
  left: 24px;
  z-index: 2000;
  display: grid;
  place-items: center;
  width: 48px;
  height: 48px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusFull, 9999px);
  background: var(--uiBgElevated, var(--el-bg-color-overlay));
  box-shadow: var(--uiShadowFloat, var(--el-box-shadow));
  color: var(--uiBrand, var(--el-color-primary));
  cursor: pointer;
  transition: background-color var(--uiDurationFast, 140ms) var(--uiEaseStandard, ease);

  &:hover { background: var(--uiFillStrong, var(--el-fill-color-dark)); }
  &:focus-visible { outline: 2px solid var(--uiBrandFill, var(--el-color-primary)); outline-offset: 2px; }
}

@media (prefers-reduced-motion: reduce) { .audioEditPanel *, .audioEditBall { transition: none; } }
</style>
