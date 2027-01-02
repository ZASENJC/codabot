<template>
  <nodeSkeleton
    v-bind="nodeProps"
    :running="generating || uploading || editor?.busy || lighting?.generating || multiAngle?.generating || gridSplit?.splitting || panorama?.busy"
    :bottomVisible="node.selected"
    :topVisible="node.selected"
    topWidth="max-content"
    :downloadUrl="previewUrl"
    :downloadName="outputFile?.url.split(/[\\/]/).at(-1)"
    @fullscreen="openFullscreenEditor"
    :bottomWidth="660"
    :style="{ width: (previewUrl || inpaintGuideUrl) && imageWidth ? `${imageWidth}px` : undefined }">
    <template v-if="editor?.mode" #top><div ref="paintToolbar" /></template>
    <template #topActions>
      <el-button class="panoramaButton" :icon="IconPanoramaHorizontal" :disabled="generating || deleting || uploading || editor?.busy || lighting?.generating || multiAngle?.generating || gridSplit?.splitting || panorama?.busy || !previewUrl" text title="全景图" aria-label="全景图" @click.stop="panorama?.open($event)">全景图<icon-chevron-down class="menuChevron" :size="14" /></el-button>
      <el-button :icon="IconBrush" :disabled="generating || deleting || uploading || lighting?.generating || multiAngle?.generating || panorama?.busy || !previewUrl || gridSplit?.splitting" text title="局部重绘" aria-label="局部重绘" @click.stop="startEditor('inpaint')">局部重绘</el-button>
      <el-button :icon="IconSun" :disabled="generating || deleting || uploading || lighting?.generating || multiAngle?.generating || panorama?.busy || !previewUrl || gridSplit?.splitting" text title="打光" aria-label="打光" @click.stop="openLighting">打光</el-button>
      <el-button :icon="IconCameraRotate" :disabled="generating || deleting || uploading || lighting?.generating || multiAngle?.generating || panorama?.busy || !previewUrl || gridSplit?.splitting" text title="多角度" aria-label="多角度" @click.stop="openMultiAngle">多角度</el-button>
      <el-button :icon="IconLayoutGrid" :disabled="generating || deleting || uploading || lighting?.generating || multiAngle?.generating || panorama?.busy || !previewUrl" :loading="gridSplit?.splitting" text title="宫格切分" aria-label="宫格切分" @click.stop="gridSplit?.open($event)">宫格切分</el-button>
      <mediaHistory mediaType="image" :current="outputFile" :disabled="generating || deleting || uploading || lighting?.generating || multiAngle?.generating || panorama?.busy" @select="outputs.image = { dataType: 'IMAGE', value: $event }" />
      <el-button :icon="IconTransfer" :loading="uploading" :disabled="generating || deleting || lighting?.generating || multiAngle?.generating || panorama?.busy" text title="替换图片" aria-label="替换图片" @click.stop="fileInput?.click()">替换图片</el-button>
      <input ref="fileInput" type="file" accept="image/*" hidden aria-label="选择替换图片" :disabled="generating || deleting || uploading || lighting?.generating || multiAngle?.generating || panorama?.busy" @change="replaceOutput" />
    </template>
    <template #topRightActions>
      <el-button :icon="IconPencil" :disabled="generating || deleting || uploading || lighting?.generating || multiAngle?.generating || panorama?.busy || !previewUrl || gridSplit?.splitting" text title="标记" aria-label="标记" @click.stop="startEditor('mark')" />
    </template>
    <div v-loading="generating || uploading" class="imageContent nopan" :class="{ fitted: typeof node.style === 'object' && Boolean(node.style?.height) }" :aria-busy="generating || uploading">
      <imageEditor
        v-if="previewUrl"
        ref="editor"
        :src="previewUrl"
        :toolbarTarget="paintToolbar"
        :disabled="generating || deleting || uploading || lighting?.generating || multiAngle?.generating || panorama?.busy"
        alt="生成图片"
        @load="resizeImage"
        @error="showNodeError('无法预览该图片', '图片预览失败')" />
      <div v-else-if="inpaintGuideUrl" class="inpaintGuide">
        <img :src="inpaintGuideUrl" alt="局部重绘标注图" draggable="false" @load="resizeImage" @error="showNodeError('无法读取重绘标注图', '重绘标注读取失败')" />
        <span>红色标注为重绘区域</span>
      </div>
      <div v-else class="imageEmpty" role="img" aria-label="暂无生成图片">
        <icon-photo-ai :size="48" stroke="1.25" aria-hidden="true" />
      </div>
    </div>
    <template v-if="editor?.mode !== 'mark'" #bottom>
      <div v-if="lightingVisible" ref="lightingTarget" />
      <div v-else-if="multiAngleVisible" ref="multiAngleTarget" />
      <el-card v-else class="promptCard" shadow="never" :bodyStyle="{ padding: '14px 16px 12px' }">
        <el-button v-if="inpaintGuideUrl && editor?.mode !== 'inpaint'" class="inpaintInfo" text :icon="IconBrush" @click="inpaintPreviewVisible = true">查看重绘标注</el-button>
        <referenceItem
          v-if="refList.length"
          v-model="refList"
          @preview="setReferencePreview"
          @remove="removeReference" />
        <promptInput v-if="editor?.mode === 'inpaint'" v-model="data.inpaintPromptModel" v-model:text="data.inpaintPrompt" :references="referenceMentions" expandable />
        <promptInput v-else v-model="data.promptModel" v-model:text="data.prompt" :references="referenceMentions" expandable />
        <div class="promptFooter">
          <modelSelect
            v-if="editor?.mode !== 'inpaint'"
            v-model="data.model"
            :models="models"
            :loading="modelsLoading"
            :disabled="generating || deleting"
            placeholder="选择模型"
            ariaLabel="生成模型"
            noDataText="暂无可用图片模型，请登录账号或在「设置 → 模型供应商」添加"
            placement="top-start"
            @visibleChange="(visible) => visible && loadModels().catch((error) => showNodeError(error, '模型读取失败'))">
            <template #prefix><icon-sparkles :size="17" /></template>
          </modelSelect>
          <generationSettings
            v-if="editor?.mode !== 'inpaint'"
            v-model:size="data.size"
            v-model:ratio="data.ratio"
            :sizes="sizeOptions"
            :ratios="ratioOptions"
            :disabled="generating || deleting || !selectedModel" />
          <el-button v-if="editor?.mode === 'inpaint'" class="confirmButton inkPrimaryButton" :icon="IconCheck" :loading="editor.busy" :disabled="deleting || uploading || !generationPrompt" @click="confirmInpaint().catch(error => showNodeError(error, '重绘节点创建失败'))">确认</el-button>
          <div v-else class="generationActions">
            <mediaPrice v-if="priceInput" :input="{ ...priceInput, mediaType: 'image' }" :supported="selectedModel?.supportsPrice === true || !!selectedModel?.pricing" />
            <el-button
              class="sendButton"
              :icon="generating ? IconPlayerStop : IconArrowUp"
              :disabled="deleting || uploading || (!generating && (editor?.busy || !generationPrompt || !selectedModel))"
              :title="generating ? '停止生成' : '生成图片'"
              :aria-label="generating ? '停止生成' : '生成图片'"
              @click="generating ? stopGeneration() : startGeneration().catch((error) => showNodeError(error, '图片生成失败'))" />
          </div>
        </div>
      </el-card>
    </template>
  </nodeSkeleton>
  <imageLighting v-if="lightingVisible" ref="lighting" :src="previewUrl" :source="outputFile" :target="lightingTarget" :disabled="generating || deleting || uploading || gridSplit?.splitting" @close="lightingVisible = false" />
  <imageMultiAngle v-if="multiAngleVisible" ref="multiAngle" :src="previewUrl" :source="outputFile" :target="multiAngleTarget" :disabled="generating || deleting || uploading || gridSplit?.splitting" @close="multiAngleVisible = false" />
  <imagePanorama ref="panorama" :src="previewUrl" :source="outputFile" :disabled="generating || deleting || uploading || editor?.busy || lighting?.generating || multiAngle?.generating || gridSplit?.splitting" @open="openPanorama" />
  <imageGridSplit ref="gridSplit" :src="previewUrl" :disabled="generating || deleting || uploading || lighting?.generating || multiAngle?.generating || panorama?.busy" :active="node.selected" />
  <el-image-viewer v-if="inpaintPreviewVisible && inpaintGuideUrl" :urlList="[inpaintGuideUrl]" teleported @close="inpaintPreviewVisible = false" />
  <el-image-viewer
    v-if="previewVisible && previewUrl"
    :urlList="[previewUrl]"
    teleported
    @close="previewVisible = false" />
