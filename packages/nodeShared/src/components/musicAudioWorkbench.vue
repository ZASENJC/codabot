<template>
  <section class="musicAudioWorkbench" aria-label="音频工具" :aria-busy="busy">
    <header class="sourceBar">
      <div class="sourceInfo">
        <strong class="sourceName">{{ sources.map(source => source.file.name).join("、") || "未选择音频" }}</strong>
        <span v-if="summary && (tool === 'editor' || tool === 'transform')" class="meta">{{ summary.duration.toFixed(3) }} 秒 · {{ summary.rate }} Hz · {{ summary.channels }} 声道</span>
        <span class="meta">单个文件不超过 128 MiB，最多 16 个文件、20 分钟、256 MiB PCM；结果合计不超过 128 MiB。</span>
      </div>
      <div class="sourceActions">
        <label class="field inline">
          <span class="fieldLabel">临时存储</span>
          <select v-model="storage" :disabled="busy"><option value="opfs">磁盘缓存</option><option value="memory">内存</option></select>
        </label>
        <label class="button" :class="{ disabled: busy }">
          选择音频<input ref="fileInput" class="visuallyHidden" type="file" accept="audio/*,.mp3,.wav,.flac,.aac,.m4a,.ogg,.opus" :multiple="tool === 'converter'" :disabled="busy" @change="selectFiles" />
        </label>
      </div>
    </header>

    <div class="statusArea">
      <p v-if="error" class="alert" role="alert">{{ error }}</p>
      <p v-if="cleanupFailure" class="alert" role="alert">磁盘缓存清理未完成：{{ message(cleanupFailure) }}。可以选择内存模式继续，旧缓存仍需检查。</p>
      <div v-if="(error && !busy && !formats.length) || (error && !busy && sources.length && !summary && (tool === 'editor' || tool === 'transform'))" class="actions">
        <button v-if="error && !busy && !formats.length" type="button" class="button" @click="loadFormats">重新加载格式</button>
        <button v-if="error && !busy && sources.length && !summary && (tool === 'editor' || tool === 'transform')" type="button" class="button" @click="renderHistory(history, cursor)">重新加载预览</button>
      </div>
      <p class="notice" role="status" aria-live="polite">{{ notice }}</p>
      <div v-if="busy" class="progressRow" role="status">
        <span>{{ progressLabel }}</span>
        <progress v-if="percent !== null" max="100" :value="percent" :aria-label="progressLabel" /><progress v-else :aria-label="progressLabel" />
        <button type="button" class="button" @click="cancel">取消</button>
      </div>
      <ol v-if="tool === 'converter' && sources.length" class="queue"><li v-for="source in sources" :key="source.id"><span>{{ source.file.name }}</span><span class="meta">{{ queueStatus[source.id] || '待处理' }}</span></li></ol>
    </div>

    <template v-if="summary && (tool === 'editor' || tool === 'transform')">
      <section v-if="tool === 'editor'" class="panel" aria-label="波形">
        <div class="waveScroll" tabindex="0" aria-label="波形，缩放后可以横向滚动">
          <svg :style="{ width: `${zoom * 100}%` }" viewBox="0 0 1000 120" preserveAspectRatio="none" role="img" aria-label="波形；点击设置开始时间，按住 Shift 点击设置结束时间" @click="waveClick">
            <rect :x="start / summary.duration * 1000" y="0" :width="Math.max(0, end - start) / summary.duration * 1000" height="120" class="selection" />
            <path :d="wavePath" class="wave" />
            <path v-for="sign in [-1, 1]" :key="sign" :d="envelopePath(sign)" class="envelope" />
          </svg>
          <div class="axis" :style="{ width: `${zoom * 100}%` }"><span v-for="n in [0, 1, 2, 3, 4]" :key="n">{{ (summary.duration * n / 4).toFixed(2) }} s</span></div>
        </div>
      </section>
      <audio v-if="previewUrl" ref="audio" class="preview" :src="previewUrl" controls @timeupdate="stopAtEnd" @error="error = '当前浏览器无法播放预览。'" />
      <p v-if="summary.peak > 1" class="alert warning" role="status">当前峰值超过 0 dBFS，导出可能削波。</p>

      <fieldset v-if="tool === 'editor'" class="panel" :disabled="busy">
        <legend>选区</legend>
        <div class="grid">
          <label class="field"><span class="fieldLabel">开始 / 分割点（秒）</span><input v-model.number="start" type="number" min="0" :max="summary.duration" step="0.001" /><input v-model.number="start" type="range" min="0" :max="summary.duration" step="0.001" aria-label="选区开始" /></label>
          <label class="field"><span class="fieldLabel">结束（秒）</span><input v-model.number="end" type="number" min="0" :max="summary.duration" step="0.001" /><input v-model.number="end" type="range" min="0" :max="summary.duration" step="0.001" aria-label="选区结束" /></label>
          <label class="field"><span class="fieldLabel">波形缩放</span><select v-model.number="zoom"><option v-for="n in [1, 2, 4, 8]" :key="n" :value="n">{{ n }} 倍</option></select></label>
        </div>
        <div class="actions"><button type="button" class="button" @click="playSelection">试听选区</button><button type="button" class="button" @click="addOperation({ kind: 'trim', start, end })">保留选区</button><button type="button" class="button" @click="addOperation({ kind: 'cut', start, end })">剪掉选区</button><button type="button" class="button" @click="split">导出分割两段</button></div>
      </fieldset>
      <fieldset v-if="tool === 'editor'" class="panel" :disabled="busy">
        <legend>淡化、增益与拼接</legend>
        <div class="grid">
          <label class="field"><span class="fieldLabel">淡化时长（秒）</span><input v-model.number="fade" type="number" min="0.001" step="0.1" /></label>
          <label class="field"><span class="fieldLabel">淡化曲线</span><select v-model="curve"><option value="linear">线性</option><option value="logarithmic">对数</option><option value="sCurve">S 曲线</option></select></label>
          <label class="field"><span class="fieldLabel">增益（dB）</span><input v-model.number="gain" type="number" min="-60" max="24" step="0.1" /></label>
        </div>
        <div class="actions">
          <button type="button" class="button" @click="addOperation({ kind: 'fadeIn', curve, start: 0, end: fade })">淡入</button>
          <button type="button" class="button" @click="addOperation({ kind: 'fadeOut', curve, start: 0, end: fade })">淡出</button>
          <button type="button" class="button" @click="addOperation({ kind: 'gain', gain })">应用增益</button>
          <button type="button" class="button" @click="addOperation({ kind: 'normalize' })">标准化至 0 dBFS</button>
          <label class="button">追加拼接<input class="visuallyHidden" type="file" accept="audio/*,.mp3,.wav,.flac,.aac,.m4a,.ogg,.opus" @change="joinFile" /></label>
        </div>
      </fieldset>
      <fieldset v-if="tool === 'transform'" class="panel" :disabled="busy">
        <legend>变速变调</legend>
        <div class="grid">
          <label class="field"><span class="fieldLabel">速度（0.5–2 倍）</span><input v-model.number="speed" type="number" min="0.5" max="2" step="0.05" /></label>
          <label class="field"><span class="fieldLabel">音高（−12 至 +12 半音）</span><input v-model.number="semitones" type="number" min="-12" max="12" step="0.5" /></label>
        </div>
        <div class="actions"><button type="button" class="button" @click="addOperation({ kind: 'transform', speed, semitones })">应用变速变调</button></div>
      </fieldset>
      <div class="actions historyRow"><button type="button" class="button" :disabled="busy || cursor === 0" @click="moveHistory(cursor - 1)">撤销</button><button type="button" class="button" :disabled="busy || cursor === history.length" @click="moveHistory(cursor + 1)">重做</button><span class="meta">{{ cursor }} / 100 步</span></div>
    </template>

    <fieldset v-if="tool === 'spectrum' && sources.length" class="panel" :disabled="busy">
      <legend>频谱分析</legend>
      <div class="grid">
        <label class="field"><span class="fieldLabel">FFT 窗口</span><select v-model.number="windowSize"><option v-for="n in [512, 1024, 2048, 4096]" :key="n" :value="n">{{ n }}</option></select></label>
        <label class="field"><span class="fieldLabel">频率刻度</span><select v-model="scale"><option value="linear">线性</option><option value="logarithmic">对数</option></select></label>
      </div>
      <div class="actions"><button type="button" class="button primary" @click="analyze">分析频谱</button></div>
      <figure v-if="spectrum.length"><div class="spectrumLayout"><div class="frequencyAxis"><span v-for="row in frequencyTicks" :key="row" :style="{ bottom: `${(row + 0.5) / spectrumRows * 100}%` }">{{ spectrum[0]?.frequencies[row]?.toFixed(0) }} Hz</span></div><div class="spectrumBody"><svg :viewBox="`0 0 ${spectrum.length} ${spectrumRows}`" preserveAspectRatio="none" role="img" aria-label="频谱概览，横轴为时间，纵轴为频率，颜色越深能量越强"><path v-for="(path, index) in spectrumPaths" :key="index" :d="path" fill="currentColor" :opacity="(index + 1) / 16" /></svg><div class="timeAxis"><span v-for="column in spectrumTicks" :key="column" :style="{ left: `${(column + 0.5) / spectrum.length * 100}%` }">{{ spectrum[column]?.time.toFixed(2) }} s</span></div></div></div><figcaption class="meta">最多 256 个时间采样窗口的概览；时间标签是采样窗口的中心，频率标签是 FFT 桶的下边界，并非音频或频率范围的精确端点。幅度 −100 至 0 dBFS，纵轴自下向上增大。</figcaption></figure>
    </fieldset>

    <fieldset v-if="tool !== 'spectrum' && sources.length" class="panel" :disabled="busy || !formats.length || ((tool === 'editor' || tool === 'transform') && !summary)">
      <legend>输出设置</legend>
      <div class="grid">
        <label class="field"><span class="fieldLabel">格式</span><select v-model="format" @change="adjustFormat"><option v-for="item in formats" :key="item.id" :value="item.id">{{ item.label }}</option></select></label>
        <label class="field"><span class="fieldLabel">采样率</span><select v-model.number="sampleRate"><option v-for="rate in rateOptions" :key="rate" :value="rate">{{ rate }} Hz</option></select></label>
        <label class="field"><span class="fieldLabel">声道</span><select v-model.number="channels"><option :value="1">单声道</option><option :value="2">立体声</option></select></label>
        <label v-if="selectedFormat?.lossy" class="field"><span class="fieldLabel">码率</span><select v-model.number="bitrate" :disabled="format === 'mp3' && vbr"><option v-for="value in bitrateOptions" :key="value" :value="value">{{ value }} kbps</option></select></label>
        <label v-if="format === 'mp3' && vbr" class="field"><span class="fieldLabel">VBR 质量（0 最高，9 最小）</span><select v-model.number="quality"><option v-for="n in 10" :key="n" :value="n - 1">{{ n - 1 }}</option></select></label>
      </div>
      <label v-if="['mp3', 'aac', 'm4a'].includes(format)" class="check"><input v-model="vbr" type="checkbox" />可变码率（VBR）；未选为 CBR</label>
      <p v-if="format === 'ogg'" class="meta">Vorbis 使用可变码率，实际码率取决于内容。</p>
      <p v-if="format === 'aac'" class="meta">无缝播放请选择 M4A。</p>
      <p v-if="format === 'wav' || format === 'flac'" class="meta">输出为 16 位 PCM，高位深输入会量化。</p>
      <p v-if="format === 'opus'" class="meta">Opus 固定 48000 Hz，最高 256 kbps。</p>
      <div class="actions"><button type="button" class="button primary" @click="exportAudio">{{ tool === 'converter' ? '开始批量转换' : '导出音频' }}</button></div>
    </fieldset>

    <section v-if="outputs.length" class="panel" aria-label="处理结果">
      <h3>处理结果</h3>
      <p class="meta">拖动结果到工作台可创建音频节点。</p>
      <ul class="results">
        <li v-for="(output, index) in outputs" :key="index" class="result" draggable="true" :title="`拖到工作台创建音频节点：${output.file.name}`" @dragstart="dragOutput($event, output.file)">
          <span class="resultName">{{ output.file.name }}</span>
          <span class="actions">
            <a class="button" :href="output.url" :download="output.file.name" draggable="false">下载</a>
            <button type="button" class="button" @click="emit('output', output.file)">添加到工作台</button>
          </span>
        </li>
      </ul>
      <div class="actions"><button type="button" class="button" :disabled="busy" @click="makeZip">准备 ZIP</button><a v-if="zipUrl" class="button" :href="zipUrl" download="audio.zip">下载 ZIP</a><button type="button" class="button" :disabled="busy" @click="clearOutputs">清空结果</button></div>
    </section>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { createMusicAudioClient } from "@coda/music-audio";
