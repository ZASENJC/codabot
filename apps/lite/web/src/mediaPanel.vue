<template>
  <section class="panel">
    <header class="panelHeader"><h2>媒体生成</h2><span v-if="locked" class="mutedText">桌面来源工程线上只读</span><span v-else-if="!enabled" class="mutedText">媒体生成尚未开放</span></header>
    <p v-if="error" role="alert" class="errorBox">{{ error }}</p>
    <pendingPanel v-if="pending" :requestId="pending.requestId" :busy="busy" @lookup="lookup" @confirm="confirm" />
    <form class="generationForm" @submit.prevent="generate">
      <fieldset :disabled="busy || loading || !enabled || locked || !!pending || storageFailed">
        <div class="fieldGrid"><label>创作类型<select v-model="mediaType"><option value="image">图片</option><option value="video">视频</option><option value="audio">音频</option></select></label>
          <label>模型<select v-model="modelKey" required><option v-for="item in filteredModels" :key="item.modelId" :value="item.modelId">{{ item.providerLabel }} · {{ item.label }}</option></select></label></div>
        <label>提示词或文本<textarea v-model="prompt" required maxlength="100000" rows="7"></textarea></label>
        <template v-if="selectedModel">
          <div v-if="mediaType === 'image'" class="fieldGrid">
            <label v-if="selectedModel.imageRatios?.length">画面比例<select v-model="ratio"><option value="">模型默认</option><option v-for="value in selectedModel.imageRatios" :key="value">{{ value }}</option></select></label>
            <label v-if="selectedModel.imageSizes?.length">图片尺寸<select v-model="size"><option value="">模型默认</option><option v-for="value in selectedModel.imageSizes" :key="value">{{ value }}</option></select></label>
          </div>
          <template v-if="mediaType === 'video'">
            <div class="fieldGrid"><label>生成方式<select v-model="mode"><option v-for="value in modes" :key="value" :value="value">{{ modeLabels[value] }}</option></select></label>
              <label v-if="resolutions.length">分辨率<select v-model="resolution"><option v-for="value in resolutions" :key="value">{{ value }}</option></select></label>
              <label v-if="durations.length">时长（秒）<select v-model="duration"><option v-for="value in durations" :key="value" :value="value">{{ value }}</option></select></label>
              <label v-if="mode !== 'text'">首帧图片<select v-model="firstFrame" :required="mode === 'singleImage' || mode === 'startEndRequired' || mode === 'endFrameOptional'"><option value="">不设置</option><option v-for="asset in images" :key="asset.id" :value="asset.id">{{ asset.name }}</option></select></label>
              <label v-if="mode === 'startEndRequired' || mode === 'endFrameOptional'">尾帧图片<select v-model="lastFrame" :required="mode === 'startEndRequired'"><option value="">不设置</option><option v-for="asset in images" :key="asset.id" :value="asset.id">{{ asset.name }}</option></select></label></div>
            <label v-if="selectedModel.audio === 'optional'" class="checkLabel"><input v-model="generateAudio" type="checkbox" />同时生成音频</label>
          </template>
          <label v-if="mediaType === 'audio' && selectedModel.voices?.length">音色<select v-model="voice"><option value="">模型默认</option><option v-for="item in selectedModel.voices" :key="item.voice" :value="item.voice">{{ item.title }}</option></select></label>
        </template>
        <button class="primaryButton" :disabled="!selectedModel || !prompt.trim()">{{ busy ? '提交中…' : '提交生成任务' }}</button>
      </fieldset>
    </form>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import type { CloudMediaGenerationRequest, MediaType } from "@coda/media/types";
