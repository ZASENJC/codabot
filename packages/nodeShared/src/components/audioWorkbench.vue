<template>
  <section class="audioWorkbench" aria-label="音频工具" :aria-busy="busy">
    <header class="sourceBar">
      <div class="sourceInfo">
        <strong class="sourceName">{{ sources.map(item => item.name).join("、") || "未选择音频" }}</strong>
        <span v-if="summary && (tool === 'editor' || tool === 'transform')" class="meta">{{ summary.duration.toFixed(3) }} 秒 · {{ summary.rate }} Hz · {{ summary.channels }} 声道</span>
        <span class="meta">由本机 FFmpeg 处理导出；支持最多 16 个文件，本地新选文件单个不超过 100 MiB，导出结果合计不超过 128 MiB。</span>
      </div>
      <div class="sourceActions">
        <input
          ref="fileInput"
          class="visuallyHidden"
          type="file"
          accept="audio/*,.mp3,.wav,.flac,.aac,.m4a,.ogg,.opus"
          :multiple="tool === 'converter'"
          :disabled="busy"
          @change="selectFiles" />
        <el-button :icon="IconUpload" :disabled="busy" @click="fileInput?.click()">选择音频</el-button>
      </div>
    </header>

    <div v-if="error || ffmpegError || notice || busy || (tool === 'converter' && sources.length)" class="statusArea">
      <p v-if="error" class="alert" role="alert">
        <icon-alert-triangle class="alertIcon" :size="16" aria-hidden="true" />
        <span>{{ error }}</span>
      </p>
      <p v-if="ffmpegError && ffmpegError !== error" class="alert warning" role="status">
        <icon-alert-triangle class="alertIcon" :size="16" aria-hidden="true" />
        <span>{{ ffmpegError }}</span>
      </p>
      <div v-if="(!busy && !formats.length && ffmpegError) || (error && !busy && sources.length && !summary && (tool === 'editor' || tool === 'transform'))" class="actions">
        <el-button v-if="!busy && !formats.length" :icon="IconRefresh" @click="loadFormats">重新检测 FFmpeg</el-button>
        <el-button v-if="error && !busy && sources.length && !summary && (tool === 'editor' || tool === 'transform')" :icon="IconRefresh" @click="renderHistory(history, cursor)">重新加载预览</el-button>
      </div>
      <p v-if="notice" class="notice" role="status" aria-live="polite">{{ notice }}</p>
      <div v-if="busy" class="progressRow" role="status">
        <span class="progressLabel">{{ progressLabel }}</span>
        <el-progress
          class="progressBar"
          :percentage="percent ?? 100"
          :indeterminate="percent === null"
          :showText="percent !== null"
          :strokeWidth="6" />
        <el-button size="small" @click="cancel">取消</el-button>
      </div>
      <ol v-if="tool === 'converter' && sources.length" class="queue">
        <li v-for="item in sources" :key="item.id">
          <span class="queueName">{{ item.name }}</span>
          <span class="meta">{{ queueStatus[item.id] || "待处理" }}</span>
        </li>
      </ol>
    </div>

    <template v-if="summary && (tool === 'editor' || tool === 'transform')">
      <section v-if="tool === 'editor'" class="panel" aria-label="波形">
        <div class="waveScroll" tabindex="0" aria-label="波形，缩放后可以横向滚动">
          <svg
            :style="{ width: `${zoom * 100}%` }"
            viewBox="0 0 1000 120"
            preserveAspectRatio="none"
            role="img"
            aria-label="波形；点击设置开始时间，按住 Shift 点击设置结束时间"
            @click="waveClick">
            <rect :x="summary.duration > 0 ? ((start || 0) / summary.duration) * 1000 : 0" y="0" :width="summary.duration > 0 ? (Math.max(0, (end || 0) - (start || 0)) / summary.duration) * 1000 : 0" height="120" class="selection" />
            <path :d="wavePath" class="wave" />
            <path v-for="sign in [-1, 1]" :key="sign" :d="envelopePath(sign)" class="envelope" />
          </svg>
          <div class="axis" :style="{ width: `${zoom * 100}%` }">
            <span v-for="n in [0, 1, 2, 3, 4]" :key="n">{{ ((summary.duration * n) / 4).toFixed(2) }} s</span>
          </div>
        </div>
      </section>

      <audio v-if="previewUrl" ref="audio" class="preview" :src="previewUrl" controls @timeupdate="stopAtEnd" @error="error = '当前浏览器无法播放预览。'" />

      <p v-if="summary.peak > 1" class="alert warning" role="status">
        <icon-alert-triangle class="alertIcon" :size="16" aria-hidden="true" />
        <span>当前峰值超过 0 dBFS，导出可能削波。</span>
      </p>

      <section v-if="tool === 'editor'" class="panel" aria-label="选区">
        <h3>选区</h3>
        <div class="grid">
          <div class="field">
            <span class="fieldLabel">开始 / 分割点（秒）</span>
            <el-input-number v-model="start" :min="0" :max="summary.duration" :step="0.01" :precision="3" :disabled="busy" controlsPosition="right" />
            <el-slider v-model="start" :min="0" :max="summary.duration" :step="0.001" :showTooltip="false" :disabled="busy" aria-label="选区开始" />
          </div>
          <div class="field">
            <span class="fieldLabel">结束（秒）</span>
            <el-input-number v-model="end" :min="0" :max="summary.duration" :step="0.01" :precision="3" :disabled="busy" controlsPosition="right" />
            <el-slider v-model="end" :min="0" :max="summary.duration" :step="0.001" :showTooltip="false" :disabled="busy" aria-label="选区结束" />
          </div>
          <div class="field">
            <span class="fieldLabel">波形缩放</span>
            <el-select v-model="zoom" :disabled="busy">
              <el-option v-for="n in [1, 2, 4, 8]" :key="n" :label="`${n} 倍`" :value="n" />
            </el-select>
          </div>
        </div>
        <div class="actions">
          <el-button :icon="IconPlayerPlay" :disabled="busy" @click="playSelection">试听选区</el-button>
          <el-button :icon="IconScissors" :disabled="busy" @click="addOperation({ kind: 'trim', start, end })">保留选区</el-button>
          <el-button :icon="IconCut" :disabled="busy" @click="addOperation({ kind: 'cut', start, end })">剪掉选区</el-button>
          <el-button :disabled="busy || !formats.length" @click="split">导出分割两段</el-button>
        </div>
      </section>

      <section v-if="tool === 'editor'" class="panel" aria-label="淡化、增益与拼接">
        <h3>淡化、增益与拼接</h3>
        <div class="grid">
          <div class="field">
            <span class="fieldLabel">淡化时长（秒）</span>
            <el-input-number v-model="fade" :min="0.001" :max="summary.duration" :step="0.1" :precision="3" :disabled="busy" controlsPosition="right" />
          </div>
          <div class="field">
            <span class="fieldLabel">淡化曲线</span>
            <el-select v-model="curve" :disabled="busy">
              <el-option label="线性" value="linear" />
              <el-option label="对数" value="logarithmic" />
              <el-option label="S 曲线" value="sCurve" />
            </el-select>
          </div>
          <div class="field">
            <span class="fieldLabel">增益（dB）</span>
            <el-input-number v-model="gain" :min="-60" :max="24" :step="0.5" :precision="1" :disabled="busy" controlsPosition="right" />
          </div>
        </div>
        <div class="actions">
          <el-button :disabled="busy" @click="addOperation({ kind: 'fadeIn', curve, start: 0, end: fade })">淡入</el-button>
          <el-button :disabled="busy" @click="addOperation({ kind: 'fadeOut', curve, start: 0, end: fade })">淡出</el-button>
          <el-button :icon="IconAdjustments" :disabled="busy" @click="addOperation({ kind: 'gain', gain })">应用增益</el-button>
          <el-button :disabled="busy" @click="addOperation({ kind: 'normalize' })">标准化至 0 dBFS</el-button>
          <input ref="joinInput" class="visuallyHidden" type="file" accept="audio/*,.mp3,.wav,.flac,.aac,.m4a,.ogg,.opus" :disabled="busy" @change="joinFile" />
          <el-button :icon="IconPlus" :disabled="busy" @click="joinInput?.click()">追加拼接</el-button>
        </div>
      </section>

      <section v-if="tool === 'transform'" class="panel" aria-label="变速变调">
        <h3>变速变调</h3>
        <div class="grid">
          <div class="field">
            <span class="fieldLabel">速度（0.5–2 倍）</span>
            <el-input-number v-model="speed" :min="0.5" :max="2" :step="0.05" :precision="2" :disabled="busy" controlsPosition="right" />
          </div>
          <div class="field">
            <span class="fieldLabel">音高（−12 至 +12 半音）</span>
            <el-input-number v-model="semitones" :min="-12" :max="12" :step="0.5" :precision="1" :disabled="busy" controlsPosition="right" />
          </div>
        </div>
        <div class="actions">
          <el-button :icon="IconWaveSine" :disabled="busy || !formats.length" @click="addOperation({ kind: 'transform', speed, semitones })">应用变速变调</el-button>
        </div>
      </section>

      <div class="actions historyRow">
        <el-button :icon="IconArrowBackUp" :disabled="busy || cursor === 0" @click="moveHistory(cursor - 1)">撤销</el-button>
        <el-button :icon="IconArrowForwardUp" :disabled="busy || cursor === history.length" @click="moveHistory(cursor + 1)">重做</el-button>
        <span class="meta">{{ cursor }} / 100 步</span>
      </div>
    </template>

    <section v-if="tool === 'spectrum' && sources.length" class="panel" aria-label="频谱分析">
      <h3>频谱分析</h3>
      <div class="grid">
        <div class="field">
          <span class="fieldLabel">FFT 窗口</span>
          <el-select v-model="windowSize" :disabled="busy">
            <el-option v-for="n in [512, 1024, 2048, 4096]" :key="n" :label="String(n)" :value="n" />
          </el-select>
        </div>
        <div class="field">
          <span class="fieldLabel">频率刻度</span>
          <el-select v-model="scale" :disabled="busy">
            <el-option label="线性" value="linear" />
            <el-option label="对数" value="logarithmic" />
          </el-select>
        </div>
      </div>
      <div class="actions">
        <el-button type="primary" :icon="IconActivityHeartbeat" :disabled="busy" @click="analyze">分析频谱</el-button>
      </div>
      <figure v-if="spectrum.length">
        <div class="spectrumLayout">
          <div class="frequencyAxis">
            <span v-for="row in frequencyTicks" :key="row" :style="{ bottom: `${((row + 0.5) / spectrumRows) * 100}%` }">{{ spectrum[0]?.frequencies[row]?.toFixed(0) }} Hz</span>
          </div>
          <div class="spectrumBody">
            <svg :viewBox="`0 0 ${spectrum.length} ${spectrumRows}`" preserveAspectRatio="none" role="img" aria-label="频谱概览，横轴为时间，纵轴为频率，颜色越深能量越强">
              <path v-for="(path, index) in spectrumPaths" :key="index" :d="path" fill="currentColor" :opacity="(index + 1) / 16" />
            </svg>
            <div class="timeAxis">
              <span v-for="column in spectrumTicks" :key="column" :style="{ left: `${((column + 0.5) / spectrum.length) * 100}%` }">{{ spectrum[column]?.time.toFixed(2) }} s</span>
            </div>
          </div>
        </div>
        <figcaption class="meta">最多 256 个时间采样窗口的概览；时间标签是采样窗口的中心，频率标签是 FFT 桶的下边界。幅度 −100 至 0 dBFS，纵轴自下向上增大。</figcaption>
      </figure>
    </section>

    <section v-if="tool !== 'spectrum' && sources.length" class="panel" aria-label="输出设置">
      <h3>输出设置</h3>
      <div class="grid">
        <div class="field">
          <span class="fieldLabel">格式</span>
          <el-select v-model="format" :disabled="busy || !formats.length" @change="adjustFormat">
            <el-option v-for="item in formats" :key="item.id" :label="item.label" :value="item.id" />
          </el-select>
        </div>
        <div class="field">
          <span class="fieldLabel">采样率</span>
          <el-select v-model="sampleRate" :disabled="busy || !formats.length">
            <el-option v-for="rate in rateOptions" :key="rate" :label="`${rate} Hz`" :value="rate" />
          </el-select>
        </div>
        <div class="field">
          <span class="fieldLabel">声道</span>
          <el-select v-model="channels" :disabled="busy || !formats.length">
            <el-option label="单声道" :value="1" />
            <el-option label="立体声" :value="2" />
          </el-select>
        </div>
        <div v-if="selectedFormat?.lossy" class="field">
          <span class="fieldLabel">码率</span>
          <el-select v-model="bitrate" :disabled="busy || !formats.length || (format === 'mp3' && vbr)">
            <el-option v-for="value in bitrateOptions" :key="value" :label="`${value} kbps`" :value="value" />
          </el-select>
        </div>
        <div v-if="format === 'mp3' && vbr" class="field">
          <span class="fieldLabel">VBR 质量（0 最高，9 最小）</span>
          <el-select v-model="quality" :disabled="busy || !formats.length">
            <el-option v-for="n in 10" :key="n" :label="String(n - 1)" :value="n - 1" />
          </el-select>
        </div>
      </div>
      <el-checkbox v-if="['mp3', 'aac', 'm4a'].includes(format)" v-model="vbr" :disabled="busy || !formats.length">可变码率（VBR）；未选为 CBR</el-checkbox>
      <p v-if="format === 'ogg'" class="meta">Vorbis 使用可变码率或目标码率，实际码率取决于内容。</p>
      <p v-if="format === 'aac'" class="meta">无缝播放请选择 M4A。</p>
      <p v-if="format === 'wav' || format === 'flac'" class="meta">输出为 16 位 PCM，高位深输入会量化。</p>
      <p v-if="format === 'opus'" class="meta">Opus 固定 48000 Hz，最高 256 kbps。</p>
      <div class="actions">
        <el-button
          type="primary"
          :disabled="busy || !formats.length || ((tool === 'editor' || tool === 'transform') && !summary)"
          @click="exportAudio">
          {{ tool === "converter" ? "开始批量转换" : "导出音频" }}
        </el-button>
      </div>
    </section>

    <section v-if="outputs.length" class="panel" aria-label="处理结果">
      <h3>处理结果</h3>
      <p class="meta">拖动结果到工作台可创建音频节点。</p>
      <ul class="results">
        <li
          v-for="(output, index) in outputs"
          :key="index"
          class="result"
          draggable="true"
          :title="`拖到工作台创建音频节点：${output.file.name}`"
          @dragstart="dragOutput($event, output.file)">
          <span class="resultName">{{ output.file.name }}</span>
          <span class="actions">
            <a class="downloadLink" :href="output.url" :download="output.file.name" draggable="false">
              <icon-download :size="15" aria-hidden="true" />
              <span>下载</span>
            </a>
            <el-button size="small" @click="emit('output', output.file)">添加到工作台</el-button>
          </span>
        </li>
      </ul>
      <div class="actions">
        <el-button :icon="IconFileZip" :disabled="busy" @click="makeZip">准备 ZIP</el-button>
        <a v-if="zipUrl" class="downloadLink" :href="zipUrl" download="audio.zip">
          <icon-download :size="15" aria-hidden="true" />
          <span>下载 ZIP</span>
        </a>
        <el-button type="danger" text :icon="IconTrash" :disabled="busy" @click="clearOutputs">清空结果</el-button>
      </div>
    </section>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { ElButton, ElCheckbox, ElInputNumber, ElOption, ElProgress, ElSelect, ElSlider } from "element-plus";