</template>

<script setup lang="ts">
import { computed, inject, nextTick, onMounted, onScopeDispose, ref, watch } from "vue";
import { ElButton, ElCard, ElLoading, ElImageViewer } from "element-plus";
import { IconCheck, IconPhotoAi, IconSparkles, IconArrowUp, IconPlayerStop, IconTransfer, IconLayoutGrid, IconBrush, IconPencil, IconSun, IconCameraRotate, IconPanoramaHorizontal, IconChevronDown } from "@tabler/icons-vue";
import { autoModels, nodeSkeleton, nodeTools, resolveModelChoice, useNode, z, type NodeMediaModel, type NodeImageRequest, type NodeHandle } from "@coda/nodes-scaffold/runtime";
import { readNodeModelId } from "@coda/node-shared/groupNodeModels";
import { defaultImageRatio, defaultImageSize, imageRatios } from "@coda/canvas/image";
import modelSelect from "@coda/node-shared/modelSelect";
import { showNodeError } from "@coda/node-shared/showNodeError";
import { useNodeGeneration } from "@coda/node-shared/useNodeGeneration";
import { usePendingMediaTask, type PendingMediaTask } from "@coda/node-shared/usePendingMediaTask";
import { useNodeReferences } from "@coda/node-shared/useNodeReferences";
import promptInput from "@coda/node-shared/promptInput";
import referenceItem from "@coda/node-shared/referenceItem";
import mediaHistory from "@coda/node-shared/mediaHistory";
import mediaPrice from "@coda/node-shared/mediaPrice";
import imageGridSplit from "@coda/node-image/imageGridSplit";
import imageEditor from "@coda/node-image/imageEditor";
import { buildInpaintRequest, useImageInpaint, type ImageInpaint } from "@coda/node-image/imageInpaint";
import imageLighting from "@coda/node-image/imageLighting";
import imagePanorama from "@coda/node-image/imagePanorama";
import imageMultiAngle from "@coda/node-image/imageMultiAngle";
import { nearestRatio } from "@coda/node-image/nearestRatio";
import generationSettings from "./components/generationSettings.vue";

