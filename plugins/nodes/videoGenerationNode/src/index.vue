<template>
  <nodeSkeleton
    v-bind="nodeProps"
    :running="generating || uploading"
    :bottomVisible="node.selected"
    :topVisible="node.selected"
    topWidth="max-content"
    :downloadUrl="previewUrl"
    :downloadName="outputFile?.url.split(/[\\/]/).at(-1)"
    @fullscreen="player?.enterFullscreen()"
    :bottomWidth="660"
    :style="{ width: previewUrl && videoWidth ? `${videoWidth}px` : undefined }">
    <template #topActions>
      <el-button :icon="IconMusic" text :disabled="!outputFile || generating || deleting || uploading || actions?.processing" @click.stop="actions?.open('extractAudio')">提取音轨</el-button>
      <el-button :icon="IconLayersSubtract" text :disabled="!outputFile || generating || deleting || uploading || actions?.processing" @click.stop="actions?.open('separate')">分离音视频</el-button>
      <el-button :icon="IconScissors" text :disabled="!outputFile || generating || deleting || uploading || actions?.processing" @click.stop="actions?.open('trim')">截取片段</el-button>
      <el-button :icon="IconMovie" text :loading="actions?.creatingAnalysis" :disabled="!outputFile || generating || deleting || uploading || actions?.processing || actions?.creatingAnalysis" @click.stop="actions?.createFrameAnalysis()">逐帧拉片</el-button>
      <mediaHistory mediaType="video" :current="outputFile" :disabled="generating || deleting || uploading" @select="outputs.video = { dataType: 'VIDEO', value: $event }" />
      <el-button :icon="IconTransfer" :loading="uploading" :disabled="generating || deleting" text title="替换视频" aria-label="替换视频" @click.stop="fileInput?.click()">替换视频</el-button>
      <input ref="fileInput" type="file" accept="video/*" hidden aria-label="选择替换视频" :disabled="generating || deleting || uploading" @change="replaceOutput" />
    </template>
    <template #topRightActions>
      <el-dropdown trigger="click" placement="bottom-end" :disabled="!player?.ready || player?.capturing || generating || deleting || uploading" @command="player?.captureFrame($event)">
        <el-button :icon="IconPhotoScan" :loading="player?.capturing" :disabled="!player?.ready || player?.capturing || generating || deleting || uploading" text title="截取视频帧" aria-label="截取视频帧" />
        <template #dropdown>
          <el-dropdown-menu>
            <el-dropdown-item command="current" :icon="IconPhotoScan">截取当前帧</el-dropdown-item>
            <el-dropdown-item command="first" :icon="IconPlayerSkipBack">截取首帧</el-dropdown-item>
            <el-dropdown-item command="last" :icon="IconPlayerSkipForward">截取尾帧</el-dropdown-item>
          </el-dropdown-menu>
        </template>
      </el-dropdown>
    </template>
    <div v-loading="generating || uploading" class="videoContent nopan" :class="{ fitted: typeof node.style === 'object' && Boolean(node.style?.height) }" :aria-busy="generating || uploading">
      <videoPlayer
        v-if="previewUrl"
        ref="player"
        :src="previewUrl"
        label="生成视频"
        @loadedmetadata="resizeVideo" />
      <mediaEmpty v-else class="videoEmpty" />
    </div>
    <template #bottom>
      <promptCard>
        <referenceItem
          v-if="refList.length"
          v-model="refList"
          @preview="setReferencePreview"
          @remove="removeReference" />
        <div v-if="frameMode" class="referenceHint">
          {{ selectedMode === "startFrameOptional" ? "仅一张图片时作为尾帧；两张图片按顺序作为首帧、尾帧" : "图片引用按顺序作为首帧、尾帧" }}
        </div>
        <promptInput v-model="data.promptModel" v-model:text="data.prompt" :references="referenceMentions" expandable />
        <div class="promptFooter">
          <modelSelect
            v-model="data.model"
            :models="models"
            :loading="modelsLoading"
            :disabled="generating || deleting"
            placeholder="选择模型"
            ariaLabel="生成模型"
            noDataText="暂无可用视频模型，请登录账号或在「设置 → 模型供应商」添加"
            placement="top-start"
            @visibleChange="(visible) => visible && loadModels().catch((error) => showNodeError(error, '模型读取失败'))">
            <template #prefix><icon-sparkles :size="17" /></template>
          </modelSelect>
          <generationSettings
            v-model:duration="data.duration"
            v-model:resolution="data.resolution"
            v-model:ratio="data.ratio"
            v-model:mode="data.mode"
            v-model:generateAudio="data.generateAudio"
            :model="selectedModel"
            :ratios="selectedModel ? getRatios(selectedModel) : []"
            :disabled="generating || deleting || !selectedModel" />
          <div class="generationActions">
            <mediaPrice v-if="generationInput" :input="{ ...generationInput, mediaType: 'video' }" :supported="selectedModel?.supportsPrice === true || !!selectedModel?.pricing" />
            <el-button
              class="sendButton"
              :icon="generating ? IconPlayerStop : IconArrowUp"
              :disabled="deleting || uploading || (!generating && (!generationPrompt || !selectedModel))"
              :title="generating ? '停止生成' : '生成视频'"
              :aria-label="generating ? '停止生成' : '生成视频'"
              @click="generating ? stopGeneration() : startGeneration().catch((error) => showNodeError(error, '视频生成失败'))" />
          </div>
        </div>
      </promptCard>
    </template>
  </nodeSkeleton>
  <videoActions ref="actions" :file="outputFile" :src="previewUrl" :disabled="generating || deleting || uploading" />