import {
  IconActivityHeartbeat,
  IconAdjustments,
  IconAlertTriangle,
  IconArrowBackUp,
  IconArrowForwardUp,
  IconCut,
  IconDownload,
  IconFileZip,
  IconPlayerPlay,
  IconPlus,
  IconRefresh,
  IconScissors,
  IconTrash,
  IconUpload,
  IconWaveSine,
} from "@tabler/icons-vue";
import { startMediaDrag } from "@coda/nodes-scaffold/mediaDrag";
import type { BrowserFfmpegFactory, WorkspaceFiles } from "@coda/nodes-scaffold/runtime";
import type {
  AudioEditOperation,
  AudioFileOutput,
  AudioFormat,
  AudioFormatId,
  AudioOutputOptions,
  AudioProgress,
  AudioSourceItem,
  AudioSpectrumWindow,
  AudioSummary,
  PcmAudio,
} from "../audio/types";
import { applyEditsInMemory, decodeAudioBuffer, encodeWavPreview, summarizePcm } from "../audio/pcm";
import { analyzeSpectrum } from "../audio/spectrum";
import { createZipArchive } from "../audio/zip";
import {
  type AudioProbeMeta,
  convertAudioFile,
  decodeFallbackWav,
  exportEditedAudio,
  probeAudioFile,
  queryAudioFormats,
  renderPreviewViaFfmpeg,
  splitEditedAudio,
} from "../audio/ffmpeg";

