<template>
  <nodeSkeleton
    v-bind="nodeProps"
    :running="generating || uploading || analyzingVision || musicStarting || transcribing"
    :topVisible="node.selected"
    :bottomVisible="node.selected"
    :bottomWidth="660"
    topWidth="max-content"
    :downloadUrl="previewUrl"
    :downloadName="outputDownloadName"
    :fullscreenVisible="false"
    :style="{ width: `${360 * cardScale}px` }">
    <template #topActions>
      <template v-if="actionableTask">
        <el-button text title="查询音乐任务状态" aria-label="查询音乐任务状态" @click.stop="queryMusic(actionableTask.requestId).catch(error => showNodeError(error, '查询失败'))">查询状态</el-button>
        <el-button text title="恢复音乐任务" aria-label="恢复音乐任务" @click.stop="recoverMusic(actionableTask.requestId).catch(error => showNodeError(error, '恢复失败'))">恢复任务</el-button>
        <el-button v-if="data.musicTaskId === actionableTask.requestId" :icon="IconPlayerStop" text title="停止跟踪音乐任务" aria-label="停止跟踪音乐任务" @click.stop="stopMusic().catch(error => showNodeError(error, '停止失败'))">停止跟踪</el-button>
      </template>
      <el-button :icon="IconTextRecognition" :loading="transcribing" :disabled="!transcriptionSupported || busy || !outputFile" text :title="transcriptionTitle" :aria-label="transcriptionTitle" @click.stop="transcribe">转文本</el-button>
      <el-button v-if="transcribing" :icon="IconPlayerStop" text title="取消转文本" aria-label="取消转文本" @click.stop="cancelTranscription">取消</el-button>
      <el-button :icon="IconWaveSine" :disabled="(busy && !actions?.processing) || !previewUrl" text title="音频编辑：剪辑、变速变调、格式转换、频谱分析" aria-label="音频编辑" @click.stop="actions?.open('editor')">音频编辑</el-button>
      <el-button :icon="IconTransfer" :loading="uploading" :disabled="busy" text title="替换音频" aria-label="替换音频" @click.stop="fileInput?.click()">替换音频</el-button>
      <input ref="fileInput" type="file" accept="audio/*" hidden aria-label="选择替换音频" :disabled="busy" @change="replaceOutput" />
    </template>
    <div v-loading="generating || uploading || analyzingVision || musicStarting" class="audioContent nopan" :aria-busy="generating || uploading || analyzingVision || musicStarting">
      <div v-if="showMusicAssets" ref="musicContainer" class="musicAssets">
        <musicResults v-for="(asset, index) in audioAssets" :key="asset.path" :result="data.musicResult" :asset="asset" :cover="findCoverAsset(asset)" :index="index" :selected="data.musicSelected ?? 0" :files="files" :downloadStem="musicDownloadStems[index]" @select="selectMusicResult" @play="pauseOtherPlayers" @loadedmetadata="updateNodeInternals" />
      </div>
      <audioPlayer v-else-if="previewUrl" ref="player" class="audioPreview" :src="previewUrl" @loadedmetadata="updateNodeInternals" />
      <mediaEmpty v-else audio />
    </div>
    <musicResults v-if="data.musicResult?.kind === 'text'" :result="data.musicResult" :selected="data.musicSelected ?? 0" :files="files" @select="selectMusicResult" />
    <div v-if="actionableTask" class="taskBar nodrag nopan" role="status">
      <div><strong>{{ taskStateLabel(actionableTask.state) }}</strong><p v-if="actionableTask.error">{{ musicErrorText(actionableTask) }}</p></div>
    </div>
    <template #bottom>
      <promptCard>
        <div class="promptHeaderBar">
          <div class="audioModes nodrag" role="group" aria-label="音频类型">
            <button v-for="tab in audioTabs" :key="tab.id" type="button" :class="{ selected: audioTab === tab.id }" :aria-pressed="audioTab === tab.id" :disabled="busy || !!data.musicTaskId || (tab.id === 'music' && hasVisualReference)" @click="setAudioTab(tab.id)">{{ tab.label }}</button>
          </div>
          <referenceItem v-if="refList.length" v-model="refList" @preview="setReferencePreview" @duration="setReferenceDuration" @remove="removeReference" />
        </div>
        <section v-if="audioTab === 'vision'" class="visualSection" aria-label="配乐">
          <musicComposer :draft="data.musicDraft" :models="models" :loading="modelsLoading" :showSources="!!sourceCapabilities?.sources.max || !!data.musicDraft.sources?.length" :disabled="busy || !!data.musicTaskId" :sourceAudio="connectedAudioName" @refreshModels="loadMusicModels" @generate="startMusic().catch(error => showNodeError(error, '音乐生成失败'))">
            <template #visual>
              <div class="visualToolbar">
                <div class="visualMetaRow">
                  <div class="visualTitleGroup">
                    <strong>配乐</strong>
                    <span class="visualBadge">VLM → 音乐模型</span>
                  </div>
                  <p class="visualDescription">{{ connectedVideo ? `已连线视频${effectiveVideoDuration ? `，已读取 ${effectiveVideoDuration} 秒` : ''}，将按视频时长生成配乐。` : '已连线视觉素材，将分析画面内容生成配乐。' }}</p>
                  <span v-if="data.lastVisionSummary" class="visualSummary">{{ data.lastVisionSummary }}</span>
                </div>
                <div class="visualControlRow">
                  <span class="visualFieldLabel">视觉理解模型</span>
                  <modelSelect v-model="data.visionModel" :models="visionModels" :loading="visionModelsLoading" :disabled="busy" placeholder="选择 Gemini 视觉模型" ariaLabel="视觉理解模型" noDataText="暂无可用的 Gemini 视觉模型" placement="top-start" @visibleChange="visible => visible && loadVisionModels()" />
                  <el-button class="analyzeButton" :loading="analyzingVision" :disabled="busy" @click="analyzeVisualForMusic().catch(error => showNodeError(error, '视觉分析失败'))">视觉分析填词</el-button>
                </div>
              </div>
            </template>
            <template #sources>
              <musicSources v-if="sourceContext" v-model:sources="musicSourcesValue" :capabilities="sourceCapabilities" :disabled="busy || !!data.musicTaskId" :features="effectiveMusicFeatures" :contextKey="sourceContext" :request="sourceRequest" :upload="sourceUpload" />
            </template>
          </musicComposer>
        </section>
        <musicTemplates v-else-if="audioTab === 'template'" :draft="data.musicDraft" :state="data.sifengDraft" :models="models" :loading="modelsLoading" :showSources="!!sourceCapabilities?.sources.max || !!data.musicDraft.sources?.length" :disabled="busy || !!data.musicTaskId || !musicFeaturesReady" :feature="musicFeatures.sifeng" :featureReady="musicFeaturesReady" :netease="musicFeatures.neteaseLyrics" @refreshModels="loadMusicModels" @generate="startMusic().catch(error => showNodeError(error, '音乐生成失败'))" @netease="openNetease().catch(error => showNodeError(error, '工作区读取失败'))" @error="message => showNodeError(message, '司凤化失败')">
          <template #sources>
            <musicSources v-if="sourceContext" v-model:sources="musicSourcesValue" :capabilities="sourceCapabilities" :disabled="busy || !!data.musicTaskId" :features="effectiveMusicFeatures" :contextKey="sourceContext" :request="sourceRequest" :upload="sourceUpload" />
          </template>
        </musicTemplates>
        <template v-else-if="audioTab === 'music'">
          <musicComposer :draft="data.musicDraft" :models="models" :loading="modelsLoading" :showSources="!!sourceCapabilities?.sources.max || !!data.musicDraft.sources?.length" :disabled="busy || !!data.musicTaskId" :sourceAudio="connectedAudioName" @refreshModels="loadMusicModels" @generate="startMusic().catch(error => showNodeError(error, '音乐生成失败'))">
            <template #sources>
              <musicSources v-if="sourceContext" v-model:sources="musicSourcesValue" :capabilities="sourceCapabilities" :disabled="busy || !!data.musicTaskId" :features="effectiveMusicFeatures" :contextKey="sourceContext" :request="sourceRequest" :upload="sourceUpload" />
            </template>
          </musicComposer>
        </template>
        <template v-else>
        <p class="speechGuide">语音合成模式：输入文本直接生成朗读或拟真音效，支持导出 WAV / MP3 / PCM / OPUS；可选连线 1 段音频或画面作辅助参考。</p>
        <promptInput v-model="data.promptModel" v-model:text="data.prompt" :references="referenceMentions" placeholder="描述您想要的音频效果或输入待朗读文本" expandable />
        <div class="promptFooter">
          <modelSelect
            v-model="data.model"
            :models="speechModels"
            :loading="modelsLoading"
            :disabled="busy"
            placeholder="选择模型"
            ariaLabel="音频生成模型"
            noDataText="暂无可用语音模型，请登录账号或在「设置 → 模型供应商」添加"
            placement="top-start"
            @visibleChange="visible => visible && loadModels().catch(error => showNodeError(error, '模型读取失败'))">
            <template #prefix><icon-music-bolt :size="17" /></template>
          </modelSelect>
          <generationSettings v-model:format="data.format" v-model:duration="data.duration" :videoDuration="effectiveVideoDuration" :disabled="busy || !selectedModel" />
          <div class="generationActions">
            <mediaPrice v-if="generationInput" :input="{ ...generationInput, mediaType: 'audio' }" :supported="selectedModel?.supportsPrice === true || !!selectedModel?.pricing" />
            <el-button
              class="sendButton"
              :icon="generating ? IconPlayerStop : IconArrowUp"
              :disabled="deleting || uploading || transcribing || actions?.processing || (!generating && (!generationPrompt || !selectedModel))"
              :title="generating ? '停止生成' : '生成音频'"
              :aria-label="generating ? '停止生成' : '生成音频'"
              @click="generating ? stopGeneration() : startGeneration().catch(error => showNodeError(error, '音频生成失败'))" />
          </div>
        </div>
        </template>
        <neteaseDialog :modelValue="neteaseVisible" endpoint="/api/ai/music" :directory="workspaceDirectory" :request="neteaseRequest" :hasLyrics="!!data.musicDraft.lyrics?.trim()" @close="closeNetease" @import="importNetease" />
      </promptCard>
    </template>
  </nodeSkeleton>
  <audioActions ref="actions" :file="outputFile" :src="previewUrl" :disabled="generating || deleting || uploading || transcribing" @pause="pauseOtherPlayers()" />
