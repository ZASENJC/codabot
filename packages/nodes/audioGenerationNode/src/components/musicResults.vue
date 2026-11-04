<template>
  <div v-if="asset" class="musicResult nodrag nopan nowheel">
    <div class="resultHeader">
      <img v-if="coverUrl" :src="coverUrl" alt="" class="cover" />
      <span class="number">#{{ index + 1 }}</span>
      <strong>{{ asset.music?.title || asset.music?.stemName || `音乐 ${index + 1}` }}</strong>
      <button type="button" :aria-pressed="selected === index" @click="$emit('select', index)">{{ selected === index ? '已选为输出' : '设为当前输出' }}</button>
    </div>
    <audioPlayer v-if="audioUrl" :src="audioUrl" @play="onPlay" @loadedmetadata="$emit('loadedmetadata')" />
  </div>
  <div v-else-if="result?.kind === 'text'" class="textResults nodrag nopan nowheel">
    <article v-for="(version, versionIndex) in result.versions" :key="versionIndex">
      <div class="resultHeader"><strong>{{ version.title || `文本 ${versionIndex + 1}` }}</strong><button type="button" :aria-pressed="selected === versionIndex" @click="$emit('select', versionIndex)">{{ selected === versionIndex ? '已选为输出' : '设为当前输出' }}</button></div>
      <pre>{{ version.text }}</pre>
    </article>
  </div>
</template>

<script setup lang="ts">
import { computed, getCurrentInstance } from "vue";
import type { MusicTaskPayload } from "@coda/media/types";
import { useNode } from "@coda/nodes-scaffold/runtime";
import { showNodeError } from "@coda/node-shared/showNodeError";
import audioPlayer from "@coda/node-audio/audioPlayer";

type Asset = Extract<MusicTaskPayload, { kind: "media" }>["assets"][number];
const props = withDefaults(defineProps<{ result?: MusicTaskPayload; asset?: Asset; cover?: Asset; index?: number; selected: number; files: ReturnType<typeof useNode>["files"] }>(), { index: 0 });
const emit = defineEmits<{ select: [index: number]; play: [audio?: HTMLAudioElement]; loadedmetadata: [] }>();
const audioUrl = props.files.useFileUrl(computed(() => props.asset ? { url: props.asset.path, mimeType: props.asset.mimeType } : undefined), error => showNodeError(error, "音频读取失败"));
const coverUrl = props.files.useFileUrl(computed(() => props.cover ? { url: props.cover.path, mimeType: props.cover.mimeType } : undefined), error => showNodeError(error, "封面读取失败"));
const instance = getCurrentInstance();
function onPlay() { emit("play", (instance?.proxy?.$el as HTMLElement | undefined)?.querySelector("audio") ?? undefined); }
</script>

<style scoped lang="scss">
@mixin resultHeader {
  .resultHeader {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    margin-bottom: 8px;
    font-size: 12px;

    strong {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    button {
      flex-shrink: 0;
      padding: 4px 8px;
      border: 0;
      border-radius: 6px;
      color: var(--uiBrandText, var(--el-color-primary));
      background: var(--uiBrandTint, var(--el-color-primary-light-9));
      font-weight: 500;
      cursor: pointer;
    }

    .number {
      color: var(--uiTextSecondary, var(--el-text-color-secondary));
    }

    .cover {
      width: 32px;
      height: 32px;
      border-radius: 6px;
      object-fit: cover;
    }
  }
}

.musicResult {
  padding: 10px;
  border: 0;
  border-radius: var(--uiRadiusSm, 8px);
  background: var(--uiFillSubtle, var(--el-fill-color-light));
  @include resultHeader;
}

.textResults {
  display: grid;
  gap: 8px;
  margin-top: 8px;

  article {
    padding: 10px;
    border: 0;
    border-radius: var(--uiRadiusSm, 8px);
    background: var(--uiFillSubtle, var(--el-fill-color-light));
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