export type InitialAudioSource = { path: string; name: string; mimeType: string };

const props = defineProps<{
  tool: "editor" | "converter" | "transform" | "spectrum";
  initialSource?: InitialAudioSource;
  workspace: WorkspaceFiles;
  loadFfmpeg: (signal?: AbortSignal) => Promise<BrowserFfmpegFactory>;
}>();

const emit = defineEmits<{ output: [file: AudioFileOutput] }>();

const notice = ref("");
const queueStatus = ref<Record<string, string>>({});
const fileInput = ref<HTMLInputElement>();
const joinInput = ref<HTMLInputElement>();
const sources = shallowRef<AudioSourceItem[]>([]);
const summary = shallowRef<AudioSummary>();
const history = shallowRef<AudioEditOperation[]>([]);
const cursor = ref(0);
const busy = ref(false);
const error = ref("");
const ffmpegError = ref("");
const progress = ref<AudioProgress>();
const controller = shallowRef<AbortController>();
const formats = shallowRef<AudioFormat[]>([]);
const format = ref<AudioFormatId>("wav");
const sampleRate = ref(44100);
const channels = ref<1 | 2>(2);
const bitrate = ref(192);
const vbr = ref(false);
const quality = ref(3);
const start = ref(0);
const end = ref(0);
const zoom = ref(1);
const fade = ref(1);
const gain = ref(-1);
const speed = ref(1);
const semitones = ref(0);
const curve = ref<"linear" | "logarithmic" | "sCurve">("linear");
const windowSize = ref<512 | 1024 | 2048 | 4096>(2048);
const scale = ref<"linear" | "logarithmic">("logarithmic");
const spectrum = shallowRef<AudioSpectrumWindow[]>([]);
const previewUrl = ref("");
const zipUrl = ref("");
const audio = ref<HTMLAudioElement>();
const outputs = shallowRef<{ file: AudioFileOutput; url: string }[]>([]);