</template>

<script setup lang="ts">
import mediaEmpty from "@coda/canvas/mediaEmpty";
import promptCard from "@coda/canvas/promptCard";
import { computed, inject, onMounted, onScopeDispose, ref, watch } from "vue";
import { ElButton, ElLoading } from "element-plus";
import { IconArrowUp, IconMusicBolt, IconPlayerStop, IconTransfer, IconTextRecognition, IconWaveSine } from "@tabler/icons-vue";
import { getTargetValues, isTypeCompatible, nodeSkeleton, nodeTools, useNode, z, type NodeAiHost, type NodeAiModel, type NodeAudioRequest, type NodeHandle, type NodeInputValue, type NodeMediaModel, type NodeMediaValue, type NodeMusicAction, type NodeMusicUpload, type NodeOutput } from "@coda/nodes-scaffold/runtime";
import { readNodeModelId } from "@coda/node-shared/groupNodeModels";
import { autoModels, invalidateNodeModels, linkedAccountOf, modelGroupTitle, offlineModelHint, peerModels, resolveModelChoice } from "@coda/nodes-scaffold/nodeAi";
import modelSelect from "@coda/node-shared/modelSelect";
import { showNodeError } from "@coda/node-shared/showNodeError";
import { useNodeGeneration } from "@coda/node-shared/useNodeGeneration";
import { musicClient, speechClient } from "@coda/node-shared/canvasMedia";
import { usePendingMediaTask, type PendingMediaTask } from "@coda/node-shared/usePendingMediaTask";
import { useAudioTranscription } from "@coda/node-shared/useAudioTranscription";
import { useNodeReferences } from "@coda/node-shared/useNodeReferences";
import audioPlayer from "@coda/node-audio/audioPlayer";
import audioActions from "@coda/node-audio/audioActions";
import promptInput from "@coda/node-shared/promptInput";
import referenceItem from "@coda/node-shared/referenceItem";
import mediaPrice from "@coda/node-shared/mediaPrice";
import generationSettings from "./components/generationSettings.vue";
import { formatOptions } from "./audioSettings";
import { applyVisionToMusicDraft, buildMusicInput, buildVisionMusicPrompt, clampMusicDuration, isGeminiFamilyModel, isV6MusicModel, musicOperations, pairMusicModels, parseVisionMusicResponse, selectVisionModelId, type MusicDraft, type MusicModelCapabilities, type MusicSource } from "@coda/music";
import musicSources from "@coda/node-shared/musicSources";
import type { MusicTaskPayload } from "@coda/media/types";
import musicComposer from "./components/musicComposer.vue";
import musicResults from "./components/musicResults.vue";
import { downloadStem, fileExtension, uniqueStems } from "./downloadName";
import musicTemplates from "./components/musicTemplates.vue";
import neteaseDialog from "@coda/node-shared/neteaseDialog";
import { createSifengDraftState, disableSifeng, editSifengLyrics, type SifengDraftState } from "@coda/music/sifengDraft";