import { startMediaDrag } from "@coda/nodes-scaffold/mediaDrag";
import type { MusicAudioEditOperation, MusicAudioFile, MusicAudioFormat, MusicAudioOutput, MusicAudioProgress, MusicAudioRequest, MusicAudioResult, MusicAudioSource, MusicAudioSummary } from "@coda/music-audio";

const props = defineProps<{ tool: "editor" | "converter" | "transform" | "spectrum"; files?: File[] }>();
const emit = defineEmits<{ output: [file: MusicAudioFile]; closeError: [cause: unknown] }>();
const notice = ref("");
const queueStatus = ref<Record<string, string>>({});
const fileInput = ref<HTMLInputElement>();
let generation = 0;
let activeTask: Promise<MusicAudioResult | undefined> | undefined;
let transition: Promise<void> = Promise.resolve();
let closePromise: Promise<void> | undefined;
let closed = false;
const sources = shallowRef<MusicAudioSource[]>([]);
const summary = shallowRef<MusicAudioSummary>();
const history = shallowRef<MusicAudioEditOperation[]>([]);
const cursor = ref(0);
const busy = ref(false);
const error = ref("");
const progress = ref<MusicAudioProgress>();
const controller = shallowRef<AbortController>();
const storage = ref<"opfs" | "memory">("opfs");
let client = createMusicAudioClient();
const formats = shallowRef<MusicAudioFormat[]>([]);
const format = ref<MusicAudioOutput["format"]>("wav");
const sampleRate = ref(44100), channels = ref<1 | 2>(2), bitrate = ref(192), vbr = ref(false), quality = ref(3);
const start = ref(0), end = ref(0), zoom = ref(1), fade = ref(1), gain = ref(-1), speed = ref(1), semitones = ref(0);
const curve = ref<"linear" | "logarithmic" | "sCurve">("linear");
const windowSize = ref<512 | 1024 | 2048 | 4096>(2048), scale = ref<"linear" | "logarithmic">("logarithmic");
const spectrum = shallowRef<Extract<MusicAudioResult, { kind: "spectrum" }> ["windows"]>([]);
const previewUrl = ref(""), zipUrl = ref("");
const audio = ref<HTMLAudioElement>();
const outputs = shallowRef<{ file: MusicAudioFile; url: string }[]>([]);
let selectionPlaying = false;
let unmounted = false;
const selectedFormat = computed(() => formats.value.find(item => item.id === format.value));
const rateOptions = computed(() => { const item = selectedFormat.value; return item ? [...new Set([...item.rates, ...(!item.lossy && summary.value ? [summary.value.rate] : [])])].sort((a, b) => a - b) : []; });
const bitrateOptions = computed(() => { const maximum = format.value === "opus" ? 256 : format.value === "mp3" && sampleRate.value < 32000 ? 160 : ["aac", "m4a"].includes(format.value) ? Math.min(320, Math.floor(sampleRate.value * channels.value * 6 / 1000)) : 320; return [32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 192, 224, 256, 288, 320].filter(value => value <= maximum && !(format.value === "mp3" && sampleRate.value >= 32000 && [144, 288].includes(value))); });
watch(bitrateOptions, values => { if (!values.includes(bitrate.value) && values.length) bitrate.value = values.reduce((a, b) => Math.abs(a - bitrate.value) < Math.abs(b - bitrate.value) ? a : b); });
const progressLabel = computed(() => ({ read: "读取", decode: "解码", resample: "重采样", edit: "编辑", encode: "编码", transform: "变速变调", spectrum: "分析频谱", waveform: "计算波形" }[progress.value?.stage ?? "read"]));
const percent = computed(() => progress.value?.total && progress.value.done !== undefined ? Math.max(0, Math.min(100, 100 * progress.value.done / progress.value.total)) : null);
const wavePath = computed(() => summary.value?.peaks.map((p, i, all) => `M${i * 1000 / all.length},${60 - p * 55}V${60 + p * 55}`).join(" ") ?? "");
function envelopePath(sign: number) { return summary.value?.envelope.map(([time, value], i) => `${i ? "L" : "M"}${time / summary.value!.duration * 1000},${60 + sign * value * 55}`).join(" ") ?? ""; }
const spectrumRows = computed(() => spectrum.value[0]?.magnitudes.length ?? 0);
const spectrumTicks = computed(() => [...new Set([0, 1, 2, 3, 4].map(n => Math.floor((spectrum.value.length - 1) * n / 4)))]);
const frequencyTicks = computed(() => [...new Set([0, 1, 2, 3, 4].map(n => Math.floor((spectrumRows.value - 1) * n / 4)))]);
const spectrumPaths = computed(() => { const paths = Array.from({ length: 16 }, () => ""); spectrum.value.forEach((column, x) => column.magnitudes.forEach((db, y) => { const level = Math.max(0, Math.min(15, Math.floor((db + 100) / 100 * 16))); paths[level] += `M${x},${spectrumRows.value - y - 1}h1v1h-1z`; })); return paths; });
function adjustFormat() { const rates = rateOptions.value; if (!rates.includes(sampleRate.value) && rates.length) sampleRate.value = rates.includes(44100) ? 44100 : rates[0]!; }
function bytesUrl(file: MusicAudioFile) { return URL.createObjectURL(new Blob([new Uint8Array(file.bytes)], { type: file.mimeType })); }
function clearOutputs() { const hadFocus = !!(document.activeElement instanceof HTMLElement && document.activeElement.closest('[aria-label="处理结果"]')); outputs.value.forEach(item => URL.revokeObjectURL(item.url)); outputs.value = []; if (zipUrl.value) URL.revokeObjectURL(zipUrl.value); zipUrl.value = ""; if (hadFocus && !unmounted) { notice.value = "已清空结果。"; void nextTick(() => fileInput.value?.focus()); } }
function setPreview(file: MusicAudioFile) { if (previewUrl.value) URL.revokeObjectURL(previewUrl.value); previewUrl.value = bytesUrl(file); }
function message(cause: unknown) { return cause instanceof Error ? cause.message : String(cause); }
const cleanupFailure = shallowRef<unknown>();
let cleanupBlocked = false;
function run(request: MusicAudioRequest): Promise<MusicAudioResult | undefined> {
  if (cleanupBlocked) { error.value = `清理失败：${message(cleanupFailure.value)}`; return Promise.resolve(undefined); }
  if (busy.value || closed || unmounted) return Promise.resolve(undefined);
  busy.value = true; error.value = ""; notice.value = ""; progress.value = undefined;
  const current = new AbortController(); const token = generation; controller.value = current;
  const task = (async () => {
    try { const result = await client.run(request, item => { if (token === generation) progress.value = item; }, current.signal); return token === generation && !current.signal.aborted ? result : undefined; }
    catch (cause) {
      if (cause && typeof cause === "object" && "cleanupError" in cause) { cleanupFailure.value = cause.cleanupError; cleanupBlocked = true; emit("closeError", cleanupFailure.value); }
      if (token === generation && !unmounted) error.value = message(cause) + (cleanupBlocked ? `；清理失败：${message(cleanupFailure.value)}` : "");
      return undefined;
    } finally { if (controller.value === current) { controller.value = undefined; busy.value = false; } }
  })();
  activeTask = task; void task.then(() => { if (activeTask === task) activeTask = undefined; }); return task;
}
async function stopActive() { controller.value?.abort(); await activeTask; if (cleanupBlocked) throw cleanupFailure.value; }
async function cancel() { ++generation; controller.value?.abort(); notice.value = "操作已取消，正在清理。"; try { await stopActive(); notice.value = "操作已取消。"; } catch (cause) { error.value = `清理失败：${message(cause)}`; } await nextTick(); fileInput.value?.focus(); }
function resetSession() { sources.value = []; history.value = []; cursor.value = 0; summary.value = undefined; spectrum.value = []; queueStatus.value = {}; audio.value?.pause(); selectionPlaying = false; if (previewUrl.value) URL.revokeObjectURL(previewUrl.value); previewUrl.value = ""; clearOutputs(); }
function load(files: File[]) {
  if (!Array.isArray(files) || files.length > 16 || files.some(file => !(file instanceof File) || !file.size || file.size > 128 * 1024 * 1024) || (files.length > 0 && props.tool !== "converter" && files.length !== 1)) {
    error.value = "请选择有效文件：单个不超过 128 MiB，最多 16 个；当前工具只接受一个初始文件。";
    return Promise.resolve();
  }
  const token = ++generation; controller.value?.abort();
  transition = transition.then(async () => {
    try { await stopActive(); } catch (cause) { if (token === generation && !files.length) resetSession(); error.value = `清理失败，无法切换文件：${message(cause)}`; return; }
    if (token !== generation || unmounted || closed) return;
    resetSession(); error.value = ""; notice.value = "";
    if (!files.length) { notice.value = "已清空音频会话。"; return; }
    sources.value = files.map(file => ({ id: crypto.randomUUID(), file }));
    if (!formats.value.length) { await loadFormats(); if (token !== generation) return; }
    if (props.tool === "editor" || props.tool === "transform") await renderHistory([], 0);
  });
  return transition;
}
function selectFiles(event: Event) { const input = event.target as HTMLInputElement; const files = Array.from(input.files ?? []); input.value = ""; if (files.length) void load(files); }
function neededSources(items: MusicAudioSource[], operations: MusicAudioEditOperation[]) { const ids = new Set(operations.filter(operation => operation.kind === "join").map(operation => operation.sourceId)); return items.filter((source, index) => index === 0 || ids.has(source.id)); }
async function renderHistory(next: MusicAudioEditOperation[], position: number, nextSources = sources.value) { const result = await run({ action: "preview", sources: neededSources(nextSources, next.slice(0, position)), operations: next.slice(0, position) }); if (result?.kind !== "preview" || unmounted) return false; sources.value = nextSources; history.value = next; cursor.value = position; summary.value = result.summary; start.value = 0; end.value = result.summary.duration; setPreview(result.file); notice.value = "预览已更新。"; return true; }
async function addOperation(operation: MusicAudioEditOperation, nextSources = sources.value) { if (cursor.value >= 100) { error.value = "最多 100 步操作。"; return; } const next = [...history.value.slice(0, cursor.value), operation]; const kept = neededSources(nextSources, next); if (kept.length > 16) { error.value = "最多 16 个素材。"; return; } await renderHistory(next, next.length, kept); }
function moveHistory(position: number) { void renderHistory(history.value, position); }
function joinFile(event: Event) { const input = event.target as HTMLInputElement; const file = input.files?.[0]; input.value = ""; if (!file) return; const kept = neededSources(sources.value, history.value.slice(0, cursor.value)); if (kept.length >= 16 || !file.size || file.size > 128 * 1024 * 1024) { error.value = "最多 16 个素材，单个文件不超过 128 MiB。"; return; } const source = { id: crypto.randomUUID(), file }; void addOperation({ kind: "join", sourceId: source.id }, [...kept, source]); }
function waveClick(event: MouseEvent) { if (!summary.value) return; const rect = (event.currentTarget as SVGElement).getBoundingClientRect(); const time = Math.max(0, Math.min(1, (event.clientX - rect.left) / rect.width)) * summary.value.duration; if (event.shiftKey) end.value = time; else start.value = time; }
async function playSelection() { if (!audio.value || !summary.value || !Number.isFinite(start.value) || !Number.isFinite(end.value) || start.value < 0 || start.value >= end.value || end.value > summary.value.duration) { error.value = "请选择有效的试听范围。"; return; } try { audio.value.currentTime = start.value; selectionPlaying = true; await audio.value.play(); } catch (cause) { error.value = cause instanceof Error ? cause.message : String(cause); } }
function stopAtEnd() { if (selectionPlaying && audio.value && audio.value.currentTime >= end.value) { audio.value.pause(); selectionPlaying = false; } }
function outputOptions(): MusicAudioOutput { return { format: format.value, sampleRate: sampleRate.value, channels: channels.value, bitrateKbps: bitrate.value, vbr: vbr.value, quality: quality.value }; }
function addOutputs(files: MusicAudioFile[]) {
  if (outputs.value.length + files.length > 16 || [...outputs.value.map(item => item.file), ...files].reduce((sum, file) => sum + file.bytes.length, 0) > 128 * 1024 * 1024) { error.value = `已接收 0 个结果：结果最多 16 个，合计不超过 128 MiB。`; notice.value = ""; return 0; }
  const names = new Set(outputs.value.map(item => item.file.name.toLocaleLowerCase()));
  const added = files.map(file => {
    const dot = file.name.lastIndexOf("."); const stem = dot > 0 ? file.name.slice(0, dot) : file.name; const ext = dot > 0 ? file.name.slice(dot) : "";
    let name = file.name; for (let number = 2; names.has(name.toLocaleLowerCase()); number++) name = `${stem} (${number})${ext}`;
    names.add(name.toLocaleLowerCase()); const renamed = { ...file, name }; return { file: renamed, url: bytesUrl(renamed) };
  });
  if (zipUrl.value) URL.revokeObjectURL(zipUrl.value); zipUrl.value = ""; outputs.value = [...outputs.value, ...added]; return added.length;
}
async function exportAudio() {
  if (props.tool !== "converter") { const operations = history.value.slice(0, cursor.value); const result = await run({ action: "edit", sources: neededSources(sources.value, operations), operations, output: outputOptions() }); if (result?.kind === "audio" && !unmounted) { const accepted = addOutputs(result.files); if (accepted) notice.value = `已接收 ${accepted} 个导出结果。`; } return; }
  const token = generation; const options = outputOptions(); const queue = [...sources.value]; let acceptedTotal = 0;
  for (const source of queue) {
    if (token !== generation || unmounted || closed) break;
    queueStatus.value = { ...queueStatus.value, [source.id]: "处理中" };
    const result = await run({ action: "convert", sources: [source], output: options });
    if (token !== generation || unmounted || closed) { queueStatus.value = { ...queueStatus.value, [source.id]: "已取消" }; break; }
    if (result?.kind === "audio") { const accepted = addOutputs(result.files); acceptedTotal += accepted; queueStatus.value = { ...queueStatus.value, [source.id]: accepted ? `已接收 ${accepted} 个结果` : `失败：${error.value}` }; }
    else queueStatus.value = { ...queueStatus.value, [source.id]: `失败：${error.value || "结果无效"}` };
    if (cleanupBlocked) break;
  }
  if (token === generation && !unmounted) notice.value = `队列处理结束，已接收 ${acceptedTotal} 个结果；各项状态见列表。`;
}
async function split() { const operations = history.value.slice(0, cursor.value); const result = await run({ action: "split", sources: neededSources(sources.value, operations), operations, seconds: start.value }); if (result?.kind === "audio" && !unmounted) { const accepted = addOutputs(result.files); if (accepted) notice.value = `已接收 ${accepted} 个分割结果。`; } }
async function makeZip() { const result = await run({ action: "zip", files: outputs.value.map(item => item.file) }); if (result?.kind === "zip" && !unmounted) { if (zipUrl.value) URL.revokeObjectURL(zipUrl.value); zipUrl.value = bytesUrl(result.file); notice.value = "ZIP 已准备好。"; } }
async function analyze() { const source = sources.value[0]; if (!source) return; const result = await run({ action: "spectrum", source: source.file, windowSize: windowSize.value, scale: scale.value }); if (result?.kind === "spectrum" && !unmounted) { spectrum.value = result.windows; notice.value = "频谱分析完成。"; } }
async function loadFormats() { const result = await run({ action: "formats" }); if (result?.kind === "formats" && !unmounted) { formats.value = result.formats; if (!result.formats.some(item => item.id === format.value) && result.formats[0]) format.value = result.formats[0].id; adjustFormat(); } }
async function dispose() {
  if (closePromise) return closePromise;
  closed = true; ++generation; controller.value?.abort();
  closePromise = (async () => {
    let failure: unknown;
    try { await transition; await stopActive(); } catch (cause) { failure = cause; }
    failure ??= cleanupFailure.value;
    try { await client.dispose(); } catch (cause) { failure ??= cause; emit("closeError", cause); }
    resetSession();
    if (failure) { error.value = `清理失败：${message(failure)}`; throw failure; }
  })();
  return closePromise;
}
defineExpose({ dispose });
watch(storage, value => { const token = ++generation; controller.value?.abort(); transition = transition.then(async () => {
  controller.value?.abort(); await activeTask;
  if (token !== generation || unmounted || closed) return;
  if (cleanupFailure.value && value !== "memory") { error.value = `磁盘缓存清理尚未确认：${message(cleanupFailure.value)}，请继续使用内存模式。`; storage.value = "memory"; return; }
  if (!cleanupBlocked) {
    try { await client.dispose(); } catch (cause) { cleanupFailure.value = cause; cleanupBlocked = true; emit("closeError", cause); if (value !== "memory") { error.value = `清理失败：${message(cause)}`; return; } }
  }
  if (unmounted || closed) return;
  client = createMusicAudioClient({ storage: value });
  if (value === "memory") { cleanupBlocked = false; error.value = ""; }
  formats.value = [];
  if (token !== generation) return;
  await loadFormats();
  if (token !== generation || unmounted || closed) return;
  if (sources.value.length && !summary.value && (props.tool === "editor" || props.tool === "transform")) await renderHistory(history.value, cursor.value);
}); });
watch(() => props.files, files => { void load(files ?? []); });
// 同一会话切换到需要预览的工具时补全预览，编辑历史在剪辑与变速变调之间共享。
watch(() => props.tool, tool => { if ((tool === "editor" || tool === "transform") && sources.value.length && !summary.value && !busy.value) void renderHistory(history.value, cursor.value); });
function dragOutput(event: DragEvent, file: MusicAudioFile) { startMediaDrag(event, new File([new Uint8Array(file.bytes)], file.name, { type: file.mimeType })); }
if (props.files?.length) void load(props.files); else void loadFormats();
onBeforeUnmount(() => { unmounted = true; void dispose().catch(cause => { emit("closeError", cause); }); });
</script>

