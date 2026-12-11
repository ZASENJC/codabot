<template>
  <teleport to="body">
    <aside
      v-bind="$attrs"
      v-show="visible"
      id="taskLogPanel"
      class="taskLogPanel"
      :class="{ docked, dragging: interaction?.mode === 'move' }"
      :style="panelStyle"
      aria-label="任务日志"
      @pointerdown="startHeaderMove"
      @pointermove="moveInteraction"
      @pointerup="stopInteraction"
      @pointercancel="stopInteraction"
      @lostpointercapture="stopInteraction">
      <div
        v-for="handle in resizeHandles"
        :key="handle.edge"
        class="resizeHandle"
        :class="handle.edge"
        role="separator"
        :aria-label="handle.label"
        :aria-orientation="handle.edge === 'bottom' ? 'horizontal' : 'vertical'"
        :aria-valuemin="Math.min(handle.edge === 'bottom' ? 320 : 380, resizeLimit(handle.edge))"
        :aria-valuemax="resizeLimit(handle.edge)"
        :aria-valuenow="handle.edge === 'bottom' ? height : width"
        tabindex="0"
        @pointerdown.stop="startInteraction($event, handle.edge)"
        @keydown="resizeWithKeyboard($event, handle.edge)" />
      <section class="taskLogContainer">
        <header class="taskLogHeader">
          <div class="headerTitle">
            <span class="titleText">任务日志</span>
            <span class="taskSummary">
              {{ runningTaskCount > 0 ? `${runningTaskCount} 进行中 · ` : "" }}共 {{ filteredTasks.length }} 条
            </span>
          </div>
          <div class="headerActions">
            <el-button
              text
              circle
              :loading="tasksLoading"
              :icon="IconRefresh"
              aria-label="刷新任务"
              title="刷新任务"
              @click="loadCloudTasks()" />
            <el-button
              v-if="hasFinishedLocalTasks"
              text
              circle
              :icon="IconTrash"
              aria-label="清理已完成任务"
              title="清理已完成任务"
              @click="clearFinishedTasks(directory)" />
            <el-button
              text
              circle
              :aria-label="docked ? '切换为悬浮' : '停靠到右侧'"
              :title="docked ? '切换为悬浮' : '停靠到右侧'"
              @click="docked = !docked">
              <icon-app-window-bottom-right v-if="docked" :size="17" aria-hidden="true" />
              <icon-layout-sidebar-right v-else :size="17" aria-hidden="true" />
            </el-button>
            <el-button
              text
              circle
              aria-label="关闭任务日志"
              title="关闭"
              @click="visible = false">
              <icon-x :size="16" aria-hidden="true" />
            </el-button>
          </div>
        </header>

        <div class="filterBar" role="search" aria-label="任务日志筛选">
          <div class="filterRow">
            <el-date-picker
              v-model="dateRange"
              class="dateRangePicker"
              type="daterange"
              size="small"
              valueFormat="YYYY-MM-DD"
              rangeSeparator="至"
              startPlaceholder="开始日期"
              endPlaceholder="结束日期"
              clearable
              unlinkPanels
              :shortcuts="dateShortcuts"
              aria-label="筛选日期范围" />
            <button
              type="button"
              class="todayButton"
              :class="{ active: isTodayRange }"
              :aria-pressed="isTodayRange"
              @click="resetTodayRange">
              当天
            </button>
          </div>
          <div class="filterRow">
            <el-select
              v-model="selectedType"
              class="typeSelect"
              size="small"
              clearable
              placeholder="全部类型"
              aria-label="按类型筛选">
              <el-option
                v-for="item in typeOptions"
                :key="item.value"
                :label="item.label"
                :value="item.value" />
            </el-select>
            <el-select
              v-model="selectedModel"
              class="modelSelect"
              size="small"
              clearable
              placeholder="全部模型"
              popperClass="codaModelSelectPopper"
              aria-label="按模型筛选">
              <template v-if="selectedModel" #prefix>
                <modelIcon :model="selectedModel" :size="14" />
              </template>
              <el-option
                v-for="item in modelOptions"
                :key="item.value"
                :label="item.label"
                :value="item.value">
                <div class="modelOptionRow">
                  <modelIcon :model="item.value" :size="15" />
                  <span class="modelOptionName">
                    <span class="modelScrollText">{{ item.label }}</span>
                  </span>
                </div>
              </el-option>
            </el-select>
            <el-input
              v-model="searchQuery"
              class="searchInput"
              size="small"
              :prefixIcon="IconSearch"
              clearable
              placeholder="搜索节点、模型、类型或提示词"
              aria-label="搜索任务日志"
              @keydown.esc.stop="searchQuery = ''" />
          </div>
        </div>

        <el-scrollbar class="taskScroll">
          <p v-if="!pagedTasks.length" class="taskEmpty" role="status">
            {{ tasksLoading ? "正在读取任务日志…" : mergedTasks.length ? "未找到符合筛选条件的任务日志" : "当前暂无生成任务" }}
          </p>
          <ul v-else class="taskList" aria-label="生成任务列表">
            <li v-for="task in pagedTasks" :key="task.key" class="taskItem">
              <div class="taskRow">
                <span class="taskStatusDot" :data-state="task.state" role="img" :aria-label="taskStateLabels[task.state]" />
                <button
                  v-if="task.nodeId && findNode(task.nodeId)"
                  type="button"
                  class="taskNodeLink"
                  :title="`定位到节点：${task.title}`"
                  @click="focusTaskNode(task.nodeId)">
                  {{ task.title }}
                </button>
                <strong v-else class="taskName" :title="task.title">{{ task.title }}</strong>
                <span class="taskTypeTag">{{ task.typeLabel }}</span>
                <span class="taskStateTag" :data-state="task.state">{{ taskStateLabels[task.state] }}</span>
              </div>
              <div class="taskMeta">
                <span class="taskModel" :title="displayModelId(task.modelId) || '未知模型'">
                  模型：{{ displayModelId(task.modelId) || "未知模型" }}
                </span>
                <span v-if="task.cloudRequestId" class="taskRequestId" :title="task.cloudRequestId">
                  任务ID：{{ task.cloudRequestId }}
                </span>
                <time class="taskTime">{{ task.createdAt > 0 ? formatTaskDateTime(task.createdAt) : "历史记录" }}</time>
              </div>
              <p v-if="task.prompt" class="taskPrompt">{{ task.prompt }}</p>
              <p v-if="task.error" class="taskError" role="alert">{{ task.error }}</p>
            </li>
          </ul>
        </el-scrollbar>

        <footer class="taskPaginationBar">
          <el-pagination
            v-model:currentPage="currentPage"
            v-model:pageSize="pageSize"
            :pageSizes="[20, 50, 100]"
            :total="filteredTasks.length"
            :pagerCount="5"
            size="small"
            layout="total, sizes, prev, pager, next" />
        </footer>
      </section>
    </aside>
  </teleport>
