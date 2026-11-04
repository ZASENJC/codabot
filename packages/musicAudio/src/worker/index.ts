import init, { AudioArchive, AudioProject } from "../../dist/coda_audio_tools.js";
import wasmUrl from "../../dist/coda_audio_tools_bg.wasm?url&inline";
import { createCache } from "./cache";
import type { MusicAudioWorkerRequest, MusicAudioWorkerResponse } from "./protocol";
import type { MusicAudioEditOperation, MusicAudioFormat, MusicAudioProgress, MusicAudioRequest, MusicAudioResult, MusicAudioSummary } from "../types";

type Project = { add_reader(length: number): number; render(edits: string): void; summary(): string; preview(): Uint8Array; split(seconds: number, second: boolean): Uint8Array; export(options: string): Uint8Array; spectrum(size: number, logarithmic: boolean): string; free(): void };
type Summary = MusicAudioSummary;
type Spectrum = { columns: number; rows: number; fft: number; duration: number; maximum_hz: number; minimum_hz: number; logarithmic: boolean; db: number[] };
const scope = self as unknown as DedicatedWorkerGlobalScope;
let inputFile: File | undefined;
let currentId = 0;
let batchIndex = 0;
let batchCount = 0;
const reader = new FileReaderSync();
const send = (message: MusicAudioWorkerResponse, transfer: Transferable[] = []) => scope.postMessage(message, transfer);
const globals = globalThis as unknown as Record<string, unknown>;
globals.codaReadChunk = (offset: number, length: number) => {
  if (!inputFile || !Number.isSafeInteger(offset) || !Number.isSafeInteger(length) || offset < 0 || length < 0 || length > 1024 * 1024 || offset + length > inputFile.size) throw new Error("文件读取范围无效。");
  return new Uint8Array(reader.readAsArrayBuffer(inputFile.slice(offset, offset + length)));
};
globals.codaProgress = (stage: string, done: number, total: number) => {
  if (!["read", "decode", "resample", "edit", "encode", "transform", "spectrum", "waveform"].includes(stage)) return;
  const progress = total > 0 ? batchCount ? { done: batchIndex + done / total, total: batchCount } : { done, total } : {};
  send({ kind: "progress", id: currentId, progress: { stage: stage as MusicAudioProgress["stage"], ...progress } });
};

function filesFor(request: MusicAudioRequest): File[] {
  if (request.action === "edit" || request.action === "convert" || request.action === "preview" || request.action === "split") {
    if (!Array.isArray(request.sources) || request.sources.length === 0 || request.sources.length > 16) throw new Error("请选择 1 至 16 个音频文件。");
    if (request.sources.some(source => !source || typeof source.id !== "string" || !source.id.trim()) || new Set(request.sources.map(source => source.id)).size !== request.sources.length) throw new Error("音频来源标识无效。");
    return request.sources.map(source => source.file);
  }
  return request.action === "transform" || request.action === "spectrum" ? [request.source] : [];
}

function editFor(operation: MusicAudioEditOperation, sources: Map<string, number>) {
  if (!operation || typeof operation !== "object") throw new Error("音频编辑操作无效。");
  if (operation.kind === "trim" || operation.kind === "cut") {
    if (!Number.isFinite(operation.start) || !Number.isFinite(operation.end) || operation.start < 0 || operation.end <= operation.start) throw new Error("编辑区间无效。");
    return { kind: operation.kind, start: operation.start, end: operation.end };
  }
  if (operation.kind === "join") {
    const source = sources.get(operation.sourceId);
    if (source === undefined || source === 0) throw new Error("拼接来源无效。");
    return { kind: "join", source };
  }
  if (operation.kind === "transform") {
    if (!Number.isFinite(operation.speed) || operation.speed < 0.5 || operation.speed > 2 || !Number.isFinite(operation.semitones) || Math.abs(operation.semitones) > 12) throw new Error("速度或音高参数无效。");
    return { kind: "transform", speed: operation.speed, semitones: operation.semitones };
  }
  if (operation.kind === "gain") {
    if (!Number.isFinite(operation.gain) || operation.gain < -60 || operation.gain > 24) throw new Error("增益必须在 -60 至 24 dB 之间。");
    return { kind: "gain", db: operation.gain };
  }
  if (operation.kind === "normalize") return { kind: "normalize", db: 0 };
  if (operation.kind === "fadeIn" || operation.kind === "fadeOut") {
    if (!Number.isFinite(operation.start) || !Number.isFinite(operation.end) || operation.start < 0 || operation.end <= operation.start || !["linear", "logarithmic", "sCurve"].includes(operation.curve)) throw new Error("淡化区间无效。");
    return { kind: "fade", seconds: operation.end - operation.start, fade_in: operation.kind === "fadeIn", curve: { linear: "linear", logarithmic: "log", sCurve: "smooth" }[operation.curve] };
  }
  throw new Error("音频编辑操作无效。");
}