defineOptions({
  inheritAttrs: false,
  icon: IconPhotoAi,
  handles: [
    { id: "in", type: "target", dataType: ["IMAGE", "STRING"], label: "图片、文本输入" },
    { id: "image", type: "source", dataType: "IMAGE", label: "图片输出" },
  ] satisfies NodeHandle[],
});
const vLoading = ElLoading.directive;
const { id, node, nodeProps, nodeEvent, outputs, files, ai, updateNodeInternals, fitMediaWidth } = useNode({
  label: "图片生成",
});
type PromptModel = NonNullable<InstanceType<typeof promptInput>["$props"]["modelValue"]>;
const data = computed(() => node.data as { prompt: string; promptModel: PromptModel; inpaintPrompt: string; inpaintPromptModel: PromptModel; model: string; size: string; ratio: string; inpaint?: ImageInpaint; pendingTask?: PendingMediaTask });
data.value.prompt ??= "";
data.value.promptModel ??= [];
data.value.inpaintPrompt ??= "";
data.value.inpaintPromptModel ??= [];
data.value.model ??= "";
data.value.size ??= "";
data.value.ratio ??= "16:9";
const { refList, referenceMentions, setReferencePreview, removeReference } = useNodeReferences();
const models = ref<NodeMediaModel[]>([]);
const modelsLoading = ref(false);
const uploading = ref(false);
const fileInput = ref<HTMLInputElement>();
const gridSplit = ref<InstanceType<typeof imageGridSplit>>();
const editor = ref<InstanceType<typeof imageEditor>>();
const generateInpaint = useImageInpaint();
const paintToolbar = ref<HTMLElement>();
const lighting = ref<InstanceType<typeof imageLighting>>();
const lightingTarget = ref<HTMLElement>();
const lightingVisible = ref(false);
const multiAngle = ref<InstanceType<typeof imageMultiAngle>>();
const multiAngleTarget = ref<HTMLElement>();
const multiAngleVisible = ref(false);
const panorama = ref<InstanceType<typeof imagePanorama>>();
let disposed = false;
const deleting = ref(false);
const previewVisible = ref(false);
const inpaintPreviewVisible = ref(false);
const imageWidth = ref(0);
const openImageEditor = inject<((request: { src: string; title?: string; sourcePath?: string; nodeId?: string; label?: string }) => void) | undefined>("openImageEditor", undefined);

