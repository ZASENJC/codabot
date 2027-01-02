<template>
  <teleport to="body">
    <div ref="panel" class="editorAnchor" :style="position" @keydown.esc.capture.stop="close" @click.stop>
      <promptCard>
        <div v-if="sources.length" class="references">
          <referenceList v-model="items" v-slot="{ item, index, move }">
            <referenceTile :title="item.title" :index="index + 1" :video="item.kind === 'video'"
              @move="move(index, $event)" @remove="emit('remove', item.serial)">
              <mediaPreview v-if="item.url && item.kind && item.kind !== 'audio'" thumbnail
                class="preview" :kind="item.kind" :src="item.url" :alt="item.title" />
              <icon-music v-else-if="item.kind === 'audio'" :size="21" />
              <icon-file-text v-else :size="21" />
            </referenceTile>
          </referenceList>
        </div>
        <musicComposer v-if="music">
          <musicEditor compact :draft="params" :music="caps" operation="generate" :fields="fields"
            :mode="custom ? 'custom' : 'simple'" :disabled="running" @update:mode="params.custom = $event === 'custom'">
            <template v-if="account" #model>
              <div class="field modelField">
                <span class="fieldLabel">音乐模型</span>
                <modelPicker :models="choices" :modelValue="choice?.modelId" :disabled="running" :hint="modelHint"
                  ariaLabel="音乐模型" @change="selectModel" />
              </div>
            </template>
          </musicEditor>
          <span v-if="inputError" class="failure" role="alert">{{ inputError }}</span>
          <div class="composerSubmit">
            <div class="editorActions"><button type="button" @click="close" aria-label="关闭参数面板"><icon-x :size="16" /></button></div>
            <button v-if="!unknown" class="submitButton" :disabled="blocked" @click="submit">
              {{ running ? "生成中" : account ? "开始创作歌曲" : "登录后生成音乐" }}
            </button>
          </div>
        </musicComposer>
        <template v-else>
          <label class="description">画面描述
            <textarea v-model="params.prompt" class="videoPrompt" aria-label="画面描述" rows="3" maxlength="16000" :disabled="running" />
          </label>
          <span v-if="inputError" class="failure" role="alert">{{ inputError }}</span>
          <fieldset v-if="picture && settingsOpen" class="videoOptions pictureOptions" :disabled="running">
            <imageSettings :sizes="picture.sizes" :ratios="picture.ratios" :size="picture.size" :ratio="picture.ratio"
              @update:size="params.size = $event" @update:ratio="params.ratio = $event" />
          </fieldset>
          <fieldset v-if="available && settingsOpen" class="videoOptions" :disabled="running">
            <videoSettings resolutionOrder="catalog"
              :modes="[...available.names.values()]" :entries="options" :ratios="ratios" :audio="choice?.audio"
              :mode="JSON.stringify(available.mode)" :duration="duration" :resolution="resolution"
              :ratio="ratio" @update:ratio="params.ratio = $event" v-model:generateAudio="params.generateAudio"
              @update:mode="params.videoMode = $event" @update:duration="setDuration"
              @update:resolution="params.resolution = $event" />
          </fieldset>
          <div class="promptFooter">
            <modelPicker v-if="account" :models="choices" :modelValue="choice?.modelId" :hint="modelHint" :disabled="running"
              ariaLabel="生成模型" @change="selectModel" />
            <button v-if="choice" class="settings" :aria-expanded="settingsOpen" :aria-label="picture ? '图片生成设置' : '视频生成设置'" @click="settingsOpen = !settingsOpen">
              {{ summary }}
              <icon-adjustments-horizontal :size="16" />
            </button>
            <button aria-label="关闭参数面板" @click="close"><icon-x :size="16" /></button>
            <div class="generationActions">
              <button v-if="!unknown" class="sendButton" :class="{ login: !account }" :disabled="blocked"
                :title="action" :aria-label="action" @click="submit">
                <span v-if="!account">{{ action }}</span><icon-arrow-up :size="18" />
              </button>
            </div>
          </div>
        </template>
        <div v-if="unknown" class="recovery">
          <button @click="emit('recover')"><icon-refresh :size="16" />查询原任务</button>
          <button v-if="card.task?.missing && card.pending?.requestId === card.task.requestId" @click="emit('retry')">
            按原编号重传原素材和参数
          </button>
        </div>
      </promptCard>
    </div>
  </teleport>
</template>