import { message, request, type Asset, type MediaModel } from "./api";
import useSubmission from "./useSubmission";
import pendingPanel from "./pendingPanel.vue";
const props = defineProps<{ userId: string; projectId: string; enabled: boolean; locked?: boolean }>();
const emit = defineEmits<{ accepted: []; failure: [message: string] }>();
const models = ref<MediaModel[]>([]);
const images = ref<Asset[]>([]);
const mediaType = ref<MediaType>("image");
const modelKey = ref("");
const prompt = ref("");
const ratio = ref("");
const size = ref("");
const firstFrame = ref("");
const lastFrame = ref("");
const voice = ref("");
const generateAudio = ref(false);
const resolution = ref("");
const duration = ref<number>();
const modeLabels = { text: "文字生成", singleImage: "单图生成", startFrameOptional: "可选首帧", startEndRequired: "首尾帧生成", endFrameOptional: "首帧与可选尾帧" };
const mode = ref<keyof typeof modeLabels>("text");
const filteredModels = computed(() => models.value.filter(item => item.type === mediaType.value));
const selectedModel = computed(() => filteredModels.value.find(item => item.modelId === modelKey.value));
const modes = computed(() => {
  const values = selectedModel.value?.mode;
  return Array.isArray(values) ? values.filter((value): value is keyof typeof modeLabels => typeof value === "string" && Object.hasOwn(modeLabels, value)) : [];
});
const resolutions = computed(() => [...new Set(selectedModel.value?.durationResolutionMap?.flatMap(item => item.resolution) ?? [])]);
const durations = computed(() => [...new Set(selectedModel.value?.durationResolutionMap?.filter(item => item.resolution.includes(resolution.value)).flatMap(item => item.duration) ?? [])]);
const loading = ref(true);
const controller = new AbortController();
const { pending, error, busy, storageFailed, submit, confirm, lookup } = useSubmission(props.userId, props.projectId, "media", () => emit("accepted"));
watch(filteredModels, values => { modelKey.value = values[0]?.modelId ?? ""; }, { immediate: true });
watch(selectedModel, () => { ratio.value = ""; size.value = ""; voice.value = ""; firstFrame.value = ""; lastFrame.value = ""; mode.value = modes.value[0] ?? "text"; resolution.value = resolutions.value[0] ?? ""; generateAudio.value = false; });
watch(durations, values => { duration.value = values[0]; });
function reference(id: string) { const asset = images.value.find(item => item.id === id)!; return { path: asset.id, mimeType: asset.mimeType }; }
function generate() {
  if (!selectedModel.value) return;
  const value = selectedModel.value;
  const parameters: CloudMediaGenerationRequest = { modelId: value.modelId, prompt: prompt.value.trim() };
  if (mediaType.value === "image") Object.assign(parameters, { ...(ratio.value ? { ratio: ratio.value } : {}), ...(size.value ? { size: size.value } : {}) });
  if (mediaType.value === "video") Object.assign(parameters, { mode: mode.value, ...(resolution.value ? { resolution: resolution.value } : {}), ...(duration.value ? { duration: duration.value } : {}),
    ...(value.audio === "optional" ? { generateAudio: generateAudio.value } : {}), ...(mode.value !== "text" && firstFrame.value ? { firstFrame: reference(firstFrame.value) } : {}),
    ...((mode.value === "startEndRequired" || mode.value === "endFrameOptional") && lastFrame.value ? { lastFrame: reference(lastFrame.value) } : {}) });
  if (mediaType.value === "audio" && voice.value) parameters.voice = voice.value;
  return submit({ mediaType: mediaType.value, request: parameters });
}
onMounted(async () => {
  try {
    const [catalog, assets] = await Promise.all([request<MediaModel[]>("media/models", { signal: controller.signal }), request<{ entries: Asset[] }>(`assets/list?projectId=${props.projectId}&limit=100`, { signal: controller.signal })]);
    models.value = catalog; images.value = assets.entries.filter(asset => asset.mimeType.startsWith("image/"));
  } catch (cause) { if (!controller.signal.aborted) emit("failure", message(cause)); }
  finally { loading.value = false; }
});
onBeforeUnmount(() => controller.abort());
</script>