function openFullscreenEditor() {
  if (!previewUrl.value) return;
  if (openImageEditor) {
    openImageEditor({
      src: previewUrl.value,
      title: String(node.data.label || "图片生成"),
      sourcePath: outputFile.value?.url,
      nodeId: node.id,
      label: String(node.data.label || "图片生成"),
    });
    return;
  }
  previewVisible.value = true;
}
let generationController: AbortController | undefined;
const pendingTask = usePendingMediaTask("image", () => data.value, ai);
const generationState = useNodeGeneration(outputs, stopGeneration);
const { generating } = generationState;
let generation: Promise<void> | undefined;
let modelsRequest: Promise<void> | undefined;
const selectedModel = computed(() => resolveModelChoice(readNodeModelId(data.value.model), models.value));
const sizeOptions = computed(() => selectedModel.value?.imageSizes ?? []);
const ratioOptions = computed(() => imageRatios(selectedModel.value?.imageRatios ?? [], data.value.size));
watch(
  selectedModel,
  (choice) => {
    if (!choice) return;
    data.value.size = defaultImageSize(sizeOptions.value, data.value.size);
    data.value.ratio = fitRatio(ratioOptions.value);
  },
  { flush: "sync" }
);
// 像素尺寸已经决定比例，不能同时发送与它冲突的独立比例。型号暂时不在目录里时保留所选比例。
watch(ratioOptions, ratios => { if (selectedModel.value) data.value.ratio = fitRatio(ratios); }, { flush: "sync" });

// 重绘结果要铺回原图，型号没有原图的比例时取形状最接近的，其他情况用默认比例。
function fitRatio(ratios: string[]) {
  const { ratio, inpaint } = data.value;
  if (!inpaint || !ratios.length || ratios.includes(ratio)) return defaultImageRatio(ratios, ratio);
  const [width = 0, height = 0] = ratio.split(":").map(Number);
  return nearestRatio(width / height, ratios);
}
const generationPrompt = computed(() =>
  [
    (editor.value?.mode === "inpaint" ? data.value.inpaintPrompt : data.value.prompt).trim(),
    ...refList.value.flatMap((item, index) => (item.dataType === "STRING" && item.value?.trim() ? [`参考 ${index + 1}：\n${item.value.trim()}`] : [])),
  ]
    .filter(Boolean)
    .join("\n\n")
);
const generationInput = computed<Omit<NodeImageRequest, "directory"> | undefined>(() => {
  const choice = selectedModel.value;
  if (!choice) return;
  const inpaint = data.value.inpaint;
  const references = refList.value.filter(item => !inpaint || item.dataType !== "IMAGE" || item.value?.url !== inpaint.source);
  const input = {
    modelId: choice.modelId,
    prompt: generationPrompt.value,
    size: choice.imageSizes?.includes(data.value.size) ? data.value.size : undefined,
    ratio: ratioOptions.value.includes(data.value.ratio) ? data.value.ratio : undefined,
    outputDirectory: `assets/${id}`,
    images: references.flatMap(item => item.dataType === "IMAGE" && item.value ? [{ path: item.value.url, mimeType: item.value.mimeType }] : []),
  };
  if (inpaint) {
    let imageIndex = 3 + (inpaint.images?.length ?? 0);
    const mapping = refList.value.flatMap((item, index) => item.dataType === "IMAGE" && item.value
      ? [`参考 ${index + 1} / {{ref ${index + 1}}} 对应第 ${item.value.url === inpaint.source ? 1 : imageIndex++} 张图`] : []);
    if (mapping.length) input.prompt += `\n当前节点参考编号对应关系：${mapping.join("；")}。`;
  }
  return input;
});
const priceInput = computed(() => {
  const input = generationInput.value;
  const inpaint = data.value.inpaint;
  if (!input || inpaint && !Array.isArray(inpaint.images)) return;
  return inpaint ? buildInpaintRequest(input, inpaint) : input;
});
const outputFile = computed(() => outputs.value.image?.dataType === "IMAGE" ? outputs.value.image.value : undefined);
const inpaintGuideUrl = files.useFileUrl(
  () => data.value.inpaint?.guide ? { url: data.value.inpaint.guide, mimeType: "image/png" } : undefined,
  error => showNodeError(error, "重绘标注读取失败")
);
const previewUrl = files.useFileUrl(
  outputFile,
  (error) => showNodeError(error, "图片读取失败")
);