</template>

<script setup lang="ts">
import mediaEmpty from "@coda/canvas/mediaEmpty";
import promptCard from "@coda/canvas/promptCard";
import { computed, nextTick, onMounted, onScopeDispose, ref, watch } from "vue";
import { ElButton, ElLoading, ElDropdown, ElDropdownMenu, ElDropdownItem } from "element-plus";
import { IconCameraAi, IconSparkles, IconArrowUp, IconPlayerStop, IconTransfer, IconMusic, IconLayersSubtract, IconScissors, IconMovie, IconPhotoScan, IconPlayerSkipBack, IconPlayerSkipForward } from "@tabler/icons-vue";
import { defaultDuration, modeEntries, supportsMode, videoDurations, videoFrames, videoRatios, videoResolutions } from "@coda/canvas/video";
import { autoModels, nodeSkeleton, nodeTools, resolveModelChoice, useNode, z, type NodeMediaModel, type NodeVideoRequest, type NodeHandle } from "@coda/nodes-scaffold/runtime";
import { readNodeModelId } from "@coda/node-shared/groupNodeModels";
import modelSelect from "@coda/node-shared/modelSelect";
import { showNodeError } from "@coda/node-shared/showNodeError";
import { useNodeGeneration } from "@coda/node-shared/useNodeGeneration";
import { videoClient } from "@coda/node-shared/canvasMedia";
import { usePendingMediaTask, type PendingMediaTask } from "@coda/node-shared/usePendingMediaTask";
import { useNodeReferences } from "@coda/node-shared/useNodeReferences";
import promptInput from "@coda/node-shared/promptInput";
import videoPlayer from "@coda/node-video/videoPlayer";
import videoActions from "@coda/node-video/videoActions";
import referenceItem from "@coda/node-shared/referenceItem";
import mediaHistory from "@coda/node-shared/mediaHistory";
import mediaPrice from "@coda/node-shared/mediaPrice";
import generationSettings from "./components/generationSettings.vue";

defineOptions({
  inheritAttrs: false,
  icon: IconCameraAi,
  handles: [
    { id: "in", type: "target", dataType: ["IMAGE", "VIDEO", "AUDIO", "STRING"], label: "图片、视频、音频、文本输入" },
    { id: "video", type: "source", dataType: "VIDEO", label: "视频输出" },
  ] satisfies NodeHandle[],
});
const vLoading = ElLoading.directive;
const { id, node, nodeProps, nodeEvent, outputs, files, ai, cardScale, updateNodeInternals, fitMediaWidth } = useNode({
  label: "视频生成",
});
type PromptModel = NonNullable<InstanceType<typeof promptInput>["$props"]["modelValue"]>;
const data = computed(() => node.data as { prompt: string; promptModel: PromptModel; model: string; duration?: number; resolution: string; ratio?: string; mode: string; generateAudio: boolean; pendingTask?: PendingMediaTask });
data.value.prompt ??= "";
data.value.promptModel ??= [];
data.value.model ??= "";
data.value.resolution ??= "";
data.value.mode ??= "";
data.value.generateAudio ??= true;
const { refList, referenceMentions, setReferencePreview, removeReference } = useNodeReferences();
const models = ref<NodeMediaModel[]>([]);
const modelsLoading = ref(false);
const uploading = ref(false);
const fileInput = ref<HTMLInputElement>();
let disposed = false;
const deleting = ref(false);
const player = ref<InstanceType<typeof videoPlayer>>();
const actions = ref<InstanceType<typeof videoActions>>();
const videoWidth = ref(0);
let generationController: AbortController | undefined;
const media = videoClient(ai);
const pendingTask = usePendingMediaTask("video", () => data.value, ai);
const generationState = useNodeGeneration(outputs, stopGeneration);
const { generating } = generationState;
let generation: Promise<void> | undefined;
let modelsRequest: Promise<void> | undefined;
const selectedModel = computed(() => resolveModelChoice(readNodeModelId(data.value.model), models.value));
const selectedMode = computed(() => selectedModel.value?.mode?.find((item) => JSON.stringify(item) === data.value.mode) as NodeVideoRequest["mode"]);
const frameMode = computed(() => ["startEndRequired", "endFrameOptional", "startFrameOptional"].includes(String(selectedMode.value)));
const mediaCounts = computed(() => ({
  image: refList.value.filter((item) => item.dataType === "IMAGE").length,
  video: refList.value.filter((item) => item.dataType === "VIDEO").length,
  audio: refList.value.filter((item) => item.dataType === "AUDIO").length,
}));
const matchingModes = computed(() => getMatchingModes(selectedModel.value));