const pcmCache = new Map<string, PcmAudio>();
const metaCache = new Map<string, AudioProbeMeta>();
let ffmpegInstance: BrowserFfmpegFactory | undefined;
let generation = 0;
let activeTask: Promise<void> | undefined;
let transition: Promise<void> = Promise.resolve();
let closePromise: Promise<void> | undefined;
let closed = false;
let unmounted = false;
let selectionPlaying = false;

const maxUploadBytes = 100 * 1024 * 1024;
const maxResultBytes = 128 * 1024 * 1024;

const selectedFormat = computed(() => formats.value.find(item => item.id === format.value));
const rateOptions = computed(() => {
  const item = selectedFormat.value;
  return item
    ? [...new Set([...item.rates, ...(!item.lossy && summary.value ? [summary.value.rate] : [])])].sort((a, b) => a - b)
    : [];
});
const bitrateOptions = computed(() => {
  const maximum = format.value === "opus"
    ? 256
    : format.value === "mp3" && sampleRate.value < 32000
      ? 160
      : ["aac", "m4a"].includes(format.value)
        ? Math.min(320, Math.floor((sampleRate.value * channels.value * 6) / 1000))
        : 320;
  return [32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 192, 224, 256, 288, 320].filter(
    value => value <= maximum && !(format.value === "mp3" && sampleRate.value >= 32000 && [144, 288].includes(value)),
  );
});
watch(bitrateOptions, values => {
  if (!values.includes(bitrate.value) && values.length) {
    bitrate.value = values.reduce((a, b) => (Math.abs(a - bitrate.value) < Math.abs(b - bitrate.value) ? a : b));
  }
});

const progressLabel = computed(() => ({
  read: "读取音频",
  decode: "解码音频",
  edit: "处理编辑",
  encode: "FFmpeg 编码",
  transform: "变速变调",
  spectrum: "分析频谱",
}[progress.value?.stage ?? "read"]));
const percent = computed(() => (progress.value?.percent !== undefined ? Math.round(progress.value.percent) : null));
const wavePath = computed(() => summary.value?.peaks.map((p, i, all) => `M${(i * 1000) / all.length},${60 - p * 55}V${60 + p * 55}`).join(" ") ?? "");
function envelopePath(sign: number) {
  return summary.value?.envelope.map(([time, value], i) => `${i ? "L" : "M"}${(time / summary.value!.duration) * 1000},${60 + sign * value * 55}`).join(" ") ?? "";
}
const spectrumRows = computed(() => spectrum.value[0]?.magnitudes.length ?? 0);
const spectrumTicks = computed(() => [...new Set([0, 1, 2, 3, 4].map(n => Math.floor(((spectrum.value.length - 1) * n) / 4)))]);
const frequencyTicks = computed(() => [...new Set([0, 1, 2, 3, 4].map(n => Math.floor(((spectrumRows.value - 1) * n) / 4)))]);
const spectrumPaths = computed(() => {
  const paths = Array.from({ length: 16 }, () => "");
  spectrum.value.forEach((column, x) => column.magnitudes.forEach((db, y) => {
    const level = Math.max(0, Math.min(15, Math.floor(((db + 100) / 100) * 16)));
    paths[level] += `M${x},${spectrumRows.value - y - 1}h1v1h-1z`;
  }));
  return paths;
});