</template>

<script setup lang="ts">
import axios from "axios";
import { locale } from "@coda/i18n/vue";
import { computed, onBeforeUnmount, reactive, ref, shallowRef, watch } from "vue";
import { useVueFlow } from "@vue-flow/core";
import { ElDatePicker } from "element-plus";
import {
  IconAppWindowBottomRight,
  IconLayoutSidebarRight,
  IconRefresh,
  IconSearch,
  IconTrash,
  IconX,
} from "@tabler/icons-vue";
import { useCanvasTasks, useNodeAi, type CanvasTaskItem, type CanvasTaskState, type NodeMediaModel } from "@coda/nodes-scaffold/nodeAi";
import { modelIcon } from "@coda/model-icons";
import { displayModelId } from "@coda/contracts/customModel";
import { useHost } from "../../../../host";

const { modelChoices, settingsStorage, pane } = useHost();

const props = defineProps<{ directory?: string; polling?: boolean }>();
const visible = defineModel<boolean>({ default: false });

const layoutKey = "coda:taskLogLayout";
let savedLayout: { docked?: unknown; width?: unknown; height?: unknown; right?: unknown; bottom?: unknown } = {};
try {
  const value: unknown = JSON.parse(settingsStorage.getItem(layoutKey) ?? "null");
  if (value && typeof value === "object" && !Array.isArray(value)) savedLayout = value;
} catch { /* 无效的布局使用默认值。 */ }