function getMatchingModes(choice?: NodeMediaModel) {
  return (choice?.mode ?? []).filter(mode => supportsMode(mode, mediaCounts.value, choice?.maxReferences));
}

function getRatios(choice: NodeMediaModel) {
  return videoRatios(choice.ratio ?? choice.imageRatios ?? [], choice.adaptiveRequiresInput, mediaCounts.value);
}

function canUseAdaptiveRatio(choice: NodeMediaModel) {
  const { image, video, audio } = mediaCounts.value;
  return !choice.adaptiveRequiresInput || image + video + audio > 0;
}

function preferredMode(choice: NodeMediaModel, matches: ReturnType<typeof getMatchingModes>) {
  const current = data.value.mode;
  if (matches.some(item => JSON.stringify(item) === current)) return current;
  const modes = choice.mode ?? [];
  const mode = matches.find(Array.isArray) ?? matches.find(item => item === "singleImage")
    ?? matches.find(item => item === "endFrameOptional") ?? matches[0]
    ?? modes.find(item => JSON.stringify(item) === current) ?? modes.find(Array.isArray) ?? modes[0];
  return mode === undefined ? "" : JSON.stringify(mode);
}

// ACT: 引用改变时只替换不适用的模式；普通媒体优先作为参考，避免自动变成首尾帧。
watch([selectedModel, matchingModes, () => data.value.mode], ([choice, matches]) => {
  if (choice) data.value.mode = preferredMode(choice, matches);
}, { flush: "sync" });
// ACT: 参数在节点内归一化，未选中、未挂载底部设置时也可由 Agent 直接生成。
watch([selectedModel, () => data.value.duration, () => data.value.mode, mediaCounts], ([choice]) => {
  if (!choice) return;
  const entries = modeEntries(choice, data.value.mode);
  const durations = videoDurations(entries);
  data.value.duration = defaultDuration(durations, data.value.duration);
  const resolutions = videoResolutions(entries, data.value.duration);
  if (!resolutions.includes(data.value.resolution)) data.value.resolution = resolutions[0] ?? "";
  const ratios = getRatios(choice);
  const validCustomRatio = choice.strictRatios === false
    && (data.value.ratio !== "adaptive" || canUseAdaptiveRatio(choice))
    && /^(?:[1-9]\d{0,3}:[1-9]\d{0,3}|adaptive)$/.test(data.value.ratio ?? "");
  if (data.value.ratio && !validCustomRatio && (!ratios.length || !ratios.includes(data.value.ratio))) data.value.ratio = undefined;
  if (choice.audio !== "optional") data.value.generateAudio = choice.audio === true;
}, { flush: "sync" });
const generationPrompt = computed(() =>
  [
    data.value.prompt.trim(),
    ...refList.value.flatMap((item, index) => (item.dataType === "STRING" && item.value?.trim() ? [`参考 ${index + 1}：\n${item.value.trim()}`] : [])),
  ]
    .filter(Boolean)
    .join("\n\n")
);
const generationInput = computed<Omit<NodeVideoRequest, "directory"> | undefined>(() => {
  const choice = selectedModel.value;
  if (!choice) return;
  const images = refList.value.flatMap(item => item.dataType === "IMAGE" && item.value ? [{ path: item.value.url, mimeType: item.value.mimeType }] : []);
  return {
    modelId: choice.modelId,
    prompt: generationPrompt.value,
    mode: selectedMode.value,
    duration: data.value.duration,
    resolution: data.value.resolution || undefined,
    ratio: data.value.ratio || undefined,
    generateAudio: choice.audio === "optional" ? data.value.generateAudio : choice.audio === true ? true : undefined,
    outputDirectory: `assets/${id}`,
    ...videoFrames(selectedMode.value, images),
    videos: refList.value.flatMap(item => item.dataType === "VIDEO" && item.value ? [{ path: item.value.url, mimeType: item.value.mimeType }] : []),
    audios: refList.value.flatMap(item => item.dataType === "AUDIO" && item.value ? [{ path: item.value.url, mimeType: item.value.mimeType }] : []),
  };
});
const outputFile = computed(() => outputs.value.video?.dataType === "VIDEO" ? outputs.value.video.value : undefined);
const previewUrl = files.useFileUrl(
  outputFile,
  (error) => showNodeError(error, "视频读取失败")
);