function adjustFormat() {
  const rates = rateOptions.value;
  if (!rates.includes(sampleRate.value) && rates.length) {
    sampleRate.value = rates.includes(44100) ? 44100 : rates[0]!;
  }
}

function message(cause: unknown) {
  const responseMessage = (cause as { response?: { data?: { message?: string } } })?.response?.data?.message;
  return responseMessage || (cause instanceof Error ? cause.message : String(cause));
}

function isAbort(cause: unknown) {
  return cause instanceof DOMException && cause.name === "AbortError";
}

function bytesUrl(file: AudioFileOutput) {
  return URL.createObjectURL(new Blob([new Uint8Array(file.bytes)], { type: file.mimeType }));
}

function setPreview(bytes: Uint8Array) {
  if (previewUrl.value) URL.revokeObjectURL(previewUrl.value);
  previewUrl.value = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: "audio/wav" }));
}

function clearOutputs() {
  outputs.value.forEach(item => URL.revokeObjectURL(item.url));
  outputs.value = [];
  if (zipUrl.value) URL.revokeObjectURL(zipUrl.value);
  zipUrl.value = "";
  if (!unmounted) notice.value = "已清空结果。";
}

function resetSession() {
  sources.value = [];
  history.value = [];
  cursor.value = 0;
  summary.value = undefined;
  spectrum.value = [];
  queueStatus.value = {};
  pcmCache.clear();
  metaCache.clear();
  audio.value?.pause();
  selectionPlaying = false;
  if (previewUrl.value) URL.revokeObjectURL(previewUrl.value);
  previewUrl.value = "";
  outputs.value.forEach(item => URL.revokeObjectURL(item.url));
  outputs.value = [];
  if (zipUrl.value) URL.revokeObjectURL(zipUrl.value);
  zipUrl.value = "";
}

async function ensureFfmpeg(signal?: AbortSignal): Promise<BrowserFfmpegFactory> {
  if (ffmpegInstance) return ffmpegInstance;
  const instance = await props.loadFfmpeg(signal);
  ffmpegInstance = instance;
  return instance;
}

async function runTask<T>(work: (signal: AbortSignal) => Promise<T>): Promise<T | undefined> {
  if (busy.value || closed || unmounted) return undefined;
  busy.value = true;
  error.value = "";
  notice.value = "";
  progress.value = undefined;
  const current = new AbortController();
  const token = generation;
  controller.value = current;
  let result: T | undefined;
  const task = (async () => {
    try {
      const value = await work(current.signal);
      if (token === generation && !current.signal.aborted && !unmounted) result = value;
    } catch (cause) {
      if (token === generation && !unmounted && !isAbort(cause)) error.value = message(cause);
    } finally {
      if (controller.value === current) {
        controller.value = undefined;
        busy.value = false;
      }
    }
  })();
  activeTask = task;
  void task.then(() => { if (activeTask === task) activeTask = undefined; });
  await task;
  return result;
}

async function stopActive() {
  controller.value?.abort(new DOMException("操作已取消", "AbortError"));
  await activeTask;
}

async function cancel() {
  ++generation;
  notice.value = "操作已取消。";
  await stopActive();
}

async function loadFormats() {
  ffmpegError.value = "";
  try {
    const ffmpeg = await ensureFfmpeg();
    const list = await queryAudioFormats(ffmpeg);
    if (unmounted || closed) return;
    formats.value = list;
    if (!list.some(item => item.id === format.value) && list[0]) format.value = list[0].id;
    adjustFormat();
  } catch (cause) {
    if (!unmounted && !isAbort(cause)) ffmpegError.value = message(cause);
  }
}

async function readSourceBytes(source: AudioSourceItem, signal: AbortSignal): Promise<ArrayBuffer> {
  signal.throwIfAborted();
  if (source.file) return source.file.arrayBuffer();
  if (source.workspacePath) return props.workspace.read(source.workspacePath);
  throw new Error("音频来源无效");
}

async function ensureDecoded(source: AudioSourceItem, signal: AbortSignal): Promise<PcmAudio> {
  const cached = pcmCache.get(source.id);
  if (cached) return cached;
  progress.value = { stage: "read" };
  let probedMeta = metaCache.get(source.id);
  if (!probedMeta && source.workspacePath && ffmpegInstance) {
    probedMeta = await probeAudioFile(ffmpegInstance, source.workspacePath, signal).catch(() => undefined);
    if (probedMeta) metaCache.set(source.id, probedMeta);
  }
  const bytes = await readSourceBytes(source, signal);
  signal.throwIfAborted();
  progress.value = { stage: "decode" };
  try {
    const pcm = await decodeAudioBuffer(bytes, probedMeta?.rate);
    pcmCache.set(source.id, pcm);
    if (!metaCache.has(source.id)) {
      metaCache.set(source.id, { duration: (pcm.data[0]?.length ?? 0) / pcm.rate, rate: pcm.rate, channels: pcm.channels });
    }
    return pcm;
  } catch {
    // 浏览器无法解码此容器（如 WKWebView 下的 Ogg/Opus），交由本机 FFmpeg 解为临时 WAV 再载入。
    const ffmpeg = await ensureFfmpeg(signal);
    const decoded = await decodeFallbackWav(ffmpeg, props.workspace, source, signal);
    const pcm = await decodeAudioBuffer(decoded.bytes, decoded.meta?.rate);
    pcmCache.set(source.id, pcm);
    metaCache.set(source.id, decoded.meta ?? { duration: (pcm.data[0]?.length ?? 0) / pcm.rate, rate: pcm.rate, channels: pcm.channels });
    return pcm;
  }
}