function validSize(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

const docked = ref(savedLayout.docked === true);
// 面板传送到 body，但属于画布所在分区：按分区尺寸夹边、按分区左上角偏移（单屏时分区就是视口，与 innerWidth / innerHeight 一致）。
function readArea() {
  const { width, height } = pane?.size() ?? { width: window.innerWidth, height: window.innerHeight };
  return { width, height };
}
const viewport = reactive(readArea());
const origin = computed(() => pane?.origin() ?? { left: 0, top: 0 });
const gap = computed(() => Math.min(15, viewport.width / 2, viewport.height / 2));
const maxWidth = computed(() => Math.max(0, docked.value ? viewport.width * 0.5 : viewport.width - gap.value * 2));
const preferredWidth = ref(validSize(savedLayout.width) && savedLayout.width > 0 ? savedLayout.width : 560);
const width = computed(() => Math.min(preferredWidth.value, maxWidth.value));
const preferredHeight = ref(validSize(savedLayout.height) && savedLayout.height > 0 ? savedLayout.height : undefined);
const height = computed(() =>
  docked.value ? viewport.height : Math.min(preferredHeight.value ?? viewport.height * 0.78, viewport.height - gap.value * 2),
);

type ResizeEdge = "left" | "right" | "bottom";
const resizeHandles = computed(
  () =>
    [
      { edge: "left", label: "从左侧调整任务日志宽度" },
      ...(docked.value
        ? []
        : [
            { edge: "right", label: "从右侧调整任务日志宽度" },
            { edge: "bottom", label: "从下方调整任务日志高度" },
          ]),
    ] as { edge: ResizeEdge; label: string }[],
);

const defaultRight = Math.max(15, viewport.width - 76 - 560);
const defaultBottom = Math.max(15, viewport.height - 62 - Math.round(viewport.height * 0.78));
const right = ref(validSize(savedLayout.right) ? savedLayout.right : defaultRight);
const bottom = ref(validSize(savedLayout.bottom) ? savedLayout.bottom : defaultBottom);
const left = computed(() =>
  Math.max(gap.value, Math.min(viewport.width - width.value - right.value, viewport.width - gap.value - width.value)),
);
const top = computed(() =>
  Math.max(gap.value, Math.min(viewport.height - height.value - bottom.value, viewport.height - gap.value - height.value)),
);
const panelStyle = computed(() => ({
  left: `${origin.value.left + (docked.value ? viewport.width - width.value : left.value)}px`,
  top: `${origin.value.top + (docked.value ? 0 : top.value)}px`,
  width: `${width.value}px`,
  height: `${height.value}px`,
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

function saveLayout() {
  settingsStorage.setItem(
    layoutKey,
    JSON.stringify({
      docked: docked.value,
      width: preferredWidth.value,
      height: preferredHeight.value,
      right: right.value,
      bottom: bottom.value,
    }),
  );
}

function movePanel(x: number, y: number) {
  right.value = viewport.width - width.value - Math.max(gap.value, Math.min(x, viewport.width - gap.value - width.value));
  bottom.value = viewport.height - height.value - Math.max(gap.value, Math.min(y, viewport.height - gap.value - height.value));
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
  const size = Math.min(limit, Math.max(Math.min(edge === "bottom" ? 320 : 380, limit), value));
  if (edge === "bottom") preferredHeight.value = size;
  else preferredWidth.value = size;
  if (!docked.value) {
    movePanel(
      edge === "left" ? anchor - width.value : edge === "right" ? anchor : x,
      edge === "bottom" ? anchor : y,
    );
  }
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

function startHeaderMove(event: PointerEvent) {
  const target = event.target as HTMLElement;
  if (!target.closest(".taskLogHeader") || target.closest("button, input, textarea, select, a, [contenteditable]")) return;
  startInteraction(event, "move");
}

function startInteraction(event: PointerEvent, mode: "move" | ResizeEdge) {
  if (event.button !== 0 || interaction.value || (docked.value && mode !== "left")) return;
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
  if (!visible.value) return;
  if (!resizeFrame) resizeFrame = requestAnimationFrame(syncViewport);
}

watch(visible, active => {
  if (active) syncViewport();
  else if (resizeFrame) {
    cancelAnimationFrame(resizeFrame);
    resizeFrame = 0;
  }
});
watch([visible, docked], () => stopInteraction());
watch(docked, saveLayout, { flush: "sync" });
window.addEventListener("resize", resizeViewport, { passive: true });
// 拖动分隔条、进出分屏只改分区尺寸，不触发 window resize。
if (pane) watch(() => { const { width, height } = pane.size(); return `${width}x${height}`; }, resizeViewport);

const { nodes, findNode, fitView, addSelectedNodes, removeSelectedElements } = useVueFlow();
const { tasks: localTasks, clearFinishedTasks } = useCanvasTasks();

type TaskMediaType = CanvasTaskItem["mediaType"];
type CloudTaskRecord = {
  id: string;
  requestId: string;
  state: CanvasTaskState;
  mediaType: "image" | "video" | "audio";
  modelId?: string;
  prompt?: string;
  result?: { code: number; message?: string };
  createdAt: number;
  updatedAt: number;
};

type DisplayTask = {
  key: string;
  title: string;
  mediaType: TaskMediaType;
  typeLabel: string;
  modelId: string;
  prompt: string;
  state: CanvasTaskState;
  createdAt: number;
  updatedAt: number;
  error?: string;
  nodeId?: string;
  cloudRequestId?: string;
};

const taskTypeLabels: Record<TaskMediaType, string> = {
  image: "图片生成",
  video: "视频生成",
  audio: "音频生成",
  text: "文本生成",
};

const typeOptions: { value: TaskMediaType; label: string }[] = [
  { value: "image", label: "图片生成" },
  { value: "video", label: "视频生成" },
  { value: "audio", label: "音频生成" },
  { value: "text", label: "文本生成" },
];

const taskStateLabels: Record<CanvasTaskState, string> = {
  queued: "排队中",
  running: "进行中",
  succeeded: "已完成",
  failed: "失败",
  cancelled: "已取消",
  unknown: "待确认",
};

function formatDateKey(date: Date) {
  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

function getTodayRange(): [string, string] {
  const today = formatDateKey(new Date());
  return [today, today];
}

const dateRange = ref<[string, string] | null>(getTodayRange());
const selectedType = ref<TaskMediaType | "">("");
const selectedModel = ref("");
const searchQuery = ref("");
const currentPage = ref(1);
const pageSize = ref<20 | 50 | 100>(20);

const dateShortcuts = [
  {
    text: "今天",
    value: () => {
      const today = new Date();
      return [today, today];
    },
  },
  {
    text: "近 7 天",
    value: () => {
      const end = new Date();
      const start = new Date(Date.now() - 6 * 86400000);
      return [start, end];
    },
  },
  {
    text: "近 30 天",
    value: () => {
      const end = new Date();
      const start = new Date(Date.now() - 29 * 86400000);
      return [start, end];
    },
  },
];

const isTodayRange = computed(() => {
  if (!dateRange.value) return false;
  const [today] = getTodayRange();
  return dateRange.value[0] === today && dateRange.value[1] === today;
});

function resetTodayRange() {
  dateRange.value = getTodayRange();
}

const cloudTasks = ref<CloudTaskRecord[]>([]);
const tasksLoading = ref(false);
let cloudTasksTimer: ReturnType<typeof setTimeout> | undefined;
let cloudTasksRequestId = 0;

function mapMusicHistoryState(state: unknown): CanvasTaskState {
  if (state === "succeeded" || state === "failed" || state === "cancelled" || state === "queued") return state;
  if (state === "running" || state === "提交中" || state === "等待中") return "running";
  return "unknown";
}

const directoryLocalTasks = computed(() =>
  localTasks.value.filter(task => !props.directory || !task.directory || task.directory === props.directory),
);

const hasFinishedLocalTasks = computed(() =>
  directoryLocalTasks.value.some(task => task.state !== "queued" && task.state !== "running"),
);

const mergedTasks = computed<DisplayTask[]>(() => {
  const matchedCloudIds = new Set<string>();
  const localItems: DisplayTask[] = directoryLocalTasks.value.map(task => {
    const liveNode = task.nodeId ? findNode(task.nodeId) : undefined;
    const nodeLabel =
      (typeof liveNode?.data?.label === "string" && liveNode.data.label.trim() ? liveNode.data.label.trim() : task.nodeLabel) ||
      taskTypeLabels[task.mediaType];
    let matchedCloud: CloudTaskRecord | undefined;
    if (task.mediaType !== "text") {
      for (const cloud of cloudTasks.value) {
        if (matchedCloudIds.has(cloud.id)) continue;
        if (
          (task.requestId ? cloud.requestId === task.requestId :
            cloud.mediaType === task.mediaType &&
            (!cloud.modelId || !task.modelId || cloud.modelId === task.modelId) &&
            Math.abs(task.createdAt - cloud.createdAt) < 10000)
        ) {
          matchedCloud = cloud;
          matchedCloudIds.add(cloud.id);
          break;
        }
      }
    }
    const useCloudState = matchedCloud && (task.state === "unknown" || (task.requestId && matchedCloud.updatedAt >= task.updatedAt));
    const resolvedState = useCloudState && matchedCloud ? matchedCloud.state : task.state;
    const cloudError = matchedCloud?.result && matchedCloud.result.code !== 200 ? matchedCloud.result.message : undefined;
    return {
      key: `local:${task.id}`,
      title: nodeLabel,
      mediaType: task.mediaType,
      typeLabel: taskTypeLabels[task.mediaType],
      modelId: task.modelId || matchedCloud?.modelId || "",
      prompt: task.prompt || matchedCloud?.prompt || "",
      state: resolvedState,
      createdAt: task.createdAt,
      updatedAt: Math.max(task.updatedAt, matchedCloud?.updatedAt ?? 0),
      error: useCloudState && matchedCloud?.state === "succeeded" ? undefined : task.error || cloudError,
      nodeId: task.nodeId,
      cloudRequestId: task.requestId || matchedCloud?.requestId || task.id,
    };
  });

  const cloudItems: DisplayTask[] = cloudTasks.value
    .filter(cloud => !matchedCloudIds.has(cloud.id))
    .map(cloud => ({
      key: `cloud:${cloud.id}`,
      title: taskTypeLabels[cloud.mediaType] ?? "媒体生成",
      mediaType: cloud.mediaType,
      typeLabel: taskTypeLabels[cloud.mediaType] ?? "媒体生成",
      modelId: cloud.modelId || "",
      prompt: cloud.prompt || "",
      state: cloud.state,
      createdAt: cloud.createdAt,
      updatedAt: cloud.updatedAt,
      error: cloud.result && cloud.result.code !== 200 ? cloud.result.message : undefined,
      cloudRequestId: cloud.requestId,
    }));

  const requestIds = new Set([...localItems, ...cloudItems].map(task => task.cloudRequestId).filter(Boolean));
  const musicItems: DisplayTask[] = [];
  for (const node of nodes.value) {
    if (!Array.isArray(node.data?.musicHistory)) continue;
    for (const item of node.data.musicHistory) {
      if (typeof item?.requestId !== "string" || !item.requestId || requestIds.has(item.requestId)) continue;
      requestIds.add(item.requestId);
      const createdAt = typeof item.createdAt === "number" && Number.isFinite(item.createdAt) ? item.createdAt : 0;
      musicItems.push({
        key: `music:${item.requestId}`,
        title: node.data.label || "音频生成",
        mediaType: "audio",
        typeLabel: "音频生成",
        modelId: item.draft?.modelId || "",
        prompt: item.draft?.title || item.draft?.prompt || item.draft?.lyrics || "",
        state: mapMusicHistoryState(item.state),
        createdAt,
        updatedAt: createdAt,
        error: item.error,
        cloudRequestId: item.requestId,
        nodeId: node.id,
      });
    }
  }
  return [...localItems, ...cloudItems, ...musicItems].sort((left, right) => right.createdAt - left.createdAt);
});

const runningTaskCount = computed(() =>
  mergedTasks.value.filter(task => task.state === "queued" || task.state === "running").length,
);

const nodeAi = useNodeAi();
const mediaModels = ref<NodeMediaModel[]>([]);

const modelOptions = computed(() => {
  const models = new Map<string, string>();
  for (const task of mergedTasks.value) {
    if (task.modelId) models.set(task.modelId, displayModelId(task.modelId));
  }
  for (const model of modelChoices.value) {
    if (model.modelId && (!selectedType.value || selectedType.value === "text")) {
      models.set(model.modelId, model.label && model.label !== displayModelId(model.modelId) ? `${model.label} (${displayModelId(model.modelId)})` : displayModelId(model.modelId));
    }
  }
  for (const model of mediaModels.value) {
    if (model.modelId && (!selectedType.value || selectedType.value === model.type)) {
      models.set(model.modelId, model.label && model.label !== displayModelId(model.modelId) ? `${model.label} (${displayModelId(model.modelId)})` : displayModelId(model.modelId));
    }
  }
  return [...models.entries()]
    .sort(([left], [right]) => left.localeCompare(right))
    .map(([value, label]) => ({ value, label }));
});

const filteredTasks = computed(() => {
  const range = dateRange.value;
  const startDate = range?.[0] || "";
  const endDate = range?.[1] || "";
  const typeFilter = selectedType.value;
  const modelFilter = selectedModel.value.trim();
  const query = searchQuery.value.trim().toLocaleLowerCase();

  return mergedTasks.value.filter(task => {
    if (startDate && endDate) {
      if (task.createdAt > 0) {
        const taskDate = formatDateKey(new Date(task.createdAt));
        if (taskDate < startDate || taskDate > endDate) return false;
      } else if (!isTodayRange.value) return false;
    }
    if (typeFilter && task.mediaType !== typeFilter) return false;
    if (modelFilter && task.modelId !== modelFilter) return false;
    if (query) {
      const haystack = [
        task.title,
        task.typeLabel,
        task.mediaType,
        task.modelId,
        task.prompt,
        task.cloudRequestId ?? "",
        taskStateLabels[task.state],
        task.error ?? "",
      ]
        .join(" ")
        .toLocaleLowerCase();
      if (!haystack.includes(query)) return false;
    }
    return true;
  });
});

const pagedTasks = computed(() => {
  const start = (currentPage.value - 1) * pageSize.value;
  return filteredTasks.value.slice(start, start + pageSize.value);
});

watch([dateRange, selectedType, selectedModel, searchQuery, pageSize], () => {
  currentPage.value = 1;
});

watch(
  () => [filteredTasks.value.length, pageSize.value] as const,
  ([total, size]) => {
    const maxPage = Math.max(1, Math.ceil(total / size));
    if (currentPage.value > maxPage) currentPage.value = maxPage;
  },
);

function formatTaskDateTime(timestamp: number) {
  return new Date(timestamp).toLocaleString(locale.value, {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  });
}

async function loadCloudTasks() {
  clearTimeout(cloudTasksTimer);
  const directory = props.directory;
  if (!directory) {
    cloudTasks.value = [];
    return;
  }
  const requestId = ++cloudTasksRequestId;
  tasksLoading.value = true;
  try {
    const collected: CloudTaskRecord[] = [];
    const pageLimit = 100;
    for (let offset = 0; offset < 1000; offset += pageLimit) {
      const { data } = await axios.get<{ code: number; data: CloudTaskRecord[] }>("/api/ai/media/tasks/list", {
        params: { directory, limit: pageLimit, offset },
        headers: { "Cache-Control": "no-cache", "x-coda-workspace": "1" },
      });
      if (requestId !== cloudTasksRequestId) return;
      const batch = Array.isArray(data?.data) ? data.data : [];
      collected.push(...batch);
      if (batch.length < pageLimit) break;
    }
    if (requestId === cloudTasksRequestId) {
      cloudTasks.value = collected;
    }
  } catch {
    if (requestId === cloudTasksRequestId) cloudTasks.value = [];
  } finally {
    if (requestId === cloudTasksRequestId) {
      tasksLoading.value = false;
      if ((visible.value || props.polling) && runningTaskCount.value > 0) {
        cloudTasksTimer = setTimeout(() => void loadCloudTasks(), 3000);
      }
    }
  }
}

function focusTaskNode(nodeId: string) {
  const node = findNode(nodeId);
  if (!node) return;
  removeSelectedElements();
  addSelectedNodes([node]);
  void fitView({ nodes: [nodeId], duration: 240, maxZoom: 1.2 });
}

watch(
  () => props.directory,
  directory => {
    clearTimeout(cloudTasksTimer);
    currentPage.value = 1;
    if (directory) void loadCloudTasks();
    else cloudTasks.value = [];
  },
  { immediate: true },
);

watch([visible, () => props.polling], ([active, polling]) => {
  if (active) {
    void loadCloudTasks();
    void nodeAi.getMediaModels().then(models => {
      mediaModels.value = models;
    }).catch(() => {});
  } else if (!polling) {
    clearTimeout(cloudTasksTimer);
  }
});

onBeforeUnmount(() => {
  if (resizeFrame) cancelAnimationFrame(resizeFrame);
  stopInteraction();
  clearTimeout(cloudTasksTimer);
  window.removeEventListener("resize", resizeViewport);
});

defineExpose({
  runningTaskCount,
  mergedTasks,
  tasksLoading,
  hasFinishedLocalTasks,
  taskStateLabels,
  loadCloudTasks,
  clearFinishedTasks,
  focusTaskNode,
});
</script>

<style scoped lang="scss">
.taskLogPanel {
  position: fixed;
  z-index: var(--uiZFloatingPanel);
  box-sizing: border-box;
  max-width: 100vw;
  max-height: 100dvh;
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiMaterialGlass);
  -webkit-backdrop-filter: blur(16px) saturate(140%);
  backdrop-filter: blur(16px) saturate(140%);
  box-shadow: var(--uiShadowFloat);

  &.docked {
    border: 0;
    border-radius: 0;
    background: var(--uiBgElevated);
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
    box-shadow: var(--uiShadowFloat);
  }

  &:not(.docked) .taskLogHeader {
    cursor: grab;
    touch-action: none;
  }

  &.dragging {
    user-select: none;

    .taskLogHeader {
      cursor: grabbing;
    }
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

  .taskLogContainer {
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
    min-width: 0;
    min-height: 0;
    box-sizing: border-box;
    border-radius: inherit;
    overflow: hidden;
    font-size: 13px;

    .taskLogHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 12px;
      flex-shrink: 0;
      min-width: 0;
      padding: 12px 12px 8px;

      .headerTitle {
        display: flex;
        align-items: baseline;
        gap: 8px;
        min-width: 0;
        overflow: hidden;

        .titleText {
          font-size: 14px;
          font-weight: 600;
          color: var(--el-text-color-primary);
          white-space: nowrap;
        }

        .taskSummary {
          font-size: 12px;
          color: var(--el-text-color-secondary);
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
        }
      }

      .headerActions {
        display: flex;
        align-items: center;
        flex-shrink: 0;
        gap: 4px;

        :deep(.el-button) {
          width: 28px;
          height: 28px;
          margin: 0;
          padding: 0;
          color: var(--el-text-color-secondary);
        }
      }
    }

    .filterBar {
      display: flex;
      flex-direction: column;
      gap: 8px;
      flex-shrink: 0;
      padding: 0 12px 10px;
      border-bottom: 0;

      .filterRow {
        display: flex;
        align-items: center;
        flex-wrap: wrap;
        gap: 6px;
        min-width: 0;

        :deep(.dateRangePicker) {
          flex: 0 1 220px;
          width: 220px;
          min-width: 0;
          max-width: 100%;
        }

        .todayButton {
          flex-shrink: 0;
          height: 24px;
          margin: 0;
          padding: 0 var(--uiSpace10);
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillDefault);
          color: var(--uiTextSecondary);
          font: inherit;
          font-size: var(--uiFontLabel);
          font-weight: 500;
          line-height: var(--uiLineLabel);
          cursor: pointer;
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover {
            background: var(--uiFillStrong);
            color: var(--uiTextPrimary);
          }

          &.active {
            background: var(--uiFillStrong);
            color: var(--uiTextPrimary);
            font-weight: 600;
          }

          &:focus-visible {
            outline: none;
            background: var(--uiFocusPlate);
            color: var(--uiTextPrimary);
          }
        }

        .typeSelect {
          flex: 0 0 116px;
        }

        .modelSelect {
          flex: 0 1 156px;
          min-width: 116px;
        }

        .typeSelect,
        .modelSelect {
          :deep(.el-select__wrapper) {
            height: 24px;
            min-height: 24px;
          }

          :deep(.el-select__selection) {
            flex-wrap: nowrap;
          }
        }

        .searchInput {
          flex: 1 1 160px;
          min-width: 120px;
        }
      }
    }

    .taskScroll {
      flex: 1;
      min-height: 0;

      .taskEmpty {
        margin: 36px 12px;
        color: var(--el-text-color-secondary);
        font-size: 12px;
        text-align: center;
      }

      .taskList {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace12);
        margin: 0;
        padding: var(--uiSpace12);
        list-style: none;

        .taskItem {
          display: flex;
          flex-direction: column;
          gap: 6px;
          padding: 12px;
          border: 0;
          border-radius: var(--uiRadiusMd);
          background: var(--uiBgNode);
          box-shadow: none;

          .taskRow {
            display: flex;
            align-items: center;
            gap: 6px;
            min-width: 0;

            .taskStatusDot {
              flex-shrink: 0;
              width: 7px;
              height: 7px;
              border-radius: var(--uiRadiusFull);
              background: var(--uiTextTertiary);

              &[data-state="queued"],
              &[data-state="running"] {
                background: var(--el-color-primary);
              }
              &[data-state="succeeded"] {
                background: var(--el-color-success);
              }
              &[data-state="failed"] {
                background: var(--el-color-danger);
              }
              &[data-state="unknown"] {
                background: var(--el-color-warning);
              }
            }

            .taskName,
            .taskNodeLink {
              flex: 1;
              min-width: 0;
              overflow: hidden;
              text-overflow: ellipsis;
              white-space: nowrap;
              font-size: 13px;
              font-weight: 500;
              color: var(--el-text-color-primary);
            }

            .taskNodeLink {
              padding: 0;
              border: 0;
              background: transparent;
              font: inherit;
              font-size: 13px;
              font-weight: 500;
              text-align: left;
              cursor: pointer;

              &:hover {
                color: var(--el-color-primary);
              }
            }

            .taskTypeTag {
              flex-shrink: 0;
              padding: 1px var(--uiSpace6);
              border-radius: var(--uiRadiusFull);
              background: var(--uiFillSubtle);
              color: var(--uiTextSecondary);
              font-size: var(--uiFontCaption);
            }

            .taskStateTag {
              flex-shrink: 0;
              padding: 1px var(--uiSpace6);
              border-radius: var(--uiRadiusFull);
              background: var(--uiFillDefault);
              color: var(--uiTextSecondary);
              font-size: var(--uiFontCaption);

              &[data-state="queued"],
              &[data-state="running"] {
                background: var(--el-color-primary-light-9);
                color: var(--el-color-primary);
              }
              &[data-state="succeeded"] {
                background: var(--el-color-success-light-9);
                color: var(--el-color-success);
              }
              &[data-state="failed"] {
                background: var(--el-color-danger-light-9);
                color: var(--el-color-danger);
              }
              &[data-state="unknown"] {
                background: var(--el-color-warning-light-9);
                color: var(--el-color-warning);
              }
            }
          }

          .taskMeta {
            display: flex;
            align-items: center;
            flex-wrap: wrap;
            gap: 6px 12px;
            font-size: 11px;
            color: var(--el-text-color-secondary);

            .taskModel {
              flex: 1 1 auto;
              min-width: 0;
              overflow: hidden;
              text-overflow: ellipsis;
              white-space: nowrap;
            }

            .taskRequestId {
              min-width: 0;
              overflow-wrap: anywhere;
              user-select: text;
              font-family: var(--uiFontMono);
            }

            .taskTime {
              flex-shrink: 0;
              margin-left: auto;
              font-variant-numeric: tabular-nums;
            }
          }

          .taskPrompt {
            margin: 0;
            padding: 6px 8px;
            border-radius: var(--el-border-radius-small);
            background: var(--el-bg-color-overlay);
            color: var(--el-text-color-regular);
            font-size: 12px;
            line-height: 1.5;
            white-space: pre-wrap;
            overflow-wrap: anywhere;
            user-select: text;
          }

          .taskError {
            margin: 0;
            color: var(--el-color-danger);
            font-size: 11px;
            line-height: 1.5;
            white-space: pre-wrap;
            overflow-wrap: anywhere;
            user-select: text;
          }
        }
      }
    }

    .taskPaginationBar {
      display: flex;
      align-items: center;
      justify-content: flex-end;
      flex-shrink: 0;
      padding: var(--uiSpace8) var(--uiSpace12);
      overflow-x: auto;

      :deep(.el-pagination) {
        flex-wrap: wrap;
        justify-content: flex-end;
        row-gap: 4px;
      }
    }
  }
}
</style>