onMounted(() => {
  window.addEventListener("coda:plugin-installed", refreshProviderModels);
  window.addEventListener("coda:cloud-site-changed", refreshProviderModels);
  window.addEventListener("coda:linked-models-ready", refreshProviderModels);
  window.addEventListener("coda:providers-updated", refreshProviderModels);
  void loadModels().catch(error => { if (!disposed) showNodeError(error, "模型读取失败"); });
  resumeGeneration();
});
onScopeDispose(() => {
  disposed = true;
  window.removeEventListener("coda:plugin-installed", refreshProviderModels);
  window.removeEventListener("coda:cloud-site-changed", refreshProviderModels);
  window.removeEventListener("coda:linked-models-ready", refreshProviderModels);
  window.removeEventListener("coda:providers-updated", refreshProviderModels);
  generationController?.abort();
});

async function refreshProviderModels(event: Event) {
  if (event.type === "coda:plugin-installed" && (event as CustomEvent<{ type?: string }>).detail?.type !== "provider") return;
  try {
    await generation;
    if (!disposed && !deleting.value) await loadModels();
  } catch (error) {
    if (!disposed) showNodeError(error, "模型读取失败");
  }
}

async function replaceOutput(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file || generating.value || deleting.value || uploading.value || disposed) return;
  if (!file.type.startsWith("video/")) return void showNodeError("请选择视频文件", "视频替换失败");
  if (!file.size || file.size > 100 * 1024 * 1024) return void showNodeError("视频不能为空且不能超过 100 MB", "视频替换失败");
  uploading.value = true;
  try {
    const workspace = files.getWorkspaceFiles();
    const url = await files.uploadFile(file);
    if (disposed) {
      await workspace.remove(url);
      return;
    }
    // ACT: 保留历史输出文件，避免破坏撤销记录和复制节点的引用。
    outputs.value.video = { dataType: "VIDEO", value: { url, mimeType: file.type } };
  } catch (error) {
    showNodeError(error, "视频替换失败");
  } finally {
    uploading.value = false;
  }
}

function loadModels() {
  if (modelsRequest) return modelsRequest;
  modelsLoading.value = true;
  modelsRequest = media.listModels().then((items) => {
    if (disposed || generating.value || deleting.value) return;
    models.value = items.filter((item) => item.type === "video");
    // ACT: 只给空配置选默认模型，保留暂时不可用的旧选择及其参数。
    if (!data.value.model) {
      const first = autoModels(models.value)[0];
      data.value.model = first ? first.modelId : "";
    }
  }).finally(() => {
    modelsLoading.value = false;
    modelsRequest = undefined;
  });
  return modelsRequest;
}

async function startGeneration() {
  const choice = selectedModel.value;
  const input = generationInput.value;
  if (generating.value) throw new Error("视频正在生成，请等待完成");
  if (uploading.value) throw new Error("视频正在替换，请等待完成");
  if (deleting.value) throw new Error("节点正在删除");
  if (!choice || !input) throw new Error("请先选择视频模型");
  if (!generationPrompt.value) throw new Error("请输入生成提示词");
  if (refList.value.some(item => item.value === undefined)) throw new Error("引用节点暂无内容，请先补充引用内容");
  if (choice.mode?.length && !matchingModes.value.length) throw new Error("当前模型没有适合这些参考素材的生成模式，请更换模型或调整引用");
  const workspace = files.getWorkspaceFiles();
  const controller = new AbortController();
  generationController = controller;
  // 工具立即返回，任务由节点持有；停止时取消，卸载只停止跟踪，重新打开节点后续查。
  generation = generationState.run(() => workspace
    .list()
    .then(({ directory }) => {
      controller.signal.throwIfAborted();
      const task = pendingTask.begin(directory, input.modelId, input.prompt);
      return pendingTask.track(task, controller.signal, async () => applyResult(await media.submit(task, input, controller.signal)));
    }))
    .catch((error) => showNodeError(error, "视频生成失败"))
    .finally(() => {
      if (generationController === controller) generationController = undefined;
    });
  return { status: "generating" };
}