function neededSources(items: AudioSourceItem[], operations: AudioEditOperation[]) {
  const ids = new Set(operations.filter(op => op.kind === "join").map(op => op.sourceId));
  return items.filter((item, index) => index === 0 || ids.has(item.id));
}

async function renderHistory(next: AudioEditOperation[], position: number, nextSources = sources.value) {
  const activeOps = next.slice(0, position);
  const used = neededSources(nextSources, activeOps);
  if (!used.length) return false;
  const rendered = await runTask(async signal => {
    for (const item of used) await ensureDecoded(item, signal);
    const inMemory = await applyEditsInMemory(pcmCache, used[0]!.id, activeOps);
    if (inMemory) {
      const nextSummary = summarizePcm(inMemory, activeOps.at(-1));
      const wav = encodeWavPreview(inMemory);
      return { summary: nextSummary, wav };
    }
    const ffmpeg = await ensureFfmpeg(signal);
    const wavBuffer = await renderPreviewViaFfmpeg(
      ffmpeg,
      props.workspace,
      used,
      activeOps,
      metaCache,
      signal,
      item => { progress.value = item; },
    );
    const pcm = await decodeAudioBuffer(wavBuffer, metaCache.get(used[0]!.id)?.rate);
    const nextSummary = summarizePcm(pcm, activeOps.at(-1));
    return { summary: nextSummary, wav: new Uint8Array(wavBuffer) };
  });
  if (!rendered || unmounted) return false;
  sources.value = nextSources;
  history.value = next;
  cursor.value = position;
  summary.value = rendered.summary;
  start.value = 0;
  end.value = rendered.summary.duration;
  if (fade.value > rendered.summary.duration) fade.value = Math.max(0.001, Number((rendered.summary.duration / 4).toFixed(3)));
  setPreview(rendered.wav);
  notice.value = "预览已更新。";
  return true;
}

async function loadSources(items: AudioSourceItem[]) {
  if (items.length > 16 || (items.length > 0 && props.tool !== "converter" && items.length !== 1)) {
    error.value = "请选择有效文件：最多 16 个；当前工具只接受一个初始文件。";
    return;
  }
  const token = ++generation;
  transition = transition.then(async () => {
    await stopActive();
    if (token !== generation || unmounted || closed) return;
    resetSession();
    error.value = "";
    notice.value = "";
    if (!items.length) return;
    sources.value = items;
    if (!formats.value.length) await loadFormats();
    if (token !== generation || unmounted || closed) return;
    if (props.tool === "editor" || props.tool === "transform") await renderHistory([], 0, items);
  });
  return transition;
}

function selectFiles(event: Event) {
  const input = event.target as HTMLInputElement;
  const files = Array.from(input.files ?? []);
  input.value = "";
  if (!files.length) return;
  if (files.some(file => !file.size || file.size > maxUploadBytes)) {
    error.value = "本地选择的音频文件必须大于 0 且不超过 100 MiB。";
    return;
  }
  const items: AudioSourceItem[] = files.map(file => ({
    id: crypto.randomUUID(),
    name: file.name,
    mimeType: file.type || "audio/mpeg",
    file,
  }));
  void loadSources(items);
}

async function addOperation(operation: AudioEditOperation, nextSources = sources.value) {
  if (cursor.value >= 100) {
    error.value = "最多 100 步操作。";
    return;
  }
  const next = [...history.value.slice(0, cursor.value), operation];
  const kept = neededSources(nextSources, next);
  if (kept.length > 16) {
    error.value = "最多 16 个素材。";
    return;
  }
  await renderHistory(next, next.length, kept);
}

function moveHistory(position: number) {
  void renderHistory(history.value, position);
}

function joinFile(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file) return;
  const kept = neededSources(sources.value, history.value.slice(0, cursor.value));
  if (kept.length >= 16 || !file.size || file.size > maxUploadBytes) {
    error.value = "最多 16 个素材，本地新选文件单个不超过 100 MiB。";
    return;
  }
  const source: AudioSourceItem = { id: crypto.randomUUID(), name: file.name, mimeType: file.type || "audio/mpeg", file };
  void addOperation({ kind: "join", sourceId: source.id }, [...kept, source]);
}

function waveClick(event: MouseEvent) {
  if (!summary.value) return;
  const rect = (event.currentTarget as SVGElement).getBoundingClientRect();
  const time = Math.max(0, Math.min(1, (event.clientX - rect.left) / rect.width)) * summary.value.duration;
  const rounded = Number(time.toFixed(3));
  if (event.shiftKey) end.value = rounded;
  else start.value = rounded;
}

async function playSelection() {
  if (!audio.value || !summary.value || !Number.isFinite(start.value) || !Number.isFinite(end.value) || start.value < 0 || start.value >= end.value || end.value > summary.value.duration) {
    error.value = "请选择有效的试听范围。";
    return;
  }
  try {
    audio.value.currentTime = start.value;
    selectionPlaying = true;
    await audio.value.play();
  } catch (cause) {
    error.value = message(cause);
  }
}

function stopAtEnd() {
  if (selectionPlaying && audio.value && audio.value.currentTime >= end.value) {
    audio.value.pause();
    selectionPlaying = false;
  }
}