defineOptions({
  inheritAttrs: false,
  icon: IconMusicBolt,
  handles: [
    { id: "in", type: "target", dataType: ["IMAGE", "VIDEO", "AUDIO", "STRING"], label: "图片或音频限1个，视频限1个，文本不限" },
    { id: "audio", type: "source", dataType: "AUDIO", label: "音频输出" },
    { id: "text", type: "source", dataType: "STRING", label: "文本输出" },
  ] satisfies NodeHandle[],
});
const vLoading = ElLoading.directive;
const { id, node, nodeProps, nodeEvent, outputs, files, ai, ffmpeg: loadFfmpeg, cardScale, updateNodeInternals } = useNode({ label: "音频生成" });
type PromptModel = NonNullable<InstanceType<typeof promptInput>["$props"]["modelValue"]>;
type MusicHistory = { requestId: string; directory: string; draft: MusicDraft; state: string; error?: string; createdAt?: number };
type AudioTab = "speech" | "music" | "template" | "vision";
const data = computed(() => node.data as { prompt: string; promptModel: PromptModel; model: string; language?: string; sampleRate?: number; format: string; duration?: number; visionModel?: string; lastVisionKey?: string; lastVisionSummary?: string; musicAutoDuration?: number; musicMode?: boolean; audioTab?: AudioTab; musicDraft: MusicDraft; sifengDraft: SifengDraftState; sifengSaved?: { draft: MusicDraft; state: SifengDraftState }; musicTaskId?: string; musicDirectory?: string; musicState?: string; musicError?: string; musicHistory: MusicHistory[]; musicResult?: MusicTaskPayload; musicSelected?: number; pendingTask?: PendingMediaTask });
const audioTab = computed<AudioTab>(() => {
  if (data.value.audioTab === "vision") return "vision";
  if (data.value.audioTab && ["speech", "music", "template"].includes(data.value.audioTab)) return data.value.audioTab;
  return data.value.musicMode ? "music" : "speech";
});
function setAudioTab(tab: AudioTab) {
  if (tab !== "template" && data.value.sifengDraft.enabled) {
    data.value.sifengSaved = JSON.parse(JSON.stringify({ draft: data.value.musicDraft, state: data.value.sifengDraft }));
    disableSifeng(data.value.musicDraft, data.value.sifengDraft);
  } else if (tab === "template" && audioTab.value !== "template" && data.value.sifengSaved) {
    const saved = data.value.sifengSaved;
    saved.state.original = { ...data.value.musicDraft };
    data.value.musicDraft = saved.draft;
    data.value.sifengDraft = saved.state;
    data.value.sifengSaved = undefined;
  }
  data.value.audioTab = tab;
  data.value.musicMode = tab !== "speech";
}
data.value.musicDraft ??= { op: "generate", modelId: "", mode: "simple" };
data.value.sifengDraft ??= createSifengDraftState();
const musicFeatures = ref({ sifeng: false, neteaseLyrics: false, bilibiliAudio: false, sourceUpload: false, workSources: false });
const musicFeaturesReady = ref(false);
const neteaseVisible = ref(false);
const workspaceDirectory = ref("");
const getWorkspaceDirectory = inject<(() => string) | undefined>("workspaceDirectory", undefined);
const nodeAiHost = inject<NodeAiHost | undefined>("nodeAiHost", undefined);
let neteaseRevision = 0;
let musicFeaturesRevision = 0;
let neteaseDirectory = "";
data.value.musicHistory ??= data.value.musicTaskId && data.value.musicDirectory ? [{ requestId: data.value.musicTaskId, directory: data.value.musicDirectory, draft: JSON.parse(JSON.stringify(data.value.musicDraft)), state: data.value.musicState ?? "待查询", error: data.value.musicError }] : [];
data.value.prompt ??= "";
data.value.promptModel ??= [];
data.value.model ??= "";
data.value.format ??= "wav";
const { refList, referenceMentions, setReferencePreview, setReferenceDuration, videoDuration, removeReference } = useNodeReferences();
const models = ref<NodeMediaModel[]>([]);
const modelsLoading = ref(false);
const visionModels = ref<NodeAiModel[]>([]);
const visionModelsLoading = ref(false);
const analyzingVision = ref(false);
const connectedVideo = computed(() => refList.value.find(item => item.dataType === "VIDEO" && item.value)?.value as NodeMediaValue | undefined);
const connectedVideoUrl = files.useFileUrl(connectedVideo, () => {});
const probedVideoDuration = ref<number>();
const effectiveVideoDuration = computed(() => videoDuration.value ?? probedVideoDuration.value);
const hasVisualReference = computed(() => refList.value.some(item => item.dataType === "VIDEO" || item.dataType === "IMAGE"));
const connectedAudio = computed(() => refList.value.find(item => item.dataType === "AUDIO" && item.value)?.value as NodeMediaValue | undefined);
const connectedAudioUrl = files.useFileUrl(connectedAudio, () => {});
const connectedAudioName = computed(() => connectedAudio.value?.url.split(/[\\/]/).at(-1));
const effectiveMusicFeatures = computed(() => ({
  ...musicFeatures.value,
  sourceUpload: musicFeatures.value.sourceUpload || models.value.some(item => item.music?.sources.upload === true),
}));
const audioTabs = computed<{ id: AudioTab; label: string }[]>(() => [
  { id: "speech", label: "语音合成" },
  ...(hasVisualReference.value ? [{ id: "vision" as const, label: "画面配乐" }] : [{ id: "music" as const, label: "音乐创作" }, { id: "template" as const, label: "模板" }]),
]);
watch(hasVisualReference, connected => {
  if (busy.value || data.value.musicTaskId) return;
  if (connected && audioTab.value !== "vision") setAudioTab("vision");
  else if (!connected && audioTab.value === "vision") setAudioTab("music");
}, { flush: "sync" });
const currentVisionKey = computed(() => JSON.stringify([refList.value.filter(item => item.dataType === "VIDEO" || item.dataType === "IMAGE"), data.value.visionModel, data.value.musicDraft.modelId, data.value.musicDraft.mode, data.value.musicDraft.instrumental, currentWorkspaceDirectory(), nodeAiHost?.siteId()]));
const selectedMusicModel = computed(() => resolveModelChoice(data.value.musicDraft.modelId, models.value));
// 配乐时长按视频预填并跟随视频变化；用户在高级参数里改过（与上次预填值不同）后不再覆盖。
watch([effectiveVideoDuration, selectedMusicModel, () => data.value.musicDraft], ([duration, model]) => {
  if (!duration || !Number.isInteger(duration)) return;
  data.value.duration = duration;
  const draft = data.value.musicDraft;
  const next = clampMusicDuration(duration, model?.music) ?? duration;
  if (draft.duration !== undefined && draft.duration !== data.value.musicAutoDuration && draft.duration !== next) return;
  draft.duration = next;
  data.value.musicAutoDuration = next;
}, { immediate: true });
watch([connectedVideoUrl, connectedVideo], ([url, video], _, onCleanup) => {
  probedVideoDuration.value = undefined;
  if (!video) return;
  let active = true;
  const element = document.createElement("video");
  const fallback = async () => {
    try {
      const ffmpeg = await loadFfmpeg();
      const seconds = await new Promise<number>((resolve, reject) => ffmpeg(video.url).ffprobe((error, info) => error ? reject(error) : resolve(Number(info.format.duration))));
      if (active && Number.isFinite(seconds) && seconds > 0) probedVideoDuration.value = Math.max(1, Math.round(seconds));
    } catch { /* 无法读取时保留手动时长。 */ }
  };
  element.onloadedmetadata = () => {
    if (!active) return;
    if (Number.isFinite(element.duration) && element.duration > 0) probedVideoDuration.value = Math.max(1, Math.round(element.duration));
    else void fallback();
  };
  element.onerror = () => { if (active) void fallback(); };
  if (url) { element.preload = "metadata"; element.src = url; }
  else void fallback();
  onCleanup(() => { active = false; element.onloadedmetadata = null; element.onerror = null; element.removeAttribute("src"); element.load(); });
}, { immediate: true });
const musicStarting = ref(false);
const uploading = ref(false);
const deleting = ref(false);
const fileInput = ref<HTMLInputElement>();
const player = ref<InstanceType<typeof audioPlayer>>();
const actions = ref<InstanceType<typeof audioActions>>();
const outputFile = computed(() => outputs.value.audio?.dataType === "AUDIO" ? outputs.value.audio.value : undefined);
const audioAssets = computed(() => data.value.musicResult?.kind === "media" ? data.value.musicResult.assets.filter(asset => asset.mediaType === "audio") : []);
const imageAssets = computed(() => data.value.musicResult?.kind === "media" ? data.value.musicResult.assets.filter(asset => asset.mediaType === "image") : []);
function findCoverAsset(audioAsset: (typeof audioAssets.value)[number]) {
  const music = audioAsset.music;
  if (music?.upstreamTaskId && music.clip !== undefined) return imageAssets.value.find(img => img.music?.upstreamTaskId === music.upstreamTaskId && img.music?.clip === music.clip);
  return undefined;
}
// 下载名优先用歌名（含分轨名），没有时用节点名；两首同名时带卡片序号。
const musicDownloadStems = computed(() => uniqueStems(audioAssets.value.map(asset => downloadStem([asset.music?.title, asset.music?.stemName], nodeProps.value.label || "音频生成"))));
const outputDownloadName = computed(() => {
  const file = outputFile.value;
  if (!file) return undefined;
  const index = audioAssets.value.findIndex(asset => asset.path === file.url);
  return `${index >= 0 ? musicDownloadStems.value[index] : downloadStem([nodeProps.value.label], "音频生成")}${fileExtension(file.url, file.mimeType)}`;
});
const showMusicAssets = computed(() => audioAssets.value.length > 0 && audioAssets.value.some(asset => asset.path === outputFile.value?.url));
const actionableTask = computed(() => data.value.musicHistory.find(task => task.requestId === data.value.musicTaskId && task.state !== "succeeded") ?? (["待查询", "提交中", "failed", "cancelled", "已停止跟踪"].includes(data.value.musicHistory[0]?.state ?? "") ? data.value.musicHistory[0] : undefined));
const musicContainer = ref<HTMLElement>();
function pauseOtherPlayers(active?: HTMLAudioElement) { musicContainer.value?.querySelectorAll("audio").forEach(audio => { if (audio !== active) audio.pause(); }); player.value?.pause(); }
function musicErrorText(task: MusicHistory) {
  const message = (task.error ?? "").replaceAll(task.requestId, "").trim();
  const unknown = task.state === "待查询";
  const generic502 = /^站点媒体请求被拒绝（HTTP 502）(?:：(?:error code: 502|上游返回错误（HTTP 502）))?$/i.test(message);
  const rejected = message.includes("The music service rejected the request parameters.") || message.includes("音乐服务拒绝了请求参数。");
  if (!rejected && !generic502) return message;
  const reason = rejected ? "音乐服务拒绝了请求参数。" : "音乐服务返回 502，未说明具体原因。";
  const check = unknown ? "请先查询原任务，确认未生成后再提交。" : "";
  const tags = task.draft?.negativeTags?.trim();
  if (tags && (rejected || task.draft.op === "add_vocals")) {
    return reason + check + `本次「排除风格」共 ${Array.from(tags).length} 个字符，可尝试只保留最重要的几个关键词。`;
  }
  return reason + check + (rejected ? "请检查提示词、歌词和音乐风格，精简过长的内容。" : "");
}
function taskStateLabel(state: string) { return ({ failed: "任务失败", cancelled: "已取消", pending: "等待中", running: "生成中", "待查询": "等待查询", "提交中": "提交中" } as Record<string, string>)[state] ?? state; }
const { supported: transcriptionSupported, title: transcriptionTitle, processing: transcribing, transcribe, cancel: cancelTranscription, cancelAndWait: cancelTranscriptionAndWait } = useAudioTranscription(outputFile);
let disposed = false;
let generationController: AbortController | undefined;
let generation: Promise<void> | undefined;
let modelsRequest: Promise<void> | undefined;
let modelsRefreshPending = false;
let musicRevision = 0;
let musicIdentityRevision = 0;
let musicIdentityEvent = 0;
let musicIdentity: string | undefined;
const musicContext = ref("");
// 音源归付费账号保管：换成另一个账号的模型后，已选的来源用不了，上传记录也各列各的。
const sourceAccount = computed(() => linkedAccountOf(data.value.musicDraft.modelId));
const sourceContext = computed(() => musicContext.value && musicContext.value + sourceAccount.value);
watch([() => data.value.musicDraft, sourceAccount], ([draft], [previous]) => {
  if (draft === previous && draft.sources?.length) draft.sources = [];
}, { flush: "sync" });
const musicSourcesValue = computed<MusicSource[]>({ get: () => data.value.musicDraft.sources ?? [], set: value => { data.value.musicDraft.sources = value; } });
const sifengGenerateModelId = ref("");
const sifengModels = computed(() => models.value.filter(item => isV6MusicModel(item.modelId)));
const sifengGenerateModel = computed(() => sifengModels.value.find(item => item.modelId === sifengGenerateModelId.value));
// 创作与翻唱配对时先取同一分组的，免得悄悄换到倍率不同的分组。
function findSifengPair(model: NodeMediaModel, matches: (music: MusicModelCapabilities) => boolean) {
  const paired = peerModels(model.modelId, sifengModels.value).filter(item => item.music && matches(item.music));
  return paired.find(item => modelGroupTitle(item) === modelGroupTitle(model)) ?? paired[0];
}
const sourceCapabilities = computed(() => {
  const selected = selectedMusicModel.value?.music;
  if (!data.value.sifengDraft.enabled || data.value.musicDraft.sources?.length) return selected;
  const generate = sifengGenerateModel.value;
  return generate?.music ? findSifengPair(generate, music => pairMusicModels(generate.music!, music))?.music : selected;
});
watch(() => [data.value.sifengDraft.enabled, data.value.musicDraft.sources?.length ?? 0, data.value.musicDraft.modelId, models.value] as const, ([enabled, count]) => {
  if (!enabled) { sifengGenerateModelId.value = ""; return; }
  const draft = data.value.musicDraft;
  const current = resolveModelChoice(draft.modelId, sifengModels.value);
  const currentMusic = current?.music;
  // 换成另一个账号的模型时重新配对，不能改回原账号的创作模型。
  const moved = current && linkedAccountOf(current.modelId) !== linkedAccountOf(sifengGenerateModelId.value);
  if (!sifengGenerateModel.value || moved) sifengGenerateModelId.value = "";
  if (current && currentMusic?.operations.includes("generate")) sifengGenerateModelId.value = current.modelId;
  if (!sifengGenerateModelId.value && current && currentMusic?.operations.includes("cover")) sifengGenerateModelId.value = findSifengPair(current, music => pairMusicModels(music, currentMusic))?.modelId ?? "";
  if (!sifengGenerateModelId.value) sifengGenerateModelId.value = peerModels(draft.modelId, sifengModels.value).find(item => item.music?.operations.includes("generate"))?.modelId ?? "";
  const generate = sifengGenerateModel.value;
  const generateMusic = generate?.music;
  draft.op = count ? "cover" : "generate";
  // 选过的模型不在目录里时不替用户换。
  if (draft.modelId && !resolveModelChoice(draft.modelId, models.value)) return;
  if (count && generate && generateMusic && (!currentMusic || !pairMusicModels(generateMusic, currentMusic))) {
    const cover = findSifengPair(generate, music => pairMusicModels(generateMusic, music));
    if (cover) draft.modelId = cover.modelId;
  } else if (!count && generate && current?.modelId !== generate.modelId) draft.modelId = generate.modelId;
}, { flush: "sync", immediate: true });
let musicIdentityRequest: Promise<void> | undefined;
let musicController: AbortController | undefined;
let recoveryController: AbortController | undefined;
let recoveryTaskId: string | undefined;
let stoppingTaskId: string | undefined;
const musicQueries = new Map<string, { revision: number; controllers: Set<AbortController> }>();
const media = musicClient(ai);
const speech = speechClient(ai);
const pendingTask = usePendingMediaTask("audio", () => data.value, ai);
const generationState = useNodeGeneration(outputs, stopGeneration);
const { generating } = generationState;
const busy = computed(() => musicStarting.value || analyzingVision.value || generating.value || uploading.value || deleting.value || transcribing.value || !!actions.value?.processing);
watch(busy, value => { if (!value && modelsRefreshPending) void refreshProviderModels(); });
const speechModels = computed(() => models.value.filter(item => !item.music));
const selectedModel = computed(() => resolveModelChoice(readNodeModelId(data.value.model), speechModels.value));
watch(selectedModel, choice => {
  if (!choice) return;
  delete data.value.language;
  delete data.value.sampleRate;
}, { flush: "sync" });
const generationPrompt = computed(() => [data.value.prompt.trim(), ...refList.value.flatMap((item, index) =>
  item.dataType === "STRING" && item.value?.trim() ? [`参考 ${index + 1}：\n${item.value.trim()}`] : [])].filter(Boolean).join("\n\n"));