<script setup lang="ts">
import { computed, onMounted, onScopeDispose, ref, watch } from "vue";
import { useNode, useVueFlow } from "@vue-flow/core";
import musicComposer from "@coda/canvas/musicComposer";
import promptCard from "@coda/canvas/promptCard";
import modelPicker from "@coda/canvas/modelPicker";
import referenceList from "@coda/canvas/referenceList";
import referenceTile from "@coda/canvas/referenceTile";
import mediaPreview from "@coda/canvas/mediaPreview";
import musicEditor from "@coda/canvas/musicEditor";
import { songFields } from "@coda/canvas/music";
import { IconAdjustmentsHorizontal, IconArrowUp, IconFileText, IconMusic, IconRefresh, IconX } from "@tabler/icons-vue";
import { isLinkedModel, offlineModelHint } from "@coda/contracts/modelCatalog";
import imageSettings from "@coda/canvas/imageSettings";
import videoSettings from "@coda/canvas/videoSettings";
import { defaultDuration, referenceCounts, videoDurations, videoRatios, videoResolutions } from "@coda/canvas/video";
import { sourceBlob, type Card } from "./board";
import { modelOf, pictureOutput, usesCustom, withTexts } from "./generation";
import { referenceKind, musicReferenceError, pictureReferenceError, videoOptions } from "./references";
import type { Account, Model, Parameters } from "./types";

const props = defineProps<{
  card: Card; account: Account | null; models: Model[]; loading: boolean; sources: Card[];
}>();
const emit = defineEmits<{
  reorder: [serials: number[]]; remove: [serial: number];
  edit: []; login: []; recover: []; retry: []; generate: [params: Parameters];
}>();
const { node } = useNode();
const flow = useVueFlow();
const settingsOpen = ref(false);
const panel = ref<HTMLElement>();
const panelHeight = ref(0);
const position = computed(() => {
  const { x, y, zoom } = flow.viewport.value;
  const { width, height } = flow.dimensions.value;
  const center = x + (node.position.x + node.dimensions.width / 2) * zoom;
  const top = y + node.position.y * zoom;
  const below = top + node.dimensions.height * zoom + 10;
  const ceiling = Math.min(68, height / 4);
  const bottom = height - (height < 500 ? 12 : width <= 960 ? 142 : 80);
  const maxHeight = Math.max(1, bottom - ceiling);
  const minHeight = Math.min(144, maxHeight);
  // 顶部输出工具栏随节点缩放，向上展开时留出工具栏和浮层间距。
  const upperLimit = top - 10 - (props.card.outputs.length ? 52 * zoom : 0);
  const roomAbove = upperLimit - ceiling;
  const roomBelow = bottom - below;
  const openAbove = roomAbove >= minHeight && roomAbove > roomBelow && panelHeight.value > roomBelow;
  const available = Math.min(maxHeight, Math.max(minHeight, openAbove ? roomAbove : bottom - top));
  const size = Math.min(panelHeight.value, available);
  const anchor = openAbove ? upperLimit - size : below;
  return {
    left: Math.max(12, Math.min(center - 330, width - 672)) + "px",
    top: Math.max(ceiling, Math.min(anchor, bottom - size)) + "px",
    "--panelRoom": available + "px",
  };
});
const observer = new ResizeObserver(entries => { panelHeight.value = entries[0].target.clientHeight; });
onMounted(() => { if (panel.value) observer.observe(panel.value); });
onScopeDispose(() => observer.disconnect());
function close() {
  flow.removeSelectedElements();
}

const params = computed(() => props.card.params);
const running = computed(() => props.card.task?.state === "running");
const music = computed(() => props.card.kind === "music");
const choices = computed(() => props.models.filter(item => item.kind === props.card.kind));
const choice = computed(() => modelOf(props.card, props.models));
const modelHint = computed(() => {
  if (props.loading) return "加载模型中";
  if (params.value.modelId) return isLinkedModel(params.value.modelId) ? "关联账号或模型不可用" : offlineModelHint;
  return choices.value.length ? "选择模型" : "当前账号暂无可用模型";
});
const unknown = computed(() => props.card.task?.state === "unknown");
const picture = computed(() => props.card.kind === "picture" && choice.value ? pictureOutput(params.value, choice.value) : undefined);
const blocked = computed(() => running.value || !!inputError.value || (!!props.account && !choice.value)
  || (!!picture.value && !withTexts(params.value.prompt, props.sources).trim()));
const action = computed(() => running.value ? "生成中" : (props.account ? "生成" : "登录后生成") + (props.card.kind === "picture" ? "图片" : "视频"));
const summary = computed(() => (picture.value ? [picture.value.ratio, picture.value.size, "1 张"]
  : [resolution.value, duration.value ? duration.value + "秒" : "", ratio.value]).filter(Boolean).join(" · "));
