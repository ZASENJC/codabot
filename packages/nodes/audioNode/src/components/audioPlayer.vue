<template>
  <div class="audioPlayer" @keydown.stop>
    <audio ref="audio" :src="src" preload="auto" :aria-label="label" @loadedmetadata="readMetadata" @durationchange="readDuration" @timeupdate="readTime" @play="startProgress(); emit('play')" @pause="stopProgress" @ended="stopProgress" @volumechange="readVolume" @error="mediaError" />
    <div class="waveformPanel" :class="{ unavailable: !duration || failed }">
      <div class="waveformTrack">
        <slot name="track" :duration="duration" :currentTime="currentTime" :peaks="peaks">
          <template v-if="waveformPath">
            <svg v-for="played in [false, true]" :key="String(played)" class="waveform" :class="{ played }" :style="played ? { clipPath: `inset(0 ${100 - progress}% 0 0)` } : undefined" viewBox="0 0 512 100" preserveAspectRatio="none" aria-hidden="true">
              <path :d="waveformPath" />
            </svg>
          </template>
          <span v-else class="waveformStatus">{{ failed ? '无法播放音频' : waveformLoading ? '正在读取波形…' : '当前音频无法显示波形' }}</span>
          <span v-if="duration && !failed" class="playhead" :style="{ left: `${progress}%` }" aria-hidden="true" />
          <input
            class="seekInput nodrag nopan nowheel"
            type="range"
            min="0"
            :max="duration || 1"
            step="0.01"
            :value="currentTime"
            :disabled="!duration || failed"
            aria-label="音频播放进度"
            :aria-valuetext="`${formatTime(currentTime)} / ${formatTime(duration)}`"
            @pointerdown.stop
            @mousedown.stop
            @dblclick.stop
            @input="seek"
            @keydown.space.prevent="togglePlayback" />
        </slot>
      </div>
    </div>
    <div class="playerControls">
      <el-button class="playButton nodrag nopan nowheel" :icon="playing ? IconPlayerPause : IconPlayerPlay" :disabled="!duration || failed" circle :aria-label="playing ? '暂停音频' : '播放音频'" :title="playing ? '暂停' : '播放'" @pointerdown.stop @mousedown.stop @dblclick.stop @click="togglePlayback" />
      <span class="timeLabel"><slot name="time"><span>{{ formatTime(currentTime) }}</span><span class="timeSeparator">/</span>{{ formatTime(duration) }}</slot></span>
      <div class="volumeControl nodrag nopan nowheel" @pointerdown.stop @mousedown.stop @dblclick.stop>
        <el-button class="volumeButton" :icon="muted || !volume ? IconVolumeOff : IconVolume" text circle :disabled="failed" :aria-label="muted || !volume ? '取消静音' : '静音音频'" :title="muted || !volume ? '取消静音' : '静音'" :aria-pressed="muted || !volume" @click="toggleMute" />
        <input class="volumeInput" type="range" min="0" max="100" :value="muted ? 0 : volume" :disabled="failed" aria-label="音频音量" @input="setVolume" />
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { ElButton, ElMessage } from "element-plus";
import { IconPlayerPlay, IconPlayerPause, IconVolume, IconVolumeOff } from "@tabler/icons-vue";
import { getWaveformPeaks } from "../audioWaveform";

const { src, label = "节点音频" } = defineProps<{ src: string; label?: string }>();
const emit = defineEmits<{ loadedmetadata: [event: Event]; play: [] }>();
const audio = ref<HTMLAudioElement>();
const peaks = shallowRef<number[]>([]);
const waveformLoading = ref(false);
const currentTime = ref(0);
const duration = ref(0);
const playing = ref(false);
const failed = ref(false);
const volume = ref(100);
const muted = ref(false);
const progress = computed(() => duration.value ? Math.min(100, Math.max(0, currentTime.value / duration.value * 100)) : 0);
const waveformPath = computed(() => {
  const list = peaks.value;
  if (!list.length) return "";
  let path = "";
  for (let index = 0; index < list.length; index++) {
    const height = Math.max(2, list[index]! * 78);
    const body = Math.max(0, height - 2);
    const x = index * 4 + 1;
    const top = 50 - height / 2 + 1;
    path += `M${x} ${top.toFixed(2)}a1 1 0 0 1 2 0v${body.toFixed(2)}a1 1 0 0 1-2 0Z`;
  }
  return path;
});
let animationFrame = 0;
let disposed = false;

watch(() => src, async (value, _previous, onCleanup) => {
  const controller = new AbortController();
  onCleanup(() => controller.abort());
  audio.value?.pause();
  stopProgress();
  currentTime.value = duration.value = 0;
  failed.value = false;
  peaks.value = [];
  waveformLoading.value = true;
  try {
    const response = await fetch(value, { signal: controller.signal });
    if (!response.ok) throw new Error("无法读取音频");
    const content = await response.arrayBuffer();
    controller.signal.throwIfAborted();
    // ACT: 使用浏览器完整解码后仅保留 128 个峰值；超长素材的解码内存开销可通过服务端分段提取优化。
    const context = new OfflineAudioContext(1, 1, 48000);
    const buffer = await context.decodeAudioData(content);
    controller.signal.throwIfAborted();
    peaks.value = getWaveformPeaks(Array.from({ length: buffer.numberOfChannels }, (_, index) => buffer.getChannelData(index)));
  } catch {
    // ACT: 浏览器能播放但不能解码的格式仍保留播放和定位，波形区域提示不可用。
  } finally {
    if (!controller.signal.aborted) waveformLoading.value = false;
  }
}, { immediate: true });