function applyResult([result]: { path: string; mimeType: string }[]) {
  if (!result) throw new Error("供应商未返回视频");
  outputs.value.video = { dataType: "VIDEO", value: { url: result.path, mimeType: result.mimeType } };
}

function resumeGeneration() {
  const task = pendingTask.current();
  if (!task || generating.value || disposed) return;
  const controller = new AbortController();
  generationController = controller;
  generation = generationState.run(() => pendingTask.track(task, controller.signal, async () => applyResult(await media.resume(task, controller.signal))))
    .catch((error) => showNodeError(error, "视频生成失败"))
    .finally(() => {
      if (generationController === controller) generationController = undefined;
    });
}

function stopGeneration() {
  pendingTask.stop();
  generationController?.abort();
}

// 副本不继承进行中的任务，避免两个节点续查同一任务。
nodeEvent.on("copy", () => ({ pendingTask: undefined }));
nodeEvent.on("togglePlayback", () => void player.value?.togglePlayback());
nodeEvent.on("save", (reason) => {
  if (reason === "reload" && (generating.value || uploading.value || deleting.value)) throw new Error("视频处理中，请完成后再刷新节点");
});
nodeEvent.on("delete", async () => {
  if (uploading.value) throw new Error("视频正在替换，请稍后删除节点");
  deleting.value = true;
  stopGeneration();
  try {
    await generation;
    await files.removeNodeFiles();
  } finally {
    deleting.value = false;
  }
});

async function resizeVideo(event: Event) {
  const video = event.currentTarget as HTMLVideoElement;
  if (!video.videoWidth || !video.videoHeight) return;
  videoWidth.value = fitMediaWidth(video, video.videoWidth / video.videoHeight, 180 * cardScale.value) ?? 0;
  await nextTick();
  updateNodeInternals();
}

function getConfig() {
  return {
    config: {
      modelId: selectedModel.value?.modelId ?? "",
      duration: data.value.duration,
      resolution: data.value.resolution,
      ratio: data.value.ratio || undefined,
      mode: selectedMode.value,
      generateAudio: generationInput.value?.generateAudio,
    },
    models: models.value,
    matchingModes: matchingModes.value,
  };
}

nodeTools.register({
  name: "getConfig",
  description: "读取此视频生成节点的当前配置、可选视频模型能力及适合当前引用的模式，不含密钥；时长与分辨率须符合 durationResolutionMap（条目带 modes 时仅适用于这些生成方式），ratio 可选且须符合模型声明比例（非严格模式允许 W:H 或 adaptive）",
  parameters: z.object({}),
  async execute(_args, { signal }) {
    signal?.throwIfAborted();
    await loadModels();
    signal?.throwIfAborted();
    return getConfig();
  },
});