onMounted(() => {
  window.addEventListener("coda:plugin-installed", refreshProviderModels);
  window.addEventListener("coda:cloud-site-changed", refreshProviderModels);
  window.addEventListener("coda:linked-models-ready", refreshProviderModels);
  void loadModels().catch(error => { if (!disposed) showNodeError(error, "模型读取失败"); });
  resumeGeneration();
});
onScopeDispose(() => {
  disposed = true;
  window.removeEventListener("coda:plugin-installed", refreshProviderModels);
  window.removeEventListener("coda:cloud-site-changed", refreshProviderModels);
  window.removeEventListener("coda:linked-models-ready", refreshProviderModels);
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
  if (!file || generating.value || deleting.value || uploading.value || lighting.value?.generating || multiAngle.value?.generating || panorama.value?.busy || disposed) return;
  if (!file.type.startsWith("image/")) return void showNodeError("请选择图片文件", "图片替换失败");
  if (!file.size || file.size > 100 * 1024 * 1024) return void showNodeError("图片不能为空且不能超过 100 MB", "图片替换失败");
  uploading.value = true;
  try {
    const workspace = files.getWorkspaceFiles();
    const url = await files.uploadFile(file);
    if (disposed) {
      await workspace.remove(url);
      return;
    }
    // ACT: 保留历史输出文件，避免破坏撤销记录和复制节点的引用。
    outputs.value.image = { dataType: "IMAGE", value: { url, mimeType: file.type } };
  } catch (error) {
    showNodeError(error, "图片替换失败");
  } finally {
    uploading.value = false;
  }
}

function loadModels() {
  if (modelsRequest) return modelsRequest;
  modelsLoading.value = true;
  modelsRequest = ai.getMediaModels().then((items) => {
    if (disposed || generating.value || deleting.value) return;
    models.value = items.filter((item) => item.type === "image");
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

async function confirmInpaint() {
  const inpaintEditor = editor.value;
  if (!inpaintEditor || inpaintEditor.mode !== "inpaint") throw new Error("请先进入局部重绘");
  if (inpaintEditor.busy || generating.value || deleting.value || uploading.value) return;
  if (!generationPrompt.value) throw new Error("请输入重绘提示词");
  if (refList.value.some(item => item.value === undefined)) throw new Error("引用节点暂无内容，请先补充引用内容");
  let prompt = generationPrompt.value.replace(/\{\{ref (\d+)\}\}/g, "重绘参考 $1").replace(/^参考 (\d+)：/gm, "重绘参考 $1：");
  const images = refList.value.flatMap(item => item.dataType === "IMAGE" && item.value ? [{ path: item.value.url, mimeType: item.value.mimeType }] : []);
  const imageReferences = refList.value.flatMap((item, index) => item.dataType === "IMAGE" && item.value ? [index + 1] : []);
  if (imageReferences.length) prompt += `\n重绘参考编号对应关系（前两张为原图和区域引导图）：${imageReferences.map((reference, index) => `重绘参考 ${reference} 对应第 ${index + 3} 张图`).join("；")}。`;
  await inpaintEditor.createInpaint({ prompt, images }, new AbortController().signal);
}

async function startGeneration() {
  const input = generationInput.value;
  if (generating.value) throw new Error("图片正在生成，请等待完成");
  if (panorama.value?.visible) throw new Error("请先关闭全景图，再启动图片生成");
  if (uploading.value) throw new Error("图片正在替换，请等待完成");
  if (deleting.value) throw new Error("节点正在删除");
  if (lightingVisible.value) throw new Error("请先退出打光，再启动图片生成");
  if (multiAngleVisible.value) throw new Error("请先退出多角度，再启动图片生成");
  if (editor.value?.busy || editor.value?.mode === "mark") throw new Error("请先完成图片标记");
  if (editor.value?.mode === "inpaint") throw new Error("请先确认局部重绘，再到子节点生成");
  if (!generationPrompt.value) throw new Error("请输入生成提示词");
  const references = refList.value.filter(item => !data.value.inpaint || item.dataType !== "IMAGE" || item.value?.url !== data.value.inpaint.source);
  if (references.some(item => item.value === undefined)) throw new Error("引用节点暂无内容，请先补充引用内容");
  if (!input) throw new Error("请先选择图片模型");
  const workspace = files.getWorkspaceFiles();
  const controller = new AbortController();
  const inpaintData = data.value.inpaint;
  generationController = controller;
  // 工具立即返回，任务由节点持有；停止时取消，卸载只停止跟踪，重新打开节点后续查。
  // ACT: 局部重绘还需本地合成，卸载时仍取消，不做续查。
  generation = generationState.run(() => workspace.list()
    .then(({ directory }) => {
      controller.signal.throwIfAborted();
      if (inpaintData) return generateInpaint({ ...input, directory }, inpaintData, controller.signal).then(result => {
        controller.signal.throwIfAborted();
        applyResult(result);
      });
      const task = pendingTask.begin(directory, input.modelId, input.prompt);
      return pendingTask.track(task, controller.signal, async () => applyResult(await ai.generateImage({ ...input, directory }, controller.signal, task.requestId)));
    }))
    .catch((error) => showNodeError(error, "图片生成失败"))
    .finally(() => {
      if (generationController === controller) generationController = undefined;
    });
  return { status: "generating" };
}

function applyResult([result]: { path: string; mimeType: string }[]) {
  if (!result) throw new Error("供应商未返回图片");
  outputs.value.image = { dataType: "IMAGE", value: { url: result.path, mimeType: result.mimeType } };
}

function resumeGeneration() {
  const task = pendingTask.current();
  if (!task || generating.value || disposed) return;
  const controller = new AbortController();
  generationController = controller;
  generation = generationState.run(() => pendingTask.track(task, controller.signal, async () => applyResult(await ai.resumeMedia("image", task, controller.signal))))
    .catch((error) => showNodeError(error, "图片生成失败"))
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
nodeEvent.on("save", (reason) => {
  if (reason === "reload" && (generating.value || uploading.value || deleting.value || editor.value?.busy || lighting.value?.generating || multiAngle.value?.generating || panorama.value?.busy)) throw new Error("图片处理中，请完成后再刷新节点");
});
nodeEvent.on("delete", async () => {
  if (uploading.value || lighting.value?.generating || multiAngle.value?.generating || panorama.value?.busy || (editor.value?.busy && !generating.value)) throw new Error("图片处理中，请稍后删除节点");
  deleting.value = true;
  stopGeneration();
  try {
    await generation;
    await files.removeNodeFiles();
  } finally {
    deleting.value = false;
  }
});

async function resizeImage(event: Event) {
  const image = event.currentTarget as HTMLImageElement;
  if (!image.naturalWidth || !image.naturalHeight) return;
  imageWidth.value = fitMediaWidth(image, image.naturalWidth / image.naturalHeight) ?? 0;
  await nextTick();
  updateNodeInternals();
}

function openPanorama() {
  editor.value?.cancel();
  lightingVisible.value = false;
  multiAngleVisible.value = false;
}

function openLighting() {
  if (generating.value || deleting.value || uploading.value || editor.value?.busy || lighting.value?.generating || multiAngle.value?.generating || panorama.value?.busy || gridSplit.value?.splitting || !previewUrl.value) return;
  editor.value?.cancel();
  multiAngleVisible.value = false;
  lightingVisible.value = true;
}

function openMultiAngle() {
  if (generating.value || deleting.value || uploading.value || editor.value?.busy || lighting.value?.generating || multiAngle.value?.generating || panorama.value?.busy || gridSplit.value?.splitting || !previewUrl.value) return;
  editor.value?.cancel();
  lightingVisible.value = false;
  multiAngleVisible.value = true;
}

function startEditor(mode: "inpaint" | "mark") {
  if (generating.value || deleting.value || uploading.value || editor.value?.busy || lighting.value?.generating || multiAngle.value?.generating || panorama.value?.busy || gridSplit.value?.splitting) return;
  lightingVisible.value = false;
  multiAngleVisible.value = false;
  editor.value?.start(mode);
}

function getConfig() {
  return {
    config: {
      modelId: selectedModel.value?.modelId ?? "",
      size: data.value.size,
      ratio: data.value.ratio,
    },
    models: models.value,
  };
}

nodeTools.register({
  name: "getConfig",
  description: "读取此图片生成节点的当前模型、分辨率、比例及可选图片模型能力，不含密钥；未声明分辨率或比例时不发送对应参数",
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
  description: "修改此图片生成节点的模型、分辨率或比例；先用 getConfig 查询可选能力，modelId 必须来自当前目录；不修改提示词、不启动生成",
  parameters: z.object({
    modelId: z.string().min(1).optional(),
    size: z.string().min(1).optional(),
    ratio: z.string().min(1).optional(),
  }),
  async execute(args, { signal }) {
    signal?.throwIfAborted();
    if (generating.value || deleting.value) throw new Error("节点正在生成或删除，请稍后修改配置");
    await loadModels();
    signal?.throwIfAborted();
    if (generating.value || deleting.value) throw new Error("节点正在生成或删除，请稍后修改配置");
    const choice = args.modelId === undefined ? selectedModel.value
      : resolveModelChoice(args.modelId, models.value);
    if (!choice) throw new Error("请选择 getConfig 返回的有效图片模型");
    const sizes = choice.imageSizes ?? [];
    const ratios = choice.imageRatios ?? [];
    if (args.size !== undefined && !sizes.includes(args.size)) throw new Error(`当前模型不支持分辨率 ${args.size}，可选：${sizes.join("、")}`);
    if (args.ratio !== undefined && !ratios.includes(args.ratio)) throw new Error(`当前模型不支持比例 ${args.ratio}，可选：${ratios.join("、")}`);
    const size = args.size ?? (sizes.includes(data.value.size) ? data.value.size : sizes[0]);
    if (args.ratio && size && /^\d+x\d+$/.test(size)) {
      const [width, height] = size.split("x").map(Number);
      const [ratioWidth, ratioHeight] = args.ratio.split(":").map(Number);
      if (width! * ratioHeight! !== height! * ratioWidth!) throw new Error("图片像素尺寸与比例不一致，请同时选择匹配的尺寸");
    }
    data.value.model = choice.modelId;
    if (args.size !== undefined) data.value.size = args.size;
    if (args.ratio !== undefined) data.value.ratio = args.ratio;
    return getConfig();
  },
});

nodeTools.register({
  name: "setPrompt",
  description: "修改此节点的普通图片生成提示词，支持 {{ref 1}} 等参考标记；不修改局部重绘提示词，不启动生成",
  parameters: z.object({ prompt: z.string() }),
  execute({ prompt: value }) {
    if (deleting.value) throw new Error("节点正在删除，请稍后修改");
    data.value.prompt = value;
    data.value.promptModel = value.split("\n").map((text) => [{ type: "Write", text }]);
    return { prompt: value };
  },
});

nodeTools.register({
  name: "generateImage",
  description: "启动此节点的后台普通图片生成，使用普通生成提示词、模型、目录已声明的尺寸或比例能力及参考图片；局部重绘模式下须先退出；立即返回已开始，用 getGenerationStatus 查询完成结果，cancelGeneration 停止生成",
  parameters: z.object({}),
  execute(_args, { signal }) {
    signal?.throwIfAborted();
    return startGeneration();
  },
});
</script>

<style scoped lang="scss">
.panoramaButton {
  &[aria-expanded="true"] .menuChevron { transform: rotate(180deg); }
}

.imageContent {
  position: relative;
  flex: 1;
  display: grid;
  grid-template: minmax(0, 1fr) / minmax(0, 1fr);
  place-items: center;
  min-height: calc(144px * var(--nodeCardScale, 1));
  overflow: hidden;
  border-radius: var(--uiRadiusSm);

  // 手动调整过尺寸的卡片：预览铺满卡片内的可用区域并按比例完整显示，空态图标随卡片大小缩放。
  &.fitted {
    container-type: size;
    place-items: stretch;

    :deep(.imageEditor), .inpaintGuide { width: 100%; height: 100%; }
    :deep(.imageEditor img), .inpaintGuide img { width: 100%; height: 100%; max-height: none; }
    .imageEmpty { min-height: 0; }
    .imageEmpty svg { width: clamp(var(--uiSpace32), 30cqmin, 96px); height: auto; }
  }

  .inpaintGuide {
    position: relative;
    width: 100%;
    height: 100%;
    min-height: 0;
    display: grid;
    place-items: center;
    img { display: block; width: 100%; height: 100%; max-height: var(--nodeMediaMaxHeight, 240px); min-height: 0; object-fit: contain; }
    span { position: absolute; bottom: 8px; left: 8px; padding: 4px 8px; border-radius: var(--uiRadiusSm); background: var(--uiScrimStrong); color: var(--uiBgFixedWhite); font-size: var(--uiFontLabel); }
  }

  .imageEmpty {
    display: grid;
    place-items: center;
    min-height: calc(144px * var(--nodeCardScale, 1));
    color: var(--uiTextTertiary);
  }

  :deep(.el-loading-mask) {
    pointer-events: none;
  }

}

.promptCard {
  .inpaintInfo { margin-bottom: var(--uiSpace8); }
  .promptFooter {
    display: flex;
    align-items: center;
    justify-content: flex-start;
    gap: var(--uiSpace12);

    .modelSelect {
      width: 190px;
      min-width: 0;

      &:deep(.el-select__wrapper) {
        gap: var(--uiSpace6);
        padding: 0;
        box-shadow: none;
        background: transparent;
      }
    }

    .confirmButton { margin-left: auto; }

    .inkPrimaryButton.el-button {
      background: var(--uiInkFill) !important;
      color: var(--uiTextOnInk) !important;
      box-shadow: none !important;
      &:hover:not(:disabled):not(.is-disabled) { background: color-mix(in srgb, var(--uiInkFill) 92%, var(--uiTextOnInk)) !important; color: var(--uiTextOnInk) !important; }
      &:active:not(:disabled):not(.is-disabled),
      &:focus-visible:not(:disabled):not(.is-disabled) { background: var(--uiInkFillPressed) !important; color: var(--uiTextOnInk) !important; }
    }

    .generationActions {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      margin-left: auto;

      .sendButton {
        width: 32px;
        height: 32px;
        margin-left: 0;
        padding: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrandFill) !important;
        color: var(--uiTextOnBrand) !important;
        box-shadow: none !important;

        &:hover:not(:disabled):not(.is-disabled) {
          background: color-mix(in srgb, var(--uiBrandFill) 92%, var(--uiTextOnBrand)) !important;
          color: var(--uiTextOnBrand) !important;
        }

        &:active:not(:disabled):not(.is-disabled),
        &:focus-visible:not(:disabled):not(.is-disabled) {
          background: var(--uiBrandFillPressed) !important;
          color: var(--uiTextOnBrand) !important;
        }
      }
    }
  }
}
</style>