const generationInput = computed<Omit<NodeAudioRequest, "directory"> | undefined>(() => {
  const choice = selectedModel.value;
  if (!choice) return;
  return {
    modelId: choice.modelId,
    prompt: generationPrompt.value,
    format: (choice.upstreamModelId ?? choice.modelId) === "seed-audio-1.0" ? data.value.format : (data.value.format === "ogg_opus" ? "opus" : data.value.format),
    duration: effectiveVideoDuration.value ?? data.value.duration,
    outputDirectory: `assets/${id}`,
    images: refList.value.flatMap(item => item.dataType === "IMAGE" && item.value ? [{ path: item.value.url, mimeType: item.value.mimeType }] : []),
    audios: refList.value.flatMap(item => item.dataType === "AUDIO" && item.value ? [{ path: item.value.url, mimeType: item.value.mimeType }] : []),
  };
});
const previewUrl = files.useFileUrl(outputFile, error => showNodeError(error, "音频读取失败"));

function referencesAllowed(values: NodeInputValue[]) {
  return values.filter(item => isTypeCompatible(item.dataType, ["IMAGE", "AUDIO"])).length <= 1
    && values.filter(item => isTypeCompatible(item.dataType, ["VIDEO"])).length <= 1;
}

nodeEvent.on("canConnect", (connection, context) => {
  // ACT: 重验已有连线时不重复计数；未产出内容的来源仍按声明类型占位。
  const edges = context.edges.filter(edge => edge.source !== connection.source || edge.sourceHandle !== connection.sourceHandle
    || edge.target !== connection.target || edge.targetHandle !== connection.targetHandle);
  return referencesAllowed(getTargetValues(id, "in", context.nodes, [...edges, connection]));
});

async function readMusicIdentity() {
  const siteId = nodeAiHost?.siteId();
  const directory = currentWorkspaceDirectory();
  if (!siteId || !directory) throw new Error("无法确认当前音乐任务的账号或工程");
  const headers = { "x-coda-desktop": "1", "x-coda-workspace": "1" };
  const read = async (path: string) => {
    const response = await fetch(`/api/desktop/account/${path}?siteId=${siteId}`, { headers, cache: "no-store", signal: AbortSignal.timeout(10000) });
    const result = await response.json();
    if (!response.ok || result.code !== 200 || !result.data) throw new Error("无法确认当前账号");
    return result.data;
  };
  const status = await read("status");
  const user = status.signedIn ? await read("me") : null;
  if (status.signedIn && typeof user?.id !== "string") throw new Error("无法确认当前账号");
  if (siteId !== nodeAiHost?.siteId() || directory !== currentWorkspaceDirectory()) throw new Error("账号或工程已变化");
  return JSON.stringify([siteId, user?.id ?? null, directory]);
}

function invalidateMusicIdentity() {
  const task = data.value.musicHistory.find(item => item.requestId === data.value.musicTaskId);
  if (task && task.state !== "succeeded" && task.state !== "failed" && task.state !== "cancelled") {
    task.state = "待查询";
    task.error = "账号或工程状态待确认，请查询原任务";
    ai.musicTrackingUnavailable(task.directory, task.requestId, task.error);
  }
  musicIdentityRevision++;
  musicContext.value = "";
  musicRevision++;
  musicController?.abort();
  recoveryController?.abort();
  for (const queries of musicQueries.values()) for (const query of queries.controllers) query.abort();
  data.value.musicTaskId = undefined;
}

function refreshMusicIdentity() {
  const event = ++musicIdentityEvent;
  const pending = readMusicIdentity().then(identity => {
    if (disposed || event !== musicIdentityEvent) return;
    if (musicIdentity !== undefined && musicIdentity !== identity) invalidateMusicIdentity();
    musicIdentity = identity;
    musicContext.value = identity;
  }).catch(() => {
    if (disposed || event !== musicIdentityEvent) return;
    invalidateMusicIdentity();
    musicIdentity = undefined;
  });
  musicIdentityRequest = pending;
}

function onMusicAccountChanged() {
  invalidateMusicIdentity();
  refreshMusicIdentity();
  refreshMusicCatalog();
}

async function captureMusicIdentity() {
  while (musicIdentityRequest) {
    const pending = musicIdentityRequest;
    await pending;
    if (pending === musicIdentityRequest) musicIdentityRequest = undefined;
  }
  if (disposed || musicIdentity === undefined) throw new Error("无法确认当前音乐任务的账号或工程");
  return musicIdentityRevision;
}

async function musicIdentityCurrent(revision: number) {
  refreshMusicIdentity();
  try { return revision === await captureMusicIdentity() && !disposed; }
  catch { return false; }
}

async function sourceRequest(action: string, input?: Record<string, unknown>) {
  const target = sourceModel();
  refreshMusicIdentity();
  const identityRevision = await captureMusicIdentity();
  const directory = currentWorkspaceDirectory();
  if (!directory) throw new Error("请先选择工作目录");
  const actions: readonly string[] = ["connection/status", "connection/start", "connection/disconnect", "works", "uploads/content", "uploads/status", "uploads/remove", "bilibili/resolve", "bilibili/extract"];
  if (!actions.includes(action)) throw new Error("不支持的音乐来源操作");
  const result = await ai.musicRequest(directory, action as NodeMusicAction, action.startsWith("bilibili/") ? { ...input, ...target } : input);
  if (!await musicIdentityCurrent(identityRevision) || directory !== currentWorkspaceDirectory()) throw new Error("账号或工程已变化");
  return result;
}
/** 音源要传到所选模型的付费账号下，由宿主按模型编号判断。准备上传要几秒，开始时就取好，免得中途换了账号。 */
function sourceModel() {
  const modelId = data.value.musicDraft.modelId;
  return modelId ? { modelId } : {};
}
const maxDirectMusicSourceBytes = 20 * 1024 * 1024;
const maxDirectMusicSourceSeconds = 600;

async function probeAudioElementDuration(src: string): Promise<number | undefined> {
  return new Promise(resolve => {
    const audio = document.createElement("audio");
    const finish = (seconds?: number) => {
      clearTimeout(timer);
      audio.onloadedmetadata = null;
      audio.onerror = null;
      audio.removeAttribute("src");
      audio.load();
      resolve(seconds);
    };
    const timer = setTimeout(() => finish(undefined), 5000);
    audio.preload = "metadata";
    audio.onloadedmetadata = () => finish(Number.isFinite(audio.duration) && audio.duration > 0 ? audio.duration : undefined);
    audio.onerror = () => finish(undefined);
    audio.src = src;
  });
}

async function sourceUpload(file: File, requestId: string) {
  const target = sourceModel();
  if (!file.size) throw new Error("不能上传空音频文件");
  if (file.size > maxDirectMusicSourceBytes) throw new Error("来源音频大小不能超过 20 MiB");
  const opMaxSeconds = data.value.musicDraft.op === "cover" || data.value.musicDraft.op === "extend" ? 480 : maxDirectMusicSourceSeconds;
  const objectUrl = URL.createObjectURL(file);
  try {
    const seconds = await probeAudioElementDuration(objectUrl);
    if (seconds !== undefined && seconds > opMaxSeconds) {
      throw new Error(opMaxSeconds === 480 ? "翻唱和续写的来源音频时长不能超过 8 分钟（480 秒）" : "来源音频时长不能超过 600 秒（10 分钟）");
    }
  } finally {
    URL.revokeObjectURL(objectUrl);
  }
  refreshMusicIdentity();
  const identityRevision = await captureMusicIdentity();
  const directory = currentWorkspaceDirectory();
  if (!directory || !nodeAiHost) throw new Error("请先选择工作目录");
  await nodeAiHost.prepare(directory);
  if (!await musicIdentityCurrent(identityRevision)) throw new Error("账号或工程已变化");
  const path = await files.uploadFile(file);
  if (!await musicIdentityCurrent(identityRevision)) throw new Error("账号或工程已变化");
  // ACT: 上传时携带当前操作类型，供宿主对分轨提取类非二次创作操作豁免上传预处理。
  const result = await ai.musicRequest<Awaited<ReturnType<InstanceType<typeof musicSources>["$props"]["upload"]>>>(directory, "uploads/create", { path, requestId, op: data.value.musicDraft.op, ...target });
  if (!await musicIdentityCurrent(identityRevision)) throw new Error("账号或工程已变化");
  return result;
}
// ACT: 每次提交都为连线音频经直连网关新建来源上传，避免复用已过期或文件已变化的来源；重复提交会重新上传，最多等待 2 分钟处理完成。
async function uploadConnectedAudio(audio: NodeMediaValue, identityRevision: number, op?: string): Promise<MusicSource> {
  const target = sourceModel();
  const directory = currentWorkspaceDirectory();
  if (!directory || !nodeAiHost) throw new Error("请先选择工作目录");
  if (connectedAudioUrl.value) {
    const opMaxSeconds = op === "cover" || op === "extend" ? 480 : maxDirectMusicSourceSeconds;
    const seconds = await probeAudioElementDuration(connectedAudioUrl.value);
    if (seconds !== undefined && seconds > opMaxSeconds) {
      throw new Error(opMaxSeconds === 480 ? "翻唱和续写的连线音频时长超过 8 分钟（480 秒）上限，请先剪辑后再提交" : "连线音频时长超过 600 秒（10 分钟）上限，请先剪辑后再提交");
    }
  }
  await nodeAiHost.prepare(directory);
  const requestId = crypto.randomUUID();
  let upload = await ai.musicRequest<NodeMusicUpload>(directory, "uploads/create", { path: audio.url, requestId, op, ...target });
  const deadline = Date.now() + 120000;
  for (;;) {
    if (!await musicIdentityCurrent(identityRevision) || directory !== currentWorkspaceDirectory()) throw new Error("账号或工程已变化，请重新操作");
    if (upload.state === "ready" && upload.uploadId) return { kind: "upload", uploadId: upload.uploadId };
    if (!["unknown", "awaiting_content", "processing"].includes(upload.state) || Date.now() > deadline) throw new Error(upload.error || "连线音频上传未完成，请稍后重试");
    if (upload.state !== "awaiting_content") await new Promise(resolve => setTimeout(resolve, 1000));
    upload = await ai.musicRequest<NodeMusicUpload>(directory, upload.state === "awaiting_content" ? "uploads/content" : "uploads/status", { requestId });
  }
}
function refreshMusicCatalog() { invalidateNodeModels("media"); void loadMusicFeatures(); void refreshProviderModels(); }
// 展开时刷新模型目录，复用进行中的请求，不重载音乐功能配置。
function loadMusicModels() {
  if (!modelsRequest) invalidateNodeModels("media");
  loadModels().catch(error => showNodeError(error, "模型读取失败"));
}