const caps = computed(() => choice.value?.music);
const custom = computed(() => usesCustom(props.card, choice.value));
const fields = computed(() => songFields(caps.value, custom.value, params.value.instrumental));
watch(params, () => emit("edit"), { deep: true, flush: "sync" });
const inputs = computed(() => props.sources.map(card => {
  const file = sourceBlob(card);
  const kind = file && referenceKind(file.type);
  const title = card.kind === "text" ? card.params.prompt : file instanceof File ? file.name : card.params.title;
  return { source: String(card.serial), serial: card.serial, kind, file, title: ["#" + card.serial, title].filter(Boolean).join(" · ") };
}));
const urls = ref(new Map<Blob, string>());
watch(() => props.sources.map(sourceBlob), (files, _, cleanup) => {
  const addresses = new Map<Blob, string>();
  for (const file of files) {
    if (file && !file.type.startsWith("audio/") && !addresses.has(file)) addresses.set(file, URL.createObjectURL(file));
  }
  urls.value = addresses;
  cleanup(() => addresses.forEach(address => URL.revokeObjectURL(address)));
}, { immediate: true });
const items = computed({
  get: () => inputs.value.map(item => ({ ...item, url: item.file && urls.value.get(item.file) })),
  set: value => emit("reorder", value.map(item => item.serial)),
});
const references = computed(() => inputs.value.flatMap(item => item.kind ? [item.kind] : []));
const available = computed(() => choice.value?.kind === "video"
  ? videoOptions(choice.value, references.value, params.value.videoMode) : undefined);
const options = computed(() => available.value?.entries ?? []);
const inputError = computed(() => {
  if (!choice.value) return;
  if (music.value) return musicReferenceError(choice.value, custom.value, references.value);
  if (picture.value) return pictureReferenceError(choice.value, references.value);
  if (!options.value.length) return references.value.length ? "当前模型不支持此参考素材组合" : "当前模型需要参考素材";
});

const ratios = computed(() => videoRatios(choice.value?.ratios ?? [], choice.value?.adaptiveRequiresInput,
  referenceCounts(references.value)));
const ratio = computed(() => ratios.value.find(value => value === params.value.ratio));
const duration = computed(() => defaultDuration(videoDurations(options.value), params.value.duration));
const resolutions = computed(() => videoResolutions(options.value, duration.value, "catalog"));
const resolution = computed(() => resolutions.value.find(item => item === params.value.resolution) ?? resolutions.value[0]);

function selectModel(modelId: string) {
  Object.assign(params.value, { modelId, duration: undefined, resolution: undefined, size: undefined, ratio: undefined,
    variantId: undefined, generateAudio: undefined, videoMode: undefined });
}

function setDuration(value?: number) {
  params.value.duration = value;
  params.value.resolution = resolution.value;
}

function submit() {
  if (!props.account) return emit("login");
  if (!choice.value || running.value || inputError.value) return;
  const input = { ...params.value, modelId: choice.value.modelId };
  if (custom.value) input.style = withTexts(input.style, props.sources);
  else input.prompt = withTexts(input.prompt, props.sources);
  if (music.value) {
    if (!fields.value.some(field => field.key === "duration")) delete input.duration;
  } else if (picture.value) {
    input.size = picture.value.size || undefined;
    input.ratio = picture.value.ratio || undefined;
  } else {
    input.videoMode = JSON.stringify(available.value?.mode);
    input.duration = duration.value;
    input.resolution = resolution.value;
    input.ratio = ratio.value;
    if (choice.value.audio !== "optional") input.generateAudio = choice.value.audio || undefined;
  }
  emit("generate", input);
}
</script>


<style scoped lang="scss">
.editorAnchor {
  position: fixed;
  z-index: 15;
  width: min(660px, calc(100vw - 24px));
  font-size: var(--uiFontBodySm);
  .promptCard {
    max-height: var(--panelRoom);
    @media (max-width: 960px) { background: var(--uiBgElevated); }
    overflow-y: auto;
    overscroll-behavior: contain;
    .references { margin: 0 0 10px; }
    .failure { color: var(--uiDangerText); overflow-wrap: anywhere; }
    .description { font-size: var(--uiFontLabel); color: var(--uiTextSecondary); }
    .videoPrompt {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBody);
      display: block;
      width: 100%;
      min-height: 76px;
      padding: 4px;
      resize: vertical;
      background: transparent;
      line-height: 1.6;
      margin-bottom: var(--uiSpace8);
      &:focus-visible { outline: none; background: var(--uiFillSubtle); border-radius: var(--uiRadiusSm); }
    }
    .videoOptions {
      display: grid;
      gap: var(--uiSpace12);
      padding: var(--uiSpace12);
      margin: 0 0 10px;
      border-radius: var(--uiRadiusMd);
      border: none;
      min-width: 0;
      background: var(--uiFillSubtle);
      :deep(.sectionLabel) { display: block; font-size: var(--uiFontLabel); margin-bottom: 5px; color: var(--uiTextSecondary); }
      :deep(.outputOptions) { display: flex; gap: 8px; flex-wrap: wrap; }
      :deep(.outputField) { flex: 1; min-width: 88px; }
      :deep(select) { width: 100%; padding: 7px; background: var(--uiBgElevated); border-radius: var(--uiRadiusSm); }
      &.pictureOptions { display: block; }
    }
    .promptFooter {
      display: flex;
      flex-wrap: wrap;
      .settings { font-size: var(--uiFontLabel); }
      .sendButton.login { width: auto; padding: 0 12px; font-size: var(--uiFontBodySm); }
    }
    .recovery { display: flex; flex-wrap: wrap; justify-content: flex-end; margin-top: 8px; }
  }
}
</style>