nodeTools.register({
  name: "setConfig",
  description: "修改此视频生成节点的模型、时长、分辨率、画面比例、模式或声音；先用 getConfig 查询能力，modelId 必须来自当前目录；mode 使用返回的原始字符串或数组，须匹配当前引用；ratio 传空字符串可恢复默认；不修改提示词、不启动生成",
  parameters: z.object({
    modelId: z.string().min(1).optional(),
    duration: z.number().positive().optional(),
    resolution: z.string().min(1).optional(),
    ratio: z.string().optional(),
    mode: z.union([z.string().min(1), z.array(z.string().min(1)).min(1)]).optional(),
    generateAudio: z.boolean().optional(),
  }),
  async execute(args, { signal }) {
    signal?.throwIfAborted();
    if (generating.value || deleting.value) throw new Error("节点正在生成或删除，请稍后修改配置");
    await loadModels();
    signal?.throwIfAborted();
    if (generating.value || deleting.value) throw new Error("节点正在生成或删除，请稍后修改配置");
    const choice = args.modelId === undefined ? selectedModel.value
      : resolveModelChoice(args.modelId, models.value);
    if (!choice) throw new Error("请选择 getConfig 返回的有效视频模型");
    const ratios = getRatios(choice);
    if (args.ratio !== undefined && args.ratio !== "") {
      if (args.ratio === "adaptive" && !canUseAdaptiveRatio(choice)) {
        throw new Error("当前模型仅在已连接参考素材时支持 adaptive 画面比例");
      }
      const validFormat = /^(?:[1-9]\d{0,3}:[1-9]\d{0,3}|adaptive)$/.test(args.ratio);
      if (choice.strictRatios !== false) {
        if (!ratios.length) throw new Error("当前模型未声明可用的画面比例");
        if (!ratios.includes(args.ratio)) throw new Error(`当前模型不支持画面比例 ${args.ratio}，可选：${ratios.join("、")}`);
      } else if (!validFormat && !ratios.includes(args.ratio)) {
        throw new Error(`画面比例格式无效：${args.ratio}，请使用 W:H（如 16:9）或 adaptive`);
      }
    }
    const matches = getMatchingModes(choice);
    const mode = args.mode === undefined ? preferredMode(choice, matches) : JSON.stringify(args.mode);
    if (args.mode !== undefined && !matches.some(item => JSON.stringify(item) === mode)) {
      throw new Error("所选模式不受当前模型支持或不适用于当前引用，请根据模型能力及已连接素材选择");
    }
    const entries = modeEntries(choice, mode);
    const durations = videoDurations(entries);
    if (args.duration !== undefined && !durations.includes(args.duration)) throw new Error(`当前模型与生成方式不支持时长 ${args.duration}，可选：${durations.join("、")}`);
    const duration = args.duration ?? defaultDuration(durations, data.value.duration);
    const resolutions = videoResolutions(entries, duration);
    if (args.resolution !== undefined && !resolutions.includes(args.resolution)) throw new Error(`当前时长不支持分辨率 ${args.resolution}，可选：${resolutions.join("、")}`);
    const resolution = args.resolution ?? (resolutions.includes(data.value.resolution) ? data.value.resolution : resolutions[0] ?? "");
    if (args.generateAudio !== undefined && choice.audio !== "optional" && (choice.audio !== true || !args.generateAudio)) throw new Error("当前模型不支持切换声音，请查看 getConfig 返回的 audio 能力");
    data.value.model = choice.modelId;
    data.value.mode = mode;
    data.value.duration = duration;
    data.value.resolution = resolution;
    if (args.ratio !== undefined) data.value.ratio = args.ratio || undefined;
    if (args.generateAudio !== undefined) data.value.generateAudio = args.generateAudio;
    return getConfig();
  },
});

nodeTools.register({
  name: "setPrompt",
  description: "修改此节点的视频生成提示词，支持 {{ref 1}} 等参考标记；只修改提示词，不启动生成",
  parameters: z.object({ prompt: z.string() }),
  execute({ prompt: value }) {
    if (deleting.value) throw new Error("节点正在删除，请稍后修改");
    data.value.prompt = value;
    data.value.promptModel = value.split("\n").map((text) => [{ type: "Write", text }]);
    return { prompt: value };
  },
});

nodeTools.register({
  name: "generateVideo",
  description: "启动此节点的后台视频生成，使用当前提示词、模型、模式、时长、分辨率、画面比例和参考素材；立即返回已开始，用 getGenerationStatus 查询完成结果，cancelGeneration 停止生成",
  parameters: z.object({}),
  execute(_args, { signal }) {
    signal?.throwIfAborted();
    return startGeneration();
  },
});
</script>

<style scoped lang="scss">
.videoContent {
  position: relative;
  flex: 1;
  display: grid;
  grid-template: minmax(0, 1fr) / minmax(0, 1fr);
  place-items: center;
  min-height: calc(144px * var(--nodeCardScale, 1));
  overflow: hidden;
  border-radius: var(--uiRadiusSm);

  // 手动调整过尺寸的卡片：播放器铺满卡片内的可用区域（自身按比例完整显示），空态图标随卡片大小缩放。
  &.fitted {
    container-type: size;
    place-items: stretch;

    :deep(.videoPlayer) { width: 100%; height: 100%; }
    .videoEmpty { min-height: 0; }
    .videoEmpty :deep(svg) { width: clamp(var(--uiSpace32), 30cqmin, 96px); height: auto; }
  }

  :deep(.el-loading-mask) {
    pointer-events: none;
  }

}
</style>