function uniqueName(name: string, used: Set<string>): string {
  const dot = name.lastIndexOf(".");
  const stem = dot > 0 ? name.slice(0, dot) : name;
  const ext = dot > 0 ? name.slice(dot) : "";
  let candidate = name;
  for (let number = 2; used.has(candidate.toLocaleLowerCase()); number++) candidate = `${stem} (${number})${ext}`;
  used.add(candidate.toLocaleLowerCase());
  return candidate;
}

function spectrumResult(raw: Spectrum): MusicAudioResult {
  if (!Number.isInteger(raw.columns) || raw.columns < 1 || raw.columns > 256 || raw.rows !== 128 || raw.db.length !== raw.columns * raw.rows) throw new Error("频谱结果无效。");
  const frequencies = Float32Array.from({ length: raw.rows }, (_, row) => {
    const t = row / raw.rows;
    const hz = raw.logarithmic ? raw.minimum_hz * (raw.maximum_hz / raw.minimum_hz) ** t : raw.maximum_hz * t;
    return Math.min(Math.floor(hz * raw.fft / (2 * raw.maximum_hz)), raw.fft / 2) * (2 * raw.maximum_hz / raw.fft);
  });
  return { kind: "spectrum", windows: Array.from({ length: raw.columns }, (_, column) => ({ time: column * raw.duration / raw.columns, frequencies: frequencies.slice(), magnitudes: Float32Array.from(raw.db.slice(column * raw.rows, (column + 1) * raw.rows)) })) };
}