<style scoped lang="scss">
.musicAudioWorkbench {
  display: grid;
  gap: var(--uiSpace12, 12px);
  min-width: 0;
  color: var(--uiTextPrimary, var(--el-text-color-primary));
  font-size: var(--uiFontBodySm, 12px);
  line-height: var(--uiLineBodySm, 18px);

  .meta { margin: 0; color: var(--uiTextSecondary, var(--el-text-color-secondary)); font-size: var(--uiFontCaption, 11px); }
  .visuallyHidden { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }

  .sourceBar {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: var(--uiSpace12, 12px);

    .sourceInfo { display: grid; gap: 2px; min-width: 0; }
    .sourceName { overflow: hidden; font-size: var(--uiFontBody, 13px); font-weight: 600; text-overflow: ellipsis; white-space: nowrap; }
    .sourceActions { display: flex; flex-wrap: wrap; align-items: flex-end; gap: var(--uiSpace8, 8px); }
  }

  .statusArea {
    display: grid;
    gap: var(--uiSpace8, 8px);

    .notice:empty { display: none; }
    .notice { margin: 0; color: var(--uiTextSecondary, var(--el-text-color-secondary)); }
    .progressRow { display: flex; align-items: center; gap: var(--uiSpace8, 8px); progress { flex: 1; min-width: 0; accent-color: var(--uiBrandFill, var(--el-color-primary)); } }
    .queue { display: grid; gap: 4px; margin: 0; padding: 0; list-style: none; li { display: flex; justify-content: space-between; gap: var(--uiSpace8, 8px); } }
  }

  .alert {
    margin: 0;
    padding: 6px 12px;
    border-radius: var(--uiRadiusSm, 8px);
    background: var(--uiDangerTint, var(--el-color-danger-light-9));
    color: var(--uiDangerText, var(--el-color-danger));

    &.warning { background: var(--uiWarningTint, var(--el-color-warning-light-9)); color: var(--uiWarningText, var(--el-color-warning)); }
  }

  .panel {
    display: grid;
    gap: var(--uiSpace12, 12px);
    min-width: 0;
    margin: 0;
    padding: var(--uiSpace16, 16px);
    border: 0;
    border-radius: var(--uiRadiusMd, 12px);
    background: var(--uiFillSubtle, var(--el-fill-color-lighter));

    // 浮动使 legend 作为普通网格项参与布局，而不是嵌在边框上。
    legend, h3 { float: left; width: 100%; margin: 0; padding: 0; font-size: var(--uiFontLabel, 12px); font-weight: 600; }
  }

  .grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(160px, 1fr)); gap: var(--uiSpace12, 12px); }
  .actions { display: flex; flex-wrap: wrap; align-items: center; gap: var(--uiSpace8, 8px); }

  .field {
    display: grid;
    gap: 4px;
    min-width: 0;

    &.inline { min-width: 120px; }
    .fieldLabel { color: var(--uiTextSecondary, var(--el-text-color-secondary)); font-size: var(--uiFontCaption, 11px); font-weight: 500; }
  }

  input:not([type="checkbox"]):not([type="range"]):not([type="file"]),
  select {
    box-sizing: border-box;
    width: 100%;
    min-width: 0;
    height: 30px;
    padding: 0 12px;
    border: 0;
    border-radius: var(--uiRadiusFull, 9999px);
    background: var(--uiFillDefault, var(--el-fill-color));
    color: inherit;
    font: inherit;
    transition: background-color var(--uiDurationFast, 140ms) var(--uiEaseStandard, ease), box-shadow var(--uiDurationFast, 140ms) var(--uiEaseStandard, ease);

    &:hover:not(:disabled) { background: var(--uiFillStrong, var(--el-fill-color-dark)); }
    &:focus-visible { outline: none; background: var(--uiBgElevated, var(--el-bg-color)); box-shadow: var(--uiShadowNode, var(--el-box-shadow-lighter)); }
  }

  input[type="range"] { width: 100%; accent-color: var(--uiBrandFill, var(--el-color-primary)); }
  .check { display: inline-flex; align-items: center; gap: 6px; input { accent-color: var(--uiBrandFill, var(--el-color-primary)); } }

  .button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    height: 30px;
    padding: 0 14px;
    border: 0;
    border-radius: var(--uiRadiusFull, 9999px);
    background: var(--uiFillDefault, var(--el-fill-color));
    color: inherit;
    font: inherit;
    font-weight: 500;
    text-decoration: none;
    white-space: nowrap;
    cursor: pointer;
    transition: background-color var(--uiDurationFast, 140ms) var(--uiEaseStandard, ease);

    &:hover:not(:disabled):not(.disabled) { background: var(--uiFillStrong, var(--el-fill-color-dark)); }
    &.primary { background: var(--uiBrandFill, var(--el-color-primary)); color: #FFFFFF; }
    &.primary:hover:not(:disabled) { background: var(--uiBrandFillHover, var(--el-color-primary-light-3)); }
    &.primary:active:not(:disabled) { background: var(--uiBrandFillPressed, var(--el-color-primary-dark-2)); }
    &:disabled, &.disabled { opacity: 0.4; cursor: not-allowed; }
  }

  fieldset:disabled .button { opacity: 0.4; cursor: not-allowed; }
  :focus-visible { outline: 2px solid var(--uiBrandFill, var(--el-color-primary)); outline-offset: 2px; }

  .preview { width: 100%; }
  .waveScroll { overflow-x: auto; border-radius: var(--uiRadiusSm, 8px); background: var(--uiBgElevated, var(--el-bg-color)); }
  .axis { display: flex; justify-content: space-between; gap: 4px; padding: 0 4px 4px; color: var(--uiTextTertiary, var(--el-text-color-placeholder)); font-size: var(--uiFontCaption, 11px); }
  svg { display: block; height: 120px; min-width: 100%; color: var(--uiBrand, var(--el-color-primary)); }
  .wave { fill: none; stroke: currentColor; stroke-width: 1; }
  .selection { fill: currentColor; opacity: 0.16; }
  .envelope { fill: none; stroke: currentColor; stroke-width: 2; stroke-dasharray: 5 4; }
  .historyRow { justify-content: flex-end; }

  figure { display: grid; gap: var(--uiSpace8, 8px); margin: 0; min-width: 0; svg { height: 200px; } }
  .spectrumLayout { display: grid; grid-template-columns: 64px minmax(0, 1fr); gap: 4px; }
  .frequencyAxis { position: relative; height: 200px; font-size: var(--uiFontCaption, 11px); span { position: absolute; right: 0; transform: translateY(50%); white-space: nowrap; } }
  .spectrumBody { min-width: 0; }
  .timeAxis { position: relative; height: 2em; font-size: var(--uiFontCaption, 11px); span { position: absolute; transform: translateX(-50%); white-space: nowrap; } }

  .results {
    display: grid;
    gap: var(--uiSpace8, 8px);
    margin: 0;
    padding: 0;
    list-style: none;

    .result {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8, 8px);
      padding: 8px 8px 8px 14px;
      border-radius: var(--uiRadiusMd, 12px);
      background: var(--uiBgElevated, var(--el-bg-color));
      box-shadow: var(--uiShadowNode, var(--el-box-shadow-lighter));
      cursor: grab;

      &:active { cursor: grabbing; }
      .resultName { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    }
  }
}

@media (max-width: 540px) { .musicAudioWorkbench { overflow-wrap: anywhere; .panel { padding: var(--uiSpace12, 12px); } } }
@media (prefers-reduced-motion: reduce) { .musicAudioWorkbench * { transition: none; animation: none; } }
</style>