function outputOptions(): AudioOutputOptions {
  return {
    format: format.value,
    sampleRate: sampleRate.value,
    channels: channels.value,
    bitrateKbps: bitrate.value,
    vbr: vbr.value,
    quality: quality.value,
  };
}

function addOutputs(files: AudioFileOutput[]) {
  if (outputs.value.length + files.length > 16 || [...outputs.value.map(item => item.file), ...files].reduce((sum, item) => sum + item.bytes.byteLength, 0) > maxResultBytes) {
    error.value = "已接收 0 个结果：结果最多 16 个，合计不超过 128 MiB。";
    notice.value = "";
    return 0;
  }
  const names = new Set(outputs.value.map(item => item.file.name.toLocaleLowerCase()));
  const added = files.map(file => {
    const dot = file.name.lastIndexOf(".");
    const stem = dot > 0 ? file.name.slice(0, dot) : file.name;
    const ext = dot > 0 ? file.name.slice(dot) : "";
    let name = file.name;
    for (let number = 2; names.has(name.toLocaleLowerCase()); number++) name = `${stem} (${number})${ext}`;
    names.add(name.toLocaleLowerCase());
    const renamed = { ...file, name };
    return { file: renamed, url: bytesUrl(renamed) };
  });
  if (zipUrl.value) URL.revokeObjectURL(zipUrl.value);
  zipUrl.value = "";
  outputs.value = [...outputs.value, ...added];
  return added.length;
}

async function exportAudio() {
  const formatMeta = selectedFormat.value;
  if (!formatMeta) return;
  if (props.tool !== "converter") {
    const operations = history.value.slice(0, cursor.value);
    const used = neededSources(sources.value, operations);
    const file = await runTask(async signal => {
      const ffmpeg = await ensureFfmpeg(signal);
      return exportEditedAudio(ffmpeg, props.workspace, used, operations, metaCache, outputOptions(), formatMeta, signal, item => { progress.value = item; });
    });
    if (file && !unmounted) {
      const accepted = addOutputs([file]);
      if (accepted) notice.value = `已接收 ${accepted} 个导出结果。`;
    }
    return;
  }
  const token = generation;
  const options = outputOptions();
  const queue = [...sources.value];
  let acceptedTotal = 0;
  for (const item of queue) {
    if (token !== generation || unmounted || closed) break;
    queueStatus.value = { ...queueStatus.value, [item.id]: "处理中" };
    const converted = await runTask(async signal => {
      const ffmpeg = await ensureFfmpeg(signal);
      return convertAudioFile(ffmpeg, props.workspace, item, options, formatMeta, signal, progressItem => { progress.value = progressItem; });
    });
    if (token !== generation || unmounted || closed) {
      queueStatus.value = { ...queueStatus.value, [item.id]: "已取消" };
      break;
    }
    if (converted) {
      const accepted = addOutputs([converted]);
      acceptedTotal += accepted;
      queueStatus.value = { ...queueStatus.value, [item.id]: accepted ? `已接收 ${accepted} 个结果` : `失败：${error.value}` };
    } else {
      queueStatus.value = { ...queueStatus.value, [item.id]: `失败：${error.value || "结果无效"}` };
    }
  }
  if (token === generation && !unmounted) notice.value = `队列处理结束，已接收 ${acceptedTotal} 个结果；各项状态见列表。`;
}

async function split() {
  const formatMeta = selectedFormat.value;
  if (!formatMeta) return;
  const operations = history.value.slice(0, cursor.value);
  const used = neededSources(sources.value, operations);
  const files = await runTask(async signal => {
    const ffmpeg = await ensureFfmpeg(signal);
    return splitEditedAudio(ffmpeg, props.workspace, used, operations, metaCache, start.value, outputOptions(), formatMeta, signal, item => { progress.value = item; });
  });
  if (files?.length && !unmounted) {
    const accepted = addOutputs(files);
    if (accepted) notice.value = `已接收 ${accepted} 个分割结果。`;
  }
}

function makeZip() {
  try {
    error.value = "";
    const bytes = createZipArchive(outputs.value.map(item => item.file));
    if (zipUrl.value) URL.revokeObjectURL(zipUrl.value);
    zipUrl.value = bytesUrl({ name: "audio.zip", bytes, mimeType: "application/zip" });
    notice.value = "ZIP 已准备好。";
  } catch (cause) {
    error.value = message(cause);
  }
}

async function analyze() {
  const source = sources.value[0];
  if (!source) return;
  const windows = await runTask(async signal => {
    const pcm = await ensureDecoded(source, signal);
    signal.throwIfAborted();
    progress.value = { stage: "spectrum" };
    return analyzeSpectrum(pcm, windowSize.value, scale.value);
  });
  if (windows && !unmounted) {
    spectrum.value = windows;
    notice.value = "频谱分析完成。";
  }
}

function dragOutput(event: DragEvent, file: AudioFileOutput) {
  startMediaDrag(event, new File([new Uint8Array(file.bytes)], file.name, { type: file.mimeType }));
}

async function dispose() {
  if (closePromise) return closePromise;
  closed = true;
  ++generation;
  closePromise = (async () => {
    await transition;
    await stopActive();
    resetSession();
  })();
  return closePromise;
}

defineExpose({ dispose });

function toInitialItems(initial?: InitialAudioSource): AudioSourceItem[] {
  return initial ? [{ id: crypto.randomUUID(), name: initial.name, mimeType: initial.mimeType, workspacePath: initial.path }] : [];
}

watch(() => props.initialSource?.path, () => {
  void loadSources(toInitialItems(props.initialSource));
});