// 只有关联账号的模型能上传音源时，要等它们读到才知道。
function retryMusicFeatures() { if (musicFeaturesReady.value && !musicFeatures.value.sourceUpload) void loadMusicFeatures(); }

async function loadMusicFeatures() {
  const revision = ++musicFeaturesRevision;
  musicFeaturesReady.value = false;
  musicFeatures.value = { sifeng: false, neteaseLyrics: false, bilibiliAudio: false, sourceUpload: false, workSources: false };
  closeNetease();
  try {
    const directory = currentWorkspaceDirectory();
    if (!directory) throw new Error("请先选择工作目录");
    const siteId = nodeAiHost?.siteId();
    const config = await ai.musicRequest<typeof musicFeatures.value>(directory, "config");
    if (disposed || revision !== musicFeaturesRevision || directory !== currentWorkspaceDirectory() || siteId !== nodeAiHost?.siteId()) return;
    musicFeatures.value = config;
  } catch (error) { if (!disposed && revision === musicFeaturesRevision) showNodeError(error, "音乐功能配置读取失败"); }
  finally { if (!disposed && revision === musicFeaturesRevision) musicFeaturesReady.value = true; }
}

onMounted(() => {
  window.addEventListener("coda:plugin-installed", refreshProviderModels);
  window.addEventListener("coda:cloud-site-changed", refreshProviderModels);
  window.addEventListener("coda:linked-models-ready", refreshProviderModels);
  window.addEventListener("coda:linked-models-ready", retryMusicFeatures);
  window.addEventListener("coda:cloud-site-changed", loadVisionModels);
  window.addEventListener("coda:cloud-site-changed", loadMusicFeatures);
  window.addEventListener("coda:account-authenticated", loadMusicFeatures);
  window.addEventListener("coda:cloud-site-changed", refreshMusicIdentity);
  window.addEventListener("coda:account-authenticated", onMusicAccountChanged);
  refreshMusicIdentity();
  void refreshProviderModels();
  void loadVisionModels();
  void loadMusicFeatures();
  resumeGeneration();
});
onScopeDispose(() => {
  disposed = true;
  musicFeaturesRevision++;
  closeNetease();
  window.removeEventListener("coda:plugin-installed", refreshProviderModels);
  window.removeEventListener("coda:cloud-site-changed", refreshProviderModels);
  window.removeEventListener("coda:linked-models-ready", refreshProviderModels);
  window.removeEventListener("coda:linked-models-ready", retryMusicFeatures);
  window.removeEventListener("coda:cloud-site-changed", loadVisionModels);
  window.removeEventListener("coda:cloud-site-changed", loadMusicFeatures);
  window.removeEventListener("coda:account-authenticated", loadMusicFeatures);
  window.removeEventListener("coda:cloud-site-changed", refreshMusicIdentity);
  window.removeEventListener("coda:account-authenticated", onMusicAccountChanged);
  musicIdentityEvent++;
  generationController?.abort();
  recoveryController?.abort();
  for (const queries of musicQueries.values()) for (const query of queries.controllers) query.abort();
});

async function refreshProviderModels(event?: Event) {
  if (event?.type === "coda:plugin-installed" && (event as CustomEvent<{ type?: string }>).detail?.type !== "provider") return;
  modelsRefreshPending = true;
  if (disposed || busy.value) return;
  try {
    await modelsRequest;
    if (disposed || busy.value) return;
    modelsRefreshPending = false;
    await loadModels();
  } catch (error) {
    if (!disposed) showNodeError(error, "模型读取失败");
  }
}

function loadModels() {
  if (modelsRequest) return modelsRequest;
  modelsLoading.value = true;
  modelsRequest = media.listModels().then(items => {
    if (disposed) return;
    if (busy.value) {
      modelsRefreshPending = true;
      return;
    }
    models.value = items.filter(item => item.type === "audio");
    // ACT: 仅空配置选择默认模型，临时不可用的模型保持原选择，避免静默换供应商。
    if (!data.value.model) {
      const own = autoModels(speechModels.value);
      const first = own.find(item => item.vendor === "seedAudio") ?? own[0];
      data.value.model = first ? first.modelId : "";
    }
  }).finally(() => {
    modelsLoading.value = false;
    modelsRequest = undefined;
  });
  return modelsRequest;
}

let visionModelsRevision = 0;
async function loadVisionModels() {
  const revision = ++visionModelsRevision;
  const site = nodeAiHost?.siteId();
  visionModelsLoading.value = true;
  try {
    const items = await ai.getModels();
    if (disposed || revision !== visionModelsRevision || site !== nodeAiHost?.siteId()) return;
    visionModels.value = items.filter(item => isGeminiFamilyModel(item.modelId));
    // 只给空配置选默认模型，选过的暂时不在目录里也不动。
    if (!readNodeModelId(data.value.visionModel)) data.value.visionModel = selectVisionModelId(autoModels(items));
  } catch (error) {
    if (!disposed && revision === visionModelsRevision) showNodeError(error, "视觉模型读取失败");
  } finally {
    if (revision === visionModelsRevision) visionModelsLoading.value = false;
  }
}

async function analyzeVisualForMusic(signal?: AbortSignal, fromStartMusic = false) {
  if (analyzingVision.value || (!fromStartMusic && (busy.value || !!data.value.musicTaskId)) || disposed) {
    throw new Error("视觉分析正在进行");
  }
  analyzingVision.value = true;
  let workspace: ReturnType<typeof files.getWorkspaceFiles> | undefined;
  let tempDir = "";
  try {
    signal?.throwIfAborted();
    const visual = refList.value.find(item => item.dataType === "VIDEO" && item.value) ?? refList.value.find(item => item.dataType === "IMAGE" && item.value);
    const model = selectedMusicModel.value;
    if (!visual?.value || !model?.music || !model.music.operations.includes("generate")) throw new Error("请选择支持生成的音乐模型并连接视觉素材");
    if (!visionModels.value.length) await loadVisionModels();
    signal?.throwIfAborted();
    const modelId = readNodeModelId(data.value.visionModel);
    if (!resolveModelChoice(modelId, visionModels.value)) throw new Error(modelId && visionModels.value.length ? `视觉理解${offlineModelHint}` : "请选择视觉理解模型");
    const key = currentVisionKey.value;
    workspace = files.getWorkspaceFiles();
    const sourceDirectory = currentWorkspaceDirectory();
    const { directory } = await workspace.list();
    signal?.throwIfAborted();
    const references: Extract<NodeOutput, { dataType: "IMAGE" | "VIDEO" }>[] = [];
    if (visual.dataType === "IMAGE") references.push({ dataType: "IMAGE", value: visual.value as NodeMediaValue });
    else if (visual.dataType === "VIDEO") {
      tempDir = `assets/${id}/vlmFrames${crypto.randomUUID().replaceAll("-", "")}`;
      const video = document.createElement("video");
      try {
        if (!connectedVideoUrl.value) throw new Error("视频不可预览");
        video.muted = true;
        video.preload = "auto";
        video.src = connectedVideoUrl.value;
        await new Promise<void>((resolve, reject) => {
          const timer = setTimeout(() => reject(new Error("视频加载超时")), 30000);
          const onLoad = () => { clearTimeout(timer); resolve(); };
          const onError = () => { clearTimeout(timer); reject(new Error("无法解码视频")); };
          video.onloadeddata = onLoad;
          video.onerror = onError;
          const abort = () => { clearTimeout(timer); reject(signal?.reason ?? new Error("分析已取消")); };
          signal?.addEventListener("abort", abort, { once: true });
        });
        if (!Number.isFinite(video.duration) || video.duration <= 0 || !video.videoWidth || !video.videoHeight) throw new Error("视频元数据无效");
        for (const parent of ["assets", `assets/${id}`]) {
          await workspace.mkdir(parent).catch(error => { if (error?.response?.data?.data?.code !== "EEXIST") throw error; });
        }
        await workspace.mkdir(tempDir);
        const canvas = document.createElement("canvas");
        const scale = Math.min(1, 640 / Math.max(video.videoWidth, video.videoHeight));
        canvas.width = Math.max(1, Math.round(video.videoWidth * scale));
        canvas.height = Math.max(1, Math.round(video.videoHeight * scale));
        const context = canvas.getContext("2d");
        if (!context) throw new Error("无法创建画布");
        for (const [index, position] of [0.1, 0.35, 0.65, 0.9].entries()) {
          signal?.throwIfAborted();
          await new Promise<void>((resolve, reject) => {
            const timer = setTimeout(() => reject(new Error("视频抽帧超时")), 30000);
            const onSeek = () => { clearTimeout(timer); resolve(); };
            const onError = () => { clearTimeout(timer); reject(new Error("无法读取视频帧")); };
            video.onseeked = onSeek;
            video.onerror = onError;
            const abort = () => { clearTimeout(timer); reject(signal?.reason ?? new Error("分析已取消")); };
            signal?.addEventListener("abort", abort, { once: true });
            video.currentTime = video.duration * position;
          });
          context.drawImage(video, 0, 0, canvas.width, canvas.height);
          const blob = await new Promise<Blob>((resolve, reject) => canvas.toBlob(value => value ? resolve(value) : reject(new Error("无法编码视频帧")), "image/jpeg", 0.82));
          const url = `${tempDir}/frame${index + 1}.jpg`;
          await workspace.write(url, blob, true);
          references.push({ dataType: "IMAGE", value: { url, mimeType: "image/jpeg" } });
        }
      } catch {
        signal?.throwIfAborted();
        references.length = 0;
        try {
          for (const parent of ["assets", `assets/${id}`]) {
            await workspace.mkdir(parent).catch(error => { if (error?.response?.data?.data?.code !== "EEXIST") throw error; });
          }
          await workspace.mkdir(tempDir).catch(error => { if (error?.response?.data?.data?.code !== "EEXIST") throw error; });
          const ffmpeg = await loadFfmpeg(signal);
          const total = effectiveVideoDuration.value ?? 5;
          for (const [index, position] of [0.1, 0.35, 0.65, 0.9].entries()) {
            signal?.throwIfAborted();
            const url = `${tempDir}/ffmpegFrame${index + 1}.jpg`;
            await new Promise<void>((resolve, reject) => {
              const command = ffmpeg((visual.value as NodeMediaValue).url)
                .seekInput(Math.max(0, total * position))
                .noAudio()
                .videoFilters("scale=640:640:force_original_aspect_ratio=decrease")
                .outputOptions("-q:v", "4")
                .frames(1)
                .output(url);
              command.on("error", reject);
              command.on("end", () => resolve());
              command.run();
            });
            references.push({ dataType: "IMAGE", value: { url, mimeType: "image/jpeg" } });
          }
        } catch {
          signal?.throwIfAborted();
          references.length = 0;
          references.push({ dataType: "VIDEO", value: visual.value as NodeMediaValue });
        }
      } finally { video.onloadeddata = null; video.onerror = null; video.onseeked = null; video.removeAttribute("src"); video.load(); }
    }
    const userHint = [
      data.value.musicDraft.prompt?.trim(),
      data.value.musicDraft.style?.trim(),
      ...refList.value.flatMap(item => item.dataType === "STRING" && item.value?.trim() ? [item.value.trim()] : []),
    ].filter(Boolean).join("；");
    const prompts = buildVisionMusicPrompt({ durationSeconds: effectiveVideoDuration.value, userHint, instrumental: data.value.musicDraft.instrumental, mode: data.value.musicDraft.mode, modelFamily: model.modelId });
    const result = await ai.generate({ modelId, directory, references, ...prompts, signal });
    signal?.throwIfAborted();
    if (disposed || key !== currentVisionKey.value || sourceDirectory !== currentWorkspaceDirectory()) throw new Error("视觉分析期间引用或工程已变化");
    const analysis = parseVisionMusicResponse(result.text);
    applyVisionToMusicDraft(data.value.musicDraft, analysis, model.music, effectiveVideoDuration.value);
    data.value.lastVisionKey = currentVisionKey.value;
    data.value.lastVisionSummary = `${analysis.title} · ${analysis.style}`;
    return analysis;
  } finally {
    try {
      if (workspace && tempDir) await workspace.remove(tempDir, true).catch(() => {});
    } finally {
      analyzingVision.value = false;
    }
  }
}