onBeforeUnmount(() => {
  disposed = true;
  audio.value?.pause();
  stopProgress();
});

function formatTime(value: number) {
  const seconds = Math.floor(Number.isFinite(value) ? Math.max(0, value) : 0);
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

function readDuration() {
  const value = audio.value?.duration ?? 0;
  duration.value = Number.isFinite(value) ? Math.max(0, value) : 0;
}

function readMetadata(event: Event) {
  readDuration();
  emit("loadedmetadata", event);
}

function readTime() {
  currentTime.value = audio.value?.currentTime ?? 0;
}

function updateProgress() {
  readTime();
  animationFrame = requestAnimationFrame(updateProgress);
}

function startProgress() {
  cancelAnimationFrame(animationFrame);
  playing.value = true;
  updateProgress();
}

function stopProgress() {
  cancelAnimationFrame(animationFrame);
  playing.value = false;
  readTime();
}

async function togglePlayback() {
  const element = audio.value;
  if (!element || !duration.value || failed.value) return;
  if (!element.paused) return element.pause();
  try { await element.play(); }
  catch (error) {
    if (!disposed && !(error instanceof DOMException && error.name === "AbortError")) ElMessage.error("音频播放失败");
  }
}

function seek(event: Event) {
  seekTo((event.target as HTMLInputElement).valueAsNumber);
}

function seekTo(value: number) {
  if (!audio.value || !duration.value) return;
  if (!Number.isFinite(value)) return;
  audio.value.currentTime = Math.min(duration.value, Math.max(0, value));
  readTime();
}

function pause() {
  audio.value?.pause();
}

defineExpose({ duration, currentTime, playing, seekTo, pause, togglePlayback });

function readVolume() {
  volume.value = Math.round((audio.value?.volume ?? 1) * 100);
  muted.value = audio.value?.muted ?? false;
}

function setVolume(event: Event) {
  if (!audio.value) return;
  const value = (event.target as HTMLInputElement).valueAsNumber;
  if (!Number.isFinite(value)) return;
  audio.value.volume = Math.min(100, Math.max(0, value)) / 100;
  audio.value.muted = value === 0;
}

function toggleMute() {
  if (!audio.value) return;
  if (!audio.value.volume) audio.value.volume = 1;
  audio.value.muted = !(muted.value || !volume.value);
}

function mediaError() {
  failed.value = true;
  stopProgress();
}
</script>

<style scoped lang="scss">
.audioPlayer {
  width: 100%;
  min-width: 0;
  color: var(--uiTextPrimary);

  audio { display: none; }
  .waveformPanel {
    padding: 10px 14px;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);
    &.unavailable { opacity: 0.65; }

    .waveformTrack {
      position: relative;
      height: 96px;
      .waveform { position: absolute; inset: 0; width: 100%; height: 100%; fill: var(--uiTextTertiary); &.played { fill: var(--uiBrand); } }
      .waveformStatus { position: absolute; inset: 0; display: grid; place-items: center; font-size: var(--uiFontLabel); color: var(--uiTextSecondary); }
      .playhead {
        position: absolute;
        top: 0;
        bottom: 0;
        width: 2px;
        transform: translateX(-50%);
        background: var(--uiBrand);
        pointer-events: none;
        &::before { content: ""; position: absolute; top: 0; left: 50%; width: 8px; height: 8px; border-radius: var(--uiRadiusFull); background: inherit; transform: translate(-50%, -2px); }
      }
      .seekInput {
        position: absolute;
        inset: 0 -6px;
        width: calc(100% + 12px);
        height: 100%;
        margin: 0;
        opacity: 0;
        appearance: none;
        // ACT: 只让位置线附近的滑块接收拖动，波形其余区域交给节点拖拽。
        pointer-events: none;
        touch-action: none;
        &::-webkit-slider-thumb { appearance: none; width: 12px; height: 96px; pointer-events: auto; cursor: ew-resize; }
        &::-moz-range-thumb { width: 12px; height: 96px; border: 0; pointer-events: auto; cursor: ew-resize; }
        &:disabled::-webkit-slider-thumb { pointer-events: none; }
        &:disabled::-moz-range-thumb { pointer-events: none; }
      }
      &:has(.seekInput:focus-visible) { border-radius: var(--uiRadiusSm); background: var(--uiBrandTint); }
    }
  }
  .playerControls {
    display: flex;
    align-items: center;
    gap: var(--uiSpace10);
    padding: var(--uiSpace10) var(--uiSpace2) 0;
    .playButton { width: 30px; height: 30px; border: 0; border-radius: var(--uiRadiusFull); color: var(--uiBrandText); background: var(--uiBrandTint); }
    .timeLabel { display: flex; align-items: center; gap: var(--uiSpace6); white-space: nowrap; font-size: var(--uiFontLabel); font-variant-numeric: tabular-nums; color: var(--uiTextSecondary); > span:first-child { color: var(--uiTextPrimary); } .timeSeparator { opacity: 0.5; } }
    .volumeControl {
      display: flex;
      align-items: center;
      gap: var(--uiSpace4);
      margin-left: auto;
      .volumeButton { width: 26px; height: 26px; padding: var(--uiSpace4); border-radius: var(--uiRadiusFull); }
      .volumeInput { width: 56px; height: 16px; margin: 0; cursor: pointer; accent-color: var(--uiAccent); }
    }
  }
}
</style>