// 同一会话切换到需要预览的工具时补全预览，编辑历史在剪辑与变速变调之间共享。
watch(() => props.tool, tool => {
  if ((tool === "editor" || tool === "transform") && sources.value.length && !summary.value && !busy.value) {
    void renderHistory(history.value, cursor.value);
  }
});

if (props.initialSource) void loadSources(toInitialItems(props.initialSource));
else void loadFormats();

onBeforeUnmount(() => {
  unmounted = true;
  void dispose();
});
</script>

<style scoped lang="scss">
.audioWorkbench {
  display: grid;
  gap: var(--uiSpace12);
  min-width: 0;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  .meta { margin: 0; color: var(--uiTextSecondary); font-size: var(--uiFontCaption); }
  .visuallyHidden { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }

  .sourceBar {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: var(--uiSpace12);

    .sourceInfo { display: grid; gap: var(--uiSpace2); min-width: 0; flex: 1; }
    .sourceName { overflow: hidden; font-size: var(--uiFontBody); font-weight: 600; text-overflow: ellipsis; white-space: nowrap; }
    .sourceActions { display: flex; flex-wrap: wrap; align-items: center; gap: var(--uiSpace8); }
  }

  .statusArea {
    display: grid;
    gap: var(--uiSpace8);

    .notice { margin: 0; color: var(--uiTextSecondary); }
    .progressRow { display: flex; align-items: center; gap: var(--uiSpace10); }
    .progressLabel { white-space: nowrap; color: var(--uiTextSecondary); font-size: var(--uiFontCaption); }
    .progressBar { flex: 1; min-width: 0; }
    .queue {
      display: grid;
      gap: var(--uiSpace4);
      margin: 0;
      padding: 0;
      list-style: none;

      li { display: flex; justify-content: space-between; gap: var(--uiSpace8); padding: var(--uiSpace4) var(--uiSpace8); border-radius: var(--uiRadiusSm); background: var(--uiFillSubtle); }
      .queueName { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    }
  }

  .alert {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace8);
    margin: 0;
    padding: 8px 12px;
    border-radius: var(--uiRadiusSm);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);

    .alertIcon { flex-shrink: 0; margin-top: 2px; color: var(--uiDangerIcon); }
    &.warning {
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
      .alertIcon { color: var(--uiWarningIcon); }
    }
  }

  .panel {
    display: grid;
    gap: var(--uiSpace12);
    min-width: 0;
    margin: 0;
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    h3 { margin: 0; font-size: var(--uiFontLabel); font-weight: 600; }
  }

  .grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(170px, 1fr)); gap: var(--uiSpace12); }
  .actions { display: flex; flex-wrap: wrap; align-items: center; gap: var(--uiSpace8); :deep(.el-button) { margin: 0; } }

  .field {
    display: grid;
    gap: var(--uiSpace4);
    min-width: 0;

    .fieldLabel { color: var(--uiTextSecondary); font-size: var(--uiFontCaption); font-weight: 500; user-select: none; -webkit-user-select: none; }
    :deep(.el-input-number),
    :deep(.el-select) { width: 100%; }
  }

  .preview { width: 100%; }

  .waveScroll {
    overflow-x: auto;
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgElevated);

    &:focus-visible { outline: none; background: var(--uiBrandTint); }
  }

  .axis { display: flex; justify-content: space-between; gap: var(--uiSpace4); padding: 0 var(--uiSpace4) var(--uiSpace4); color: var(--uiTextTertiary); font-size: var(--uiFontCaption); font-variant-numeric: tabular-nums; }
  svg { display: block; height: 120px; min-width: 100%; color: var(--uiBrand); cursor: crosshair; }
  .wave { fill: none; stroke: currentColor; stroke-width: 1; }
  .selection { fill: currentColor; opacity: 0.16; }
  .envelope { fill: none; stroke: currentColor; stroke-width: 2; stroke-dasharray: 5 4; }
  .historyRow { justify-content: flex-end; }

  figure { display: grid; gap: var(--uiSpace8); margin: 0; min-width: 0; svg { height: 200px; cursor: default; } }
  .spectrumLayout { display: grid; grid-template-columns: 64px minmax(0, 1fr); gap: var(--uiSpace4); }
  .frequencyAxis { position: relative; height: 200px; color: var(--uiTextSecondary); font-size: var(--uiFontCaption); font-variant-numeric: tabular-nums; span { position: absolute; right: 0; transform: translateY(50%); white-space: nowrap; } }
  .spectrumBody { min-width: 0; }
  .timeAxis { position: relative; height: 2em; color: var(--uiTextSecondary); font-size: var(--uiFontCaption); font-variant-numeric: tabular-nums; span { position: absolute; transform: translateX(-50%); white-space: nowrap; } }

  .downloadLink {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    height: 28px;
    padding: 0 12px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    text-decoration: none;
    white-space: nowrap;
    user-select: none;
    -webkit-user-select: none;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover { background: var(--uiFillStrong); }
    &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
  }

  .results {
    display: grid;
    gap: var(--uiSpace8);
    margin: 0;
    padding: 0;
    list-style: none;

    .result {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);
      padding: var(--uiSpace8) var(--uiSpace8) var(--uiSpace8) 14px;
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgElevated);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      cursor: grab;

      &:active { cursor: grabbing; }
      .resultName { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    }
  }
}

@media (max-width: 540px) { .audioWorkbench { overflow-wrap: anywhere; .panel { padding: var(--uiSpace12); } } }
@media (prefers-reduced-motion: reduce) { .audioWorkbench * { transition: none; animation: none; } }
</style>