function setAudioOutput(value: { url: string; mimeType: string }) {
  const { text: _text, ...other } = outputs.value;
  outputs.value = { ...other, audio: { dataType: "AUDIO", value } };
}

function selectMusicResult(index: number) {
  const result = data.value.musicResult;
  if (!result) return;
  const { audio: _audio, text: _text, ...other } = outputs.value;
  if (result.kind === "text") {
    const version = result.versions[index];
    if (!version) return;
    outputs.value = { ...other, text: { dataType: "STRING", value: version.text } };
  } else {
    const asset = result.assets.filter(item => item.mediaType === "audio")[index];
    if (!asset) return;
    setAudioOutput({ url: asset.path, mimeType: asset.mimeType });
  }
  data.value.musicSelected = index;
}

function musicTask(requestId = data.value.musicTaskId ?? data.value.musicHistory[0]?.requestId) {
  const task = data.value.musicHistory.find(item => item.requestId === requestId);
  if (!task) throw new Error("没有可查询的原任务");
  return task;
}

function closeNetease() {
  neteaseRevision++;
  neteaseVisible.value = false;
}

function currentWorkspaceDirectory() {
  try { return getWorkspaceDirectory?.(); }
  catch { return undefined; }
}

watch(currentWorkspaceDirectory, (directory, previous) => {
  if (directory === previous) return;
  invalidateMusicIdentity();
  musicIdentity = undefined;
  refreshMusicIdentity();
  void loadMusicFeatures();
}, { flush: "sync" });

watch(() => [data.value.musicDraft, data.value.sifengDraft, currentWorkspaceDirectory()], () => {
  if (neteaseVisible.value) closeNetease();
}, { deep: true, flush: "sync" });

async function openNetease() {
  const revision = ++neteaseRevision;
  const draft = JSON.stringify([data.value.musicDraft, data.value.sifengDraft]);
  const sourceDirectory = currentWorkspaceDirectory();
  const { directory } = await files.getWorkspaceFiles().list();
  if (disposed || revision !== neteaseRevision || sourceDirectory !== currentWorkspaceDirectory() || draft !== JSON.stringify([data.value.musicDraft, data.value.sifengDraft])) return;
  neteaseDirectory = sourceDirectory ?? directory;
  workspaceDirectory.value = directory;
  neteaseVisible.value = true;
}

async function neteaseRequest(url: string, init?: RequestInit) {
  const revision = neteaseRevision;
  const directory = workspaceDirectory.value;
  const current = async () => !disposed && neteaseVisible.value && revision === neteaseRevision
    && (await files.getWorkspaceFiles().list()).directory === directory && revision === neteaseRevision;
  if (!await current()) throw new DOMException("请求已过期", "AbortError");
  const headers = new Headers(init?.headers);
  headers.set("x-coda-workspace", "1");
  const response = await fetch(url, { ...init, headers });
  if (!await current()) throw new DOMException("请求已过期", "AbortError");
  return response;
}

function importNetease(value: { text: string }) {
  if (!neteaseVisible.value || !data.value.sifengDraft.enabled || (getWorkspaceDirectory && currentWorkspaceDirectory() !== neteaseDirectory)) return;
  closeNetease();
  editSifengLyrics(value.text, data.value.musicDraft, data.value.sifengDraft);
}

async function startMusic() {
  if (busy.value || data.value.musicTaskId) throw new Error("请先处理原音乐任务");
  if (data.value.sifengDraft.enabled && data.value.sifengDraft.previous?.japanesePending) throw new Error("日文读音资源尚未就绪，请等待加载完成");
  // 按编号提交，先取最新目录：用户可能刚换了默认分组。
  if (!modelsRequest) invalidateNodeModels("media");
  await loadModels();
  if (busy.value || data.value.musicTaskId || disposed) throw new Error("请先处理原音乐任务");
  musicStarting.value = true;
  try {
    const draft = data.value.musicDraft;
    const model = selectedMusicModel.value;
    if (!model?.music?.operations.includes(draft.op)) throw new Error("请选择当前目录支持此操作的模型");
    if (data.value.sifengDraft.enabled && !isV6MusicModel(model.modelId)) throw new Error("司凤化仅支持 V6 系列模型");
    const category = musicOperations.find(item => item.op === draft.op)?.category;
    const needsAudio = audioTab.value !== "template" && (category === "remix" || category === "stem");
    const sourceAudio = needsAudio ? connectedAudio.value : undefined;
    if (needsAudio && !sourceAudio) throw new Error(`请先将音频上传到工作区，并连线到此卡片后再使用「${category === "stem" ? "人声与分轨" : "改编与续写"}」`);
    if (data.value.sifengDraft.enabled && draft.sources?.length) {
      const base = sifengGenerateModel.value?.music;
      if (!base || !pairMusicModels(base, model.music)) throw new Error("没有同家族的司凤翻唱模型，请选择匹配模型");
    }
    refreshMusicIdentity();
    const identityRevision = await captureMusicIdentity();
    if (effectiveVideoDuration.value && draft.duration === undefined) draft.duration = clampMusicDuration(effectiveVideoDuration.value, model.music);
    const missing = draft.mode === "custom"
      ? !draft.style?.trim() || (model.music.sources.max === 0 && !draft.title?.trim())
      : model.music.sources.max > 0
        ? (!draft.style?.trim() && !draft.lyrics?.trim() && !draft.sources?.length)
        : !draft.prompt?.trim();
    if (hasVisualReference.value && draft.op === "generate" && (currentVisionKey.value !== data.value.lastVisionKey || missing)) await analyzeVisualForMusic(undefined, true);
    if (!await musicIdentityCurrent(identityRevision)) throw new Error("账号或工程已变化，请重新操作");
    const submitted = sourceAudio ? { ...draft, sources: [await uploadConnectedAudio(sourceAudio, identityRevision, draft.op), ...(draft.op === "mashup" || draft.op === "inspire" ? draft.sources ?? [] : [])] } : draft;
    const input = buildMusicInput({ ...submitted, modelId: model.modelId }, model.music);
    const { directory } = await files.getWorkspaceFiles().list();
    if (!await musicIdentityCurrent(identityRevision)) throw new Error("账号或工程已变化，请重新操作");
    const requestId = crypto.randomUUID();
    musicRevision++;
    data.value.musicHistory.unshift({ requestId, directory, draft: JSON.parse(JSON.stringify(submitted)), state: "提交中", createdAt: Date.now() });
    data.value.musicDirectory = directory;
    data.value.musicTaskId = requestId;
    const controller = new AbortController();
    generationController = controller;
    musicController = controller;
    generation = generationState.run(async () => {
      const result = await media.submit({ directory, requestId }, input, controller.signal);
      if (!await musicIdentityCurrent(identityRevision) || data.value.musicTaskId !== requestId) return;
      musicTask(requestId).state = "succeeded";
      data.value.musicResult = result;
      data.value.musicTaskId = undefined;
      selectMusicResult(0);
    }).catch(async error => {
      if (!await musicIdentityCurrent(identityRevision) || data.value.musicTaskId !== requestId) return;
      const task = musicTask(requestId);
      const err = error && typeof error === "object"
        ? (error as { data?: unknown; terminal?: unknown; recoveryAfter?: unknown; state?: unknown; taskId?: unknown })
        : undefined;
      const evidence = err?.data;
      const notCreated = !!evidence && typeof evidence === "object" && "taskNotCreated" in evidence && evidence.taskNotCreated === true && "requestId" in evidence && evidence.requestId === requestId;
      const terminalState = err?.terminal === true && err.recoveryAfter !== true && err.taskId === requestId && (err.state === "failed" || err.state === "cancelled")
        ? err.state
        : undefined;
      if (notCreated || terminalState) {
        task.state = terminalState ?? "failed";
        data.value.musicTaskId = undefined;
      } else {
        task.state = "待查询";
      }
      task.error = error instanceof Error ? error.message : String(error);
    }).finally(() => {
      if (generationController === controller) generationController = undefined;
      if (musicController === controller) musicController = undefined;
    });
    return { status: "generating", requestId };
  } finally { musicStarting.value = false; }
}