async function execute(request: MusicAudioRequest, storage: "opfs" | "memory", folder: string): Promise<MusicAudioResult> {
  const files = filesFor(request);
  if (files.some(file => !(file instanceof File) || file.size === 0 || file.size > 128 * 1024 * 1024)) throw new Error("单个音频文件必须大于 0 且不超过 128 MiB。");
  if (!["edit", "convert", "transform", "spectrum", "preview", "split", "formats", "zip"].includes(request.action)) throw new Error("音频操作无效。");
  if (request.action === "spectrum" && (![512, 1024, 2048, 4096].includes(request.windowSize) || !["linear", "logarithmic"].includes(request.scale))) throw new Error("频谱参数无效。");
  if (request.action === "transform" && (!Number.isFinite(request.speed) || request.speed < 0.5 || request.speed > 2 || !Number.isFinite(request.semitones) || Math.abs(request.semitones) > 12)) throw new Error("速度或音高参数无效。");
  if (request.action === "edit" || request.action === "convert" || request.action === "transform") {
    const output = request.output;
    if (!output || !["mp3", "wav", "flac", "aac", "m4a", "ogg", "opus"].includes(output.format) || output.sampleRate !== undefined && (!Number.isInteger(output.sampleRate) || output.sampleRate < 8000 || output.sampleRate > 192000) || output.channels !== undefined && ![1, 2].includes(output.channels) || output.bitrateKbps !== undefined && (!Number.isInteger(output.bitrateKbps) || output.bitrateKbps < 32 || output.bitrateKbps > 320) || output.vbr !== undefined && typeof output.vbr !== "boolean" || output.quality !== undefined && (!Number.isInteger(output.quality) || output.quality < 0 || output.quality > 9)) throw new Error("输出参数无效。");
  }
  const cache = storage === "opfs" ? await createCache(folder) : null;
  if (storage === "opfs" && !cache) throw new Error("临时磁盘缓存不可用，请选择内存模式后重试。");
  if (cache) {
    globals.codaWriteBlock = cache.write;
    globals.codaReadBlock = cache.read;
    globals.codaReleaseBlock = cache.release;
  }
  let project: Project | undefined;
  let operationFailed = false;
  try {
    await init({ module_or_path: wasmUrl });
    const wasm = { AudioProject, AudioArchive };
    if (cache) wasm.AudioProject.enable_storage();
    wasm.AudioProject.enable_progress();
    if (request.action === "formats") return { kind: "formats", formats: JSON.parse(wasm.AudioProject.formats()) as MusicAudioFormat[] };
    if (request.action === "zip") {
      if (!Array.isArray(request.files) || request.files.length === 0 || request.files.length > 16 || request.files.some(file => !file || typeof file.name !== "string" || !(file.bytes instanceof Uint8Array)) || request.files.reduce((sum, file) => sum + file.bytes.byteLength, 0) > 128 * 1024 * 1024) throw new Error("打包文件无效或超过限制。");
      const archive = new wasm.AudioArchive();
      try {
        const names = new Set<string>();
        for (const file of request.files) archive.add(uniqueName(file.name, names), file.bytes);
        const bytes = archive.finish();
        if (bytes.byteLength > 128 * 1024 * 1024) throw new Error("打包结果超过 128 MiB。");
        return { kind: "zip", file: { name: "audio.zip", bytes, mimeType: "application/zip" } };
      } finally { archive.free(); }
    }
    if (request.action === "convert") {
      const results: { name: string; bytes: Uint8Array; mimeType: string }[] = [];
      let total = 0;
      const names = new Set<string>();
      batchCount = files.length;
      for (const [index, file] of files.entries()) {
        batchIndex = index;
        wasm.AudioProject.enable_progress();
        inputFile = file;
        try { project = wasm.AudioProject.from_reader(file.size); } finally { inputFile = undefined; }
        const summary = JSON.parse(project.summary()) as Summary;
        const output = request.output;
        const bytes = project.export(JSON.stringify({ format: output.format, rate: output.sampleRate ?? summary.rate, channels: output.channels ?? summary.channels, bitrate: output.bitrateKbps ?? 192, vbr: output.vbr ?? false, quality: output.quality ?? 3 }));
        total += bytes.byteLength;
        if (total > 128 * 1024 * 1024) throw new Error("处理结果合计超过 128 MiB。");
        const mime: Record<string, string> = { mp3: "audio/mpeg", wav: "audio/wav", flac: "audio/flac", aac: "audio/aac", m4a: "audio/mp4", ogg: "audio/ogg", opus: "audio/ogg" };
        results.push({ name: uniqueName(`${file.name.replace(/\.[^.]*$/, "")}.${output.format}`, names), bytes, mimeType: mime[output.format] });
        project.free();
        project = undefined;
      }
      return { kind: "audio", files: results };
    }
    inputFile = files[0];
    try { project = wasm.AudioProject.from_reader(files[0].size); } finally { inputFile = undefined; }
    const sourceSummary = JSON.parse(project.summary()) as Summary;
    const edits: unknown[] = [];
    if (request.action === "edit" || request.action === "preview" || request.action === "split") {
      if (!Array.isArray(request.operations) || request.operations.length > 100) throw new Error("最多保留 100 步操作。");
      const sources = new Map<string, number>([[request.sources[0].id, 0]]);
      for (let i = 1; i < files.length; i++) {
        inputFile = files[i];
        let source: number;
        try { source = project.add_reader(files[i].size); } finally { inputFile = undefined; }
        sources.set(request.sources[i].id, source);
      }
      for (const operation of request.operations) edits.push(editFor(operation, sources));
    } else if (request.action === "transform") {
      edits.push({ kind: "transform", speed: request.speed, semitones: request.semitones });
    }
    if (edits.length) project.render(JSON.stringify(edits));
    if (request.action === "spectrum") return spectrumResult(JSON.parse(project.spectrum(request.windowSize, request.scale === "logarithmic")) as Spectrum);
    const summary = JSON.parse(project.summary()) as Summary;
    const stem = files[0].name.replace(/\.[^.]*$/, "");
    if (request.action === "preview") {
      const bytes = project.preview();
      if (bytes.byteLength > 128 * 1024 * 1024) throw new Error("试听结果超过 128 MiB。");
      return { kind: "preview", sourceSummary, summary, file: { name: `${stem}.wav`, bytes, mimeType: "audio/wav" } };
    }
    if (request.action === "split") {
      if (!Number.isFinite(request.seconds) || request.seconds <= 0 || request.seconds >= summary.duration) throw new Error("分割点必须在音频内部。");
      const first = project.split(request.seconds, false);
      const second = project.split(request.seconds, true);
      if (first.byteLength + second.byteLength > 128 * 1024 * 1024) throw new Error("分割结果合计超过 128 MiB。");
      return { kind: "audio", sourceSummary, summary, files: [{ name: `${stem}-part-1.wav`, bytes: first, mimeType: "audio/wav" }, { name: `${stem}-part-2.wav`, bytes: second, mimeType: "audio/wav" }] };
    }
    if (request.action !== "edit" && request.action !== "transform") throw new Error("音频操作无效。");
    const output = request.output;
    const options = { format: output.format, rate: output.sampleRate ?? summary.rate, channels: output.channels ?? summary.channels, bitrate: output.bitrateKbps ?? 192, vbr: output.vbr ?? false, quality: output.quality ?? 3 };
    const bytes = project.export(JSON.stringify(options));
    if (bytes.byteLength > 128 * 1024 * 1024) throw new Error("处理结果超过 128 MiB。");
    const mime: Record<string, string> = { mp3: "audio/mpeg", wav: "audio/wav", flac: "audio/flac", aac: "audio/aac", m4a: "audio/mp4", ogg: "audio/ogg", opus: "audio/ogg" };
    if (!mime[output.format]) throw new Error("输出格式无效。");
    return { kind: "audio", sourceSummary, summary, files: [{ name: `${stem}.${output.format}`, bytes, mimeType: mime[output.format] }] };
  } catch (error) {
    operationFailed = true;
    throw error;
  } finally {
    try {
      project?.free();
      await cache?.close();
    } catch (error) {
      if (!operationFailed) throw error;
    }
  }
}

scope.onmessage = async (event: MessageEvent<MusicAudioWorkerRequest>) => {
  const message = event.data;
  if (message.kind !== "run") return;
  currentId = message.id;
  try {
    const result = await execute(message.request, message.storage, message.folder);
    const transfer = result.kind === "audio" ? result.files.map(file => file.bytes.buffer as ArrayBuffer) : result.kind === "preview" || result.kind === "zip" ? [result.file.bytes.buffer as ArrayBuffer] : [];
    send({ kind: "result", id: message.id, result }, transfer);
  } catch (error) {
    send({ kind: "error", id: message.id, message: typeof error === "string" ? error : error instanceof Error ? error.message : "音频处理失败。" });
  }
};
