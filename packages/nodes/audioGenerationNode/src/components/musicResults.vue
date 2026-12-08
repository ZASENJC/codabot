<template>
  <div v-if="asset" class="musicResult nodrag nopan nowheel">
    <div class="resultHeader">
      <img v-if="coverUrl" :src="coverUrl" alt="" class="cover" />
      <span class="number">#{{ index + 1 }}</span>
      <strong :title="displayTitle">{{ displayTitle }}</strong>
      <a class="downloadLink" :href="audioUrl || undefined" :download="audioName" :aria-disabled="!audioUrl || savingAudio" :aria-busy="savingAudio" draggable="false" :title="savingAudio ? '正在保存…' : `下载音频：${audioName}`" :aria-label="`下载第 ${index + 1} 首音频`" @downloadstate="savingAudio = readDownloadState($event)">
        <icon-loader2 v-if="savingAudio" class="spinning" :size="16" aria-hidden="true" />
        <icon-download v-else :size="16" aria-hidden="true" />
      </a>
      <a v-if="cover" class="downloadLink" :href="coverUrl || undefined" :download="coverName" :aria-disabled="!coverUrl || savingCover" :aria-busy="savingCover" draggable="false" :title="savingCover ? '正在保存…' : `下载封面：${coverName}`" :aria-label="`下载第 ${index + 1} 首封面`" @downloadstate="savingCover = readDownloadState($event)">
        <icon-loader2 v-if="savingCover" class="spinning" :size="16" aria-hidden="true" />
        <icon-photo-down v-else :size="16" aria-hidden="true" />
      </a>
      <button type="button" class="selectButton" :aria-pressed="selected === index" @click="$emit('select', index)">{{ selected === index ? '已选为输出' : '设为当前输出' }}</button>
    </div>
    <audioPlayer v-if="audioUrl" :src="audioUrl" @play="onPlay" @loadedmetadata="$emit('loadedmetadata')" />
  </div>
  <div v-else-if="result?.kind === 'text'" class="textResults nodrag nopan nowheel">
    <article v-for="(version, versionIndex) in result.versions" :key="versionIndex">
      <div class="resultHeader"><strong>{{ version.title || `文本 ${versionIndex + 1}` }}</strong><button type="button" class="selectButton" :aria-pressed="selected === versionIndex" @click="$emit('select', versionIndex)">{{ selected === versionIndex ? '已选为输出' : '设为当前输出' }}</button></div>
      <pre>{{ version.text }}</pre>
    </article>
  </div>
</template>

<script setup lang="ts">
import { computed, getCurrentInstance, ref } from "vue";
import { IconDownload, IconLoader2, IconPhotoDown } from "@tabler/icons-vue";
import type { MusicTaskPayload } from "@coda/media/types";
import { useNode } from "@coda/nodes-scaffold/runtime";
import { showNodeError } from "@coda/node-shared/showNodeError";
import audioPlayer from "@coda/node-audio/audioPlayer";
import { downloadStem, fileExtension } from "../downloadName";

type Asset = Extract<MusicTaskPayload, { kind: "media" }>["assets"][number];
const props = withDefaults(defineProps<{ result?: MusicTaskPayload; asset?: Asset; cover?: Asset; index?: number; selected: number; files: ReturnType<typeof useNode>["files"]; downloadStem?: string }>(), { index: 0 });
const emit = defineEmits<{ select: [index: number]; play: [audio?: HTMLAudioElement]; loadedmetadata: [] }>();
const audioUrl = props.files.useFileUrl(computed(() => props.asset ? { url: props.asset.path, mimeType: props.asset.mimeType } : undefined), error => showNodeError(error, "音频读取失败"));
const coverUrl = props.files.useFileUrl(computed(() => props.cover ? { url: props.cover.path, mimeType: props.cover.mimeType } : undefined), error => showNodeError(error, "封面读取失败"));
const displayTitle = computed(() => props.asset?.music?.title || props.asset?.music?.stemName || `音乐 ${props.index + 1}`);
// 下载名由节点按歌名或节点名统一编排，同名的两首结果带序号区分。
const stem = computed(() => props.downloadStem || downloadStem([displayTitle.value], "音频"));
const audioName = computed(() => props.asset ? `${stem.value}${fileExtension(props.asset.path, props.asset.mimeType)}` : undefined);
const coverName = computed(() => props.cover ? `${stem.value}-封面${fileExtension(props.cover.path, props.cover.mimeType)}` : undefined);
const savingAudio = ref(false);
const savingCover = ref(false);
function readDownloadState(event: Event) { return (event as CustomEvent<boolean>).detail === true; }
const instance = getCurrentInstance();
function onPlay() { emit("play", (instance?.proxy?.$el as HTMLElement | undefined)?.querySelector("audio") ?? undefined); }
</script>

<style scoped lang="scss">
@keyframes downloadSpin {
  to { transform: rotate(360deg); }
}

@media (prefers-reduced-motion: reduce) {
  .downloadLink .spinning { animation: none; }
}

@mixin resultHeader {
  .resultHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;
    margin-bottom: var(--uiSpace8);
    font-size: var(--uiFontLabel);

    strong {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .selectButton {
      flex-shrink: 0;
      padding: 4px 10px;
      border: 0;
      border-radius: var(--uiRadiusFull);
      color: var(--uiBrandText);
      background: var(--uiBrandTint);
      font-weight: 500;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover,
      &:focus-visible {
        outline: none;
        background: var(--uiBrandContainer);
      }
    }

    .downloadLink {
      display: inline-flex;
      flex-shrink: 0;
      align-items: center;
      justify-content: center;
      width: 26px;
      height: 26px;
      border-radius: var(--uiRadiusFull);
      color: var(--uiTextSecondary);
      text-decoration: none;
      user-select: none;
      -webkit-user-select: none;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover,
      &:focus-visible {
        outline: none;
        color: var(--uiTextPrimary);
        background: var(--uiFillDefault);
      }

      &[aria-disabled="true"] {
        color: var(--uiTextDisabled);
        background: none;
        cursor: default;
      }

      &[aria-busy="true"] {
        color: var(--uiTextSecondary);
        cursor: progress;
      }

      .spinning {
        animation: downloadSpin 0.9s linear infinite;
      }
    }

    .number {
      color: var(--uiTextSecondary);
      font-variant-numeric: tabular-nums;
    }

    .cover {
      width: 32px;
      height: 32px;
      border-radius: var(--uiRadiusSm);
      object-fit: cover;
    }
  }
}

.musicResult {
  padding: var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  @include resultHeader;
}

.textResults {
  display: grid;
  gap: var(--uiSpace8);
  margin-top: var(--uiSpace8);

  article {
    padding: var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    @include resultHeader;

    pre {
      margin: 0;
      white-space: pre-wrap;
      overflow-wrap: anywhere;
      font: inherit;
      line-height: 1.6;
    }
  }
}
</style>