async function queryMusic(requestId = data.value.musicTaskId, signal?: AbortSignal) {
  const task = musicTask(requestId);
  if (stoppingTaskId === task.requestId || (recoveryTaskId === task.requestId && !signal) || (generating.value && data.value.musicTaskId === task.requestId)) throw new Error("音乐任务正在处理，请稍后查询");
  const queries = musicQueries.get(task.requestId) ?? { revision: 0, controllers: new Set<AbortController>() };
  musicQueries.set(task.requestId, queries);
  const queryRevision = ++queries.revision;
  for (const previous of queries.controllers) previous.abort();
  const queryController = new AbortController();
  queries.controllers.add(queryController);
  const querySignal = signal ? AbortSignal.any([signal, queryController.signal]) : queryController.signal;
  try {
    const activeAtStart = data.value.musicTaskId;
    const revision = musicRevision;
    refreshMusicIdentity();
    const identityRevision = await captureMusicIdentity();
    querySignal.throwIfAborted();
    if (revision !== musicRevision || activeAtStart !== data.value.musicTaskId) throw new Error("音乐任务上下文已变化");
    const status = await ai.musicStatus(task.directory, task.requestId, querySignal);
    querySignal.throwIfAborted();
    if (!await musicIdentityCurrent(identityRevision) || revision !== musicRevision || activeAtStart !== data.value.musicTaskId || queryRevision !== queries.revision) throw new Error("音乐任务上下文已变化");
    querySignal.throwIfAborted();
    task.state = status.state === "unknown" ? "待查询" : status.state ?? "等待中";
    task.error = status.result?.code === 200 ? "" : status.result?.message ?? "";
    if (status.result?.code === 200 && status.result.data && (!activeAtStart || activeAtStart === task.requestId)) {
      data.value.musicResult = Array.isArray(status.result.data) ? { kind: "media", assets: status.result.data } : status.result.data;
      if (data.value.musicTaskId === task.requestId) data.value.musicTaskId = undefined;
      selectMusicResult(0);
    } else if (["failed", "cancelled"].includes(status.state ?? "") && data.value.musicTaskId === task.requestId) {
      data.value.musicTaskId = undefined;
    }
    return status;
  } finally {
    queries.controllers.delete(queryController);
    if (!queries.controllers.size && musicQueries.get(task.requestId) === queries) musicQueries.delete(task.requestId);
  }
}
async function recoverMusic(requestId = data.value.musicTaskId) {
  if (recoveryController || stoppingTaskId || generating.value || musicStarting.value) throw new Error("音乐任务正在处理，请稍后再恢复");
  const task = musicTask(requestId);
  const previousTaskId = data.value.musicTaskId;
  if (previousTaskId && previousTaskId !== task.requestId) throw new Error("请先处理当前音乐任务");
  data.value.musicTaskId = task.requestId;
  const activeAtStart = task.requestId;
  const revision = musicRevision;
  const controller = new AbortController();
  recoveryController = controller;
  recoveryTaskId = task.requestId;
  for (const query of musicQueries.get(task.requestId)?.controllers ?? []) query.abort();
  let recoverySent = false;
  const finishRecovery = () => {
    if (controller.signal.aborted && !disposed && revision === musicRevision && data.value.musicTaskId === task.requestId && task.state === "running") {
      task.state = "待查询";
      task.error = "已停止跟踪，请查询原任务";
      ai.musicTrackingUnavailable(task.directory, task.requestId, task.error);
    }
    if (recoveryController === controller) {
      recoveryController = undefined;
      recoveryTaskId = undefined;
    }
  };
  try {
    refreshMusicIdentity();
    const identityRevision = await captureMusicIdentity();
    controller.signal.throwIfAborted();
    if (revision !== musicRevision || activeAtStart !== data.value.musicTaskId) throw new Error("音乐任务上下文已变化");
    recoverySent = true;
    const result = await media.resume(task, controller.signal);
    controller.signal.throwIfAborted();
    if (!await musicIdentityCurrent(identityRevision) || revision !== musicRevision || activeAtStart !== data.value.musicTaskId) {
      controller.abort();
      throw new Error("音乐任务上下文已变化");
    }
    controller.signal.throwIfAborted();
    task.state = "running";
    task.error = "";
    const firstStatus = await queryMusic(task.requestId, AbortSignal.any([controller.signal, AbortSignal.timeout(10000)])).catch(() => undefined);
    if (controller.signal.aborted || disposed || revision !== musicRevision || firstStatus?.result || ["unknown", "failed", "cancelled"].includes(firstStatus?.state ?? "")) {
      finishRecovery();
      return firstStatus ?? result;
    }
    void (async () => {
      let failedAt: number | undefined = firstStatus ? undefined : Date.now();
      try {
        while (!controller.signal.aborted) {
          try {
            const status = await queryMusic(task.requestId, AbortSignal.any([controller.signal, AbortSignal.timeout(10000)]));
            failedAt = undefined;
            if (status.result || ["unknown", "failed", "cancelled"].includes(status.state ?? "")) return;
          } catch (error) {
            if (controller.signal.aborted || disposed || revision !== musicRevision || activeAtStart !== data.value.musicTaskId) return;
            failedAt ??= Date.now();
            if (Date.now() - failedAt >= 90000) {
              task.state = "待查询";
              task.error = "音乐任务状态暂时不可用，请查询原任务";
              ai.musicTrackingUnavailable(task.directory, task.requestId, task.error);
              return;
            }
          }
          await new Promise<void>(resolve => {
            const finish = () => { clearTimeout(timer); controller.signal.removeEventListener("abort", finish); resolve(); };
            const timer = setTimeout(finish, 1000);
            controller.signal.addEventListener("abort", finish, { once: true });
            if (controller.signal.aborted) finish();
          });
        }
      } finally {
        finishRecovery();
      }
    })();
    return firstStatus ?? result;
  } catch (error) {
    if (recoverySent && !disposed && revision === musicRevision && data.value.musicTaskId === task.requestId && task.state !== "succeeded") {
      task.state = "待查询";
      task.error = "音乐任务恢复结果待确认，请查询原任务";
      ai.musicTrackingUnavailable(task.directory, task.requestId, task.error);
    } else if (!recoverySent && !previousTaskId && data.value.musicTaskId === task.requestId) {
      data.value.musicTaskId = undefined;
    }
    finishRecovery();
    throw error;
  }
}
async function stopMusic() {
  if (!data.value.musicTaskId) throw new Error("没有正在跟踪的音乐任务");
  const task = musicTask(data.value.musicTaskId);
  if (stoppingTaskId) throw new Error("音乐任务正在停止跟踪");
  stoppingTaskId = task.requestId;
  recoveryController?.abort();
  for (const query of musicQueries.get(task.requestId)?.controllers ?? []) query.abort();
  try {
    refreshMusicIdentity();
    const identityRevision = await captureMusicIdentity();
    if (data.value.musicTaskId !== task.requestId) throw new Error("音乐任务上下文已变化");
    await ai.stopMusic(task.directory, task.requestId);
    if (!await musicIdentityCurrent(identityRevision) || data.value.musicTaskId !== task.requestId) throw new Error("音乐任务上下文已变化");
    task.state = "已停止跟踪";
    musicRevision++;
    data.value.musicTaskId = undefined;
    recoveryController?.abort();
    generationController?.abort();
    await generation;
  } finally {
    if (stoppingTaskId === task.requestId) stoppingTaskId = undefined;
  }
}

async function startGeneration() {
  if (busy.value || disposed) throw new Error("音频正在处理或节点已关闭，请稍后重试");
  const input = generationInput.value;
  if (!input) throw new Error("请先选择音频模型");
  if (!generationPrompt.value) throw new Error("请输入生成提示词或待朗读文本");
  if (!referencesAllowed(refList.value)) throw new Error("图片和音频不能同时引用，且合计最多引用一个；文本数量不限");
  if (refList.value.some(item => item.value === undefined)) throw new Error("引用节点暂无内容，请先补充引用内容");
  if (!formatOptions.includes(data.value.format)) throw new Error("请重新选择有效的输出格式");
  const workspace = files.getWorkspaceFiles();
  const controller = new AbortController();
  generationController = controller;
  // 停止时取消，卸载只停止跟踪，重新打开节点后续查。
  generation = generationState.run(async () => {
    const { directory } = await workspace.list();
    controller.signal.throwIfAborted();
    const task = pendingTask.begin(directory, input.modelId, input.prompt);
    await pendingTask.track(task, controller.signal, async () => applyGeneratedAudio(await speech.submit(task, input, controller.signal)));
  }).catch(error => showNodeError(error, "音频生成失败")).finally(() => {
    if (generationController === controller) generationController = undefined;
  });
  return { status: "generating" };
}

function applyGeneratedAudio([result]: { path: string; mimeType: string }[]) {
  if (!result) throw new Error("供应商未返回音频");
  setAudioOutput({ url: result.path, mimeType: result.mimeType });
}

function resumeGeneration() {
  const task = pendingTask.current();
  if (!task || generating.value || disposed) return;
  const controller = new AbortController();
  generationController = controller;
  generation = generationState.run(() => pendingTask.track(task, controller.signal, async () => applyGeneratedAudio(await speech.resume(task, controller.signal))))
    .catch(error => showNodeError(error, "音频生成失败"))
    .finally(() => {
      if (generationController === controller) generationController = undefined;
    });
}

function stopGeneration() {
  pendingTask.stop();
  generationController?.abort();
}

async function replaceOutput(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file || busy.value || disposed) return;
  if (!file.type.startsWith("audio/")) return void showNodeError("请选择音频文件", "音频替换失败");
  if (!file.size || file.size > 100 * 1024 * 1024) return void showNodeError("音频不能为空且不能超过 100 MB", "音频替换失败");
  uploading.value = true;
  try {
    const workspace = files.getWorkspaceFiles();
    const url = await files.uploadFile(file);
    if (disposed) {
      await workspace.remove(url);
      return;
    }
    // ACT: 替换不删除旧音频，保留复制节点与撤销记录的文件引用。
    setAudioOutput({ url, mimeType: file.type });
  } catch (error) {
    showNodeError(error, "音频替换失败");
  } finally {
    uploading.value = false;
  }
}

// 音乐结果列表按当前输出切换对应播放器，其余情况切换单个预览播放器。
nodeEvent.on("togglePlayback", () => {
  const audio = showMusicAssets.value ? musicContainer.value?.querySelectorAll("audio")[data.value.musicSelected ?? 0] : undefined;
  if (!audio) return void player.value?.togglePlayback();
  if (audio.paused) audio.play().catch(error => showNodeError(error, "音频播放失败"));
  else audio.pause();
});
nodeEvent.on("save", reason => {
  if (uploading.value || (reason === "reload" && busy.value)) throw new Error("音频处理中，请完成或取消后再刷新节点");
});
// 副本不继承进行中的任务，避免两个节点续查同一任务。
nodeEvent.on("copy", () => ({ pendingTask: undefined }));
nodeEvent.on("delete", async () => {
  if (uploading.value) throw new Error("音频正在替换，请稍后删除节点");
  deleting.value = true;
  stopGeneration();
  recoveryController?.abort();
  try {
    await Promise.all([generation, actions.value?.cancelAndWait(), cancelTranscriptionAndWait()]);
    await files.removeNodeFiles();
  } finally {
    deleting.value = false;
  }
});

function getConfig() {
  return {
    config: { modelId: selectedModel.value?.modelId ?? "", format: data.value.format, duration: data.value.duration, videoDuration: effectiveVideoDuration.value },
    models: speechModels.value,
    formats: formatOptions,
    inputLimits: { text: "unlimited", imageOrAudio: 1, video: 1 },
  };
}

nodeTools.register({
  name: "getMusicConfig",
  description: "读取音乐操作、当前模型能力、草稿与原任务状态",
  parameters: z.strictObject({}),
  async execute() {
    await loadModels();
    const task = data.value.musicHistory.find(item => item.requestId === data.value.musicTaskId) ?? data.value.musicHistory[0];
    return { operations: musicOperations, models: models.value.filter(item => item.music), draft: data.value.musicDraft, visionModel: data.value.visionModel, visionModels: visionModels.value, videoDuration: effectiveVideoDuration.value, lastVisionSummary: data.value.lastVisionSummary, taskId: task?.requestId, state: task?.state, error: task?.error, history: data.value.musicHistory };
  },
});
nodeTools.register({
  name: "setMusicConfig",
  description: "根据当前目录设置完整音乐草稿；不提交任务",
  parameters: z.strictObject({ draft: z.record(z.string(), z.unknown()), visionModel: z.string().min(1).optional() }),
  async execute({ draft, visionModel }) {
    if (busy.value || data.value.musicTaskId) throw new Error("请先处理原音乐任务");
    await loadModels();
    if (visionModel) {
      await loadVisionModels();
      if (!visionModels.value.some(item => item.modelId === visionModel)) throw new Error("请选择有效的视觉模型");
    }
    const model = typeof draft.modelId === "string" ? resolveModelChoice(draft.modelId, models.value) : undefined;
    if (!model?.music) throw new Error("模型不在当前音乐目录中");
    const input = buildMusicInput({ ...draft, modelId: model.modelId } as MusicDraft, model.music);
    const supplied = Object.keys(draft).filter(key => (draft as Record<string, unknown>)[key] !== undefined);
    if (supplied.some(key => !(key in input))) throw new Error("草稿包含操作或模型不支持的字段");
    setAudioTab(hasVisualReference.value ? "vision" : "music");
    // 存原来的编号，提交时再按最新目录换算。
    data.value.musicDraft = { ...input, modelId: String(draft.modelId) };
    if (visionModel) data.value.visionModel = visionModel;
    return input;
  },
});
nodeTools.register({ name: "analyzeVisualForMusic", description: "分析连线视觉素材并填写音乐草稿", parameters: z.strictObject({}), execute: (_args, { signal }) => analyzeVisualForMusic(signal) });
nodeTools.register({ name: "generateMusic", description: "按当前草稿提交音乐任务，视觉引用会先自动分析", parameters: z.strictObject({}), execute: () => startMusic() });
nodeTools.register({ name: "getMusicStatus", description: "只读查询指定原音乐任务，默认当前或最近任务", parameters: z.strictObject({ requestId: z.string().min(1).optional() }), execute: ({ requestId }) => queryMusic(requestId) });
nodeTools.register({ name: "recoverMusic", description: "显式恢复指定原音乐任务，默认当前或最近任务，不重新提交", parameters: z.strictObject({ requestId: z.string().min(1).optional() }), execute: ({ requestId }) => recoverMusic(requestId) });
nodeTools.register({ name: "stopMusic", description: "停止跟踪原音乐任务", parameters: z.strictObject({}), execute: () => stopMusic() });

nodeTools.register({
  name: "getConfig",
  description: "读取此音频生成节点的配置、可选音频模型、输出格式与输入数量限制，不含密钥；文本不限，图片与音频互斥且合计最多一个；当前协议不接受语种或采样率参数",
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
  description: "修改音频生成模型或格式；先用 getConfig 查询选项，modelId 必须来自当前目录；不接受语种或采样率参数，不修改提示词、不启动生成",
  parameters: z.object({
    modelId: z.string().min(1).optional(),
    language: z.string().optional(),
    sampleRate: z.number().int().positive().optional(),
    format: z.string().optional(),
    duration: z.number().int().min(1).max(3600).optional(),
  }),
  async execute(args, { signal }) {
    signal?.throwIfAborted();
    if (busy.value || disposed) throw new Error("音频正在处理或节点已关闭，请稍后修改配置");
    await loadModels();
    signal?.throwIfAborted();
    if (busy.value || disposed) throw new Error("音频正在处理或节点已关闭，请稍后修改配置");
    const choice = args.modelId === undefined ? selectedModel.value : resolveModelChoice(args.modelId, speechModels.value);
    if (!choice) throw new Error("请选择 getConfig 返回的有效音频模型");
    if (args.language !== undefined || args.sampleRate !== undefined) throw new Error("当前音频协议不支持语种或采样率设置，请移除这些参数");
    if (args.format !== undefined && !formatOptions.includes(args.format)) throw new Error("请选择 getConfig 返回的有效输出格式");
    data.value.model = choice.modelId;
    if (args.format !== undefined) data.value.format = args.format;
    if (args.duration !== undefined) data.value.duration = args.duration;
    return getConfig();
  },
});
nodeTools.register({
  name: "setPrompt",
  description: "修改此节点的音频生成提示词或待朗读文本，支持 {{ref 1}} 等参考标记；只修改文本，不启动生成",
  parameters: z.object({ prompt: z.string() }),
  execute({ prompt }) {
    if (deleting.value || disposed) throw new Error("节点正在删除或已关闭，请稍后修改");
    data.value.prompt = prompt;
    data.value.promptModel = prompt.split("\n").map(text => [{ type: "Write", text }]);
    return { prompt };
  },
});
nodeTools.register({
  name: "generateAudio",
  description: "使用当前提示词、模型、格式和可选参考图片或音频启动后台生成；图片与音频互斥且合计最多一个，文本不限；不接受语种或采样率参数；立即返回已开始，用 getGenerationStatus 查询结果、cancelGeneration 停止",
  parameters: z.object({}),
  execute(_args, { signal }) {
    signal?.throwIfAborted();
    return startGeneration();
  },
});
</script>

<style scoped lang="scss">
.audioContent {
  position: relative;
  flex: 1;
  min-height: calc(144px * var(--nodeCardScale, 1));
  display: flex;
  align-items: center;

  .musicAssets { display: grid; gap: var(--uiSpace8); width: 100%; min-width: 0; }
  .audioPreview { display: block; width: 100%; border-radius: var(--uiRadiusSm); }
  :deep(.el-loading-mask) { pointer-events: none; }
}
.taskBar {
  display: grid;
  gap: var(--uiSpace6);
  margin-top: var(--uiSpace8);
  padding: var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);

  > div {
    p { margin: var(--uiSpace4) 0 0; overflow-wrap: anywhere; }
  }
}

.promptCard {
  .promptHeaderBar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace10);
    margin-bottom: var(--uiSpace12);
  }

  .speechGuide {
    margin: 0 0 var(--uiSpace10);
    padding: 7px 10px;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: 1.5;
  }

  .audioModes {
    display: inline-flex;
    flex-shrink: 0;
    gap: var(--uiSpace2);
    padding: var(--uiSpace2);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);

    button {
      padding: 5px 14px;
      border: 0;
      border-radius: var(--uiRadiusFull);
      color: var(--uiTextSecondary);
      background: transparent;
      font-size: var(--uiFontLabel);
      font-weight: 500;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover:not(:disabled) {
        color: var(--uiTextPrimary);
      }

      &:focus-visible:not(:disabled) {
        outline: none;
        background: var(--uiFocusPlate);
        color: var(--uiTextPrimary);
      }

      &:disabled {
        opacity: 0.4;
        cursor: not-allowed;
      }

      &.selected {
        color: var(--uiTextPrimary);
        background: var(--uiBgElevated);
        box-shadow: none;
      }
    }
  }

  .visualSection {
    min-width: 0;
  }

  .visualToolbar {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    padding-bottom: var(--uiSpace8);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontLabel);

    .visualMetaRow {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace8) var(--uiSpace10);

      .visualTitleGroup {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);

        strong {
          font-size: var(--uiFontBodySm);
          font-weight: 600;
        }

        .visualBadge {
          padding: 1px var(--uiSpace8);
          border-radius: var(--uiRadiusFull);
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
          font-size: var(--uiFontCaption);
          font-weight: 500;
        }
      }

      .visualDescription {
        margin: 0;
        color: var(--uiTextSecondary);
      }

      .visualSummary {
        margin-left: auto;
        padding: 2px var(--uiSpace8);
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        max-width: 100%;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }

    .visualControlRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);

      .visualFieldLabel {
        flex: 0 0 auto;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
        font-weight: 500;
      }

      .modelSelect {
        flex: 1;
        min-width: 0;

        :deep(.el-select__wrapper) {
          min-height: 30px;
          height: 30px;
        }
      }

      .analyzeButton {
        flex-shrink: 0;
        height: 30px;
        margin: 0;
        padding: 0 12px;
        border-radius: var(--uiRadiusFull);
        font-size: var(--uiFontLabel);
      }
    }
  }

}
</style>
