import type { BrowserFfmpegCommand, BrowserFfmpegFactory, FfprobeData, WorkspaceFiles } from "@coda/nodes-scaffold/runtime";
import type { AudioEditOperation, AudioFileOutput, AudioFormat, AudioFormatId, AudioOutputOptions, AudioProgress, AudioSourceItem } from "./types";

const commonRates = [8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000];
const losslessRates = [...commonRates, 64000, 88200, 96000, 176400, 192000];
const maxResultBytes = 128 * 1024 * 1024;
const maxUploadBytes = 100 * 1024 * 1024;

type FormatDefinition = {
  id: AudioFormatId;
  label: string;
  mime: string;
  lossy: boolean;
  rates: number[];
  muxer: string;
  encoders: { name: string; experimental?: boolean }[];
};

const formatDefinitions: FormatDefinition[] = [
  { id: "wav", label: "WAV", mime: "audio/wav", lossy: false, rates: losslessRates, muxer: "wav", encoders: [{ name: "pcm_s16le" }] },
  { id: "mp3", label: "MP3", mime: "audio/mpeg", lossy: true, rates: commonRates, muxer: "mp3", encoders: [{ name: "libmp3lame" }] },
  { id: "flac", label: "FLAC", mime: "audio/flac", lossy: false, rates: losslessRates, muxer: "flac", encoders: [{ name: "flac" }] },
  { id: "aac", label: "AAC", mime: "audio/aac", lossy: true, rates: commonRates, muxer: "adts", encoders: [{ name: "aac" }] },
  { id: "m4a", label: "M4A (AAC)", mime: "audio/mp4", lossy: true, rates: commonRates, muxer: "ipod", encoders: [{ name: "aac" }] },
  { id: "ogg", label: "Ogg Vorbis", mime: "audio/ogg", lossy: true, rates: commonRates, muxer: "ogg", encoders: [{ name: "libvorbis" }, { name: "vorbis", experimental: true }] },
  { id: "opus", label: "Opus", mime: "audio/ogg", lossy: true, rates: [48000], muxer: "ogg", encoders: [{ name: "libopus" }, { name: "opus", experimental: true }] },
];

export const formatById = Object.fromEntries(formatDefinitions.map(item => [item.id, item])) as Record<AudioFormatId, FormatDefinition>;

function parseTimemark(value?: string) {
  if (!value) return undefined;
  const match = value.match(/^(\d+):(\d+):(\d+(?:\.\d+)?)$/);
  if (!match) return undefined;
  return Number(match[1]) * 3600 + Number(match[2]) * 60 + Number(match[3]);
}

function safeExtension(name: string) {
  const ext = name.match(/\.[a-zA-Z0-9]{1,10}$/)?.[0].toLowerCase() ?? "";
  return [".mp3", ".wav", ".flac", ".aac", ".m4a", ".ogg", ".opus", ".aif", ".aiff", ".caf", ".wma", ".webm", ".mp4", ".mkv", ".mov"].includes(ext) ? ext : ".bin";
}

function formatNumber(value: number) {
  return Number(value.toFixed(6)).toString();
}

function runCommand(
  command: BrowserFfmpegCommand,
  signal?: AbortSignal,
  options?: { expectedDuration?: number; onProgress?: (percent: number) => void; onStderr?: (line: string) => void },
) {
  signal?.throwIfAborted();
  const cancel = () => command.kill();
  signal?.addEventListener("abort", cancel, { once: true });
  return new Promise<void>((resolve, reject) => {
    command.on("start", () => { if (signal?.aborted) command.kill(); });
    if (options?.onStderr) command.on("stderr", line => options.onStderr?.(String(line)));
    if (options?.onProgress) {
      command.on("progress", info => {
        const seconds = parseTimemark((info as { timemark?: string })?.timemark);
        const rawPercent = (info as { percent?: number })?.percent;
        const percent = seconds !== undefined && options.expectedDuration && options.expectedDuration > 0
          ? (seconds / options.expectedDuration) * 100
          : typeof rawPercent === "number" && Number.isFinite(rawPercent) ? rawPercent : undefined;
        if (percent !== undefined) options.onProgress?.(Math.max(0, Math.min(100, percent)));
      });
    }
    command.on("error", error => reject(signal?.aborted ? signal.reason : error));
    command.on("end", () => signal?.aborted ? reject(signal.reason) : resolve());
    command.run();
  }).finally(() => signal?.removeEventListener("abort", cancel));
}

export async function queryAudioFormats(ffmpeg: BrowserFfmpegFactory, signal?: AbortSignal): Promise<AudioFormat[]> {
  signal?.throwIfAborted();
  const encoders = await new Promise<Record<string, { type?: string }>>((resolve, reject) => {
    const onAbort = () => reject(signal?.reason ?? new DOMException("操作已取消", "AbortError"));
    signal?.addEventListener("abort", onAbort, { once: true });
    ffmpeg.getAvailableEncoders((error, data) => {
      signal?.removeEventListener("abort", onAbort);
      if (signal?.aborted) return;
      if (error) reject(error);
      else resolve((data ?? {}) as Record<string, { type?: string }>);
    });
  });
  const result: AudioFormat[] = [];
  for (const def of formatDefinitions) {
    const matched = def.encoders.find(item => Boolean(encoders[item.name]));
    if (!matched) continue;
    result.push({
      id: def.id,
      label: def.label,
      mime: def.mime,
      lossy: def.lossy,
      rates: def.rates,
      encoder: matched.name,
      experimental: matched.experimental,
    });
  }
  if (!result.length) throw new Error("当前 FFmpeg 未提供受支持的音频编码器");
  return result;
}

async function withTempDir<T>(workspace: WorkspaceFiles, task: (dir: string) => Promise<T>): Promise<T> {
  const dir = `assets/audioTemp/${crypto.randomUUID()}`;
  await workspace.mkdir(dir, true);
  try {
    return await task(dir);
  } finally {
    await workspace.remove(dir, true).catch(() => {});
  }
}

async function resolveInputPath(workspace: WorkspaceFiles, tempDir: string, source: AudioSourceItem, index: number, signal?: AbortSignal): Promise<string> {
  signal?.throwIfAborted();
  if (source.workspacePath) return source.workspacePath;
  if (!source.file) throw new Error("缺少音频文件来源");
  if (!source.file.size || source.file.size > maxUploadBytes) throw new Error("本地选择的音频文件必须大于 0 且不超过 100 MiB");
  const staged = `${tempDir}/in-${index}${safeExtension(source.name)}`;
  await workspace.write(staged, source.file, true);
  return staged;
}

export type AudioProbeMeta = { duration: number; rate: number; channels: number };

export async function probeAudioFile(
  ffmpeg: BrowserFfmpegFactory,
  path: string,
  signal?: AbortSignal,
): Promise<AudioProbeMeta | undefined> {
  signal?.throwIfAborted();
  const command = ffmpeg(path);
  const cancel = () => command.kill();
  signal?.addEventListener("abort", cancel, { once: true });
  try {
    const data = await new Promise<FfprobeData>((resolve, reject) => {
      command.ffprobe((error, info) => {
        if (signal?.aborted) reject(signal.reason);
        else if (error) reject(error);
        else resolve(info);
      });
    });
    const stream = data.streams.find(item => item.codec_type === "audio");
    if (!stream) return undefined;
    const duration = Math.max(0, ...[stream.duration, data.format.duration].map(Number).filter(v => Number.isFinite(v) && v > 0));
    const rate = Number(stream.sample_rate);
    const channels = Math.min(2, Math.max(1, Number(stream.channels) || 2));
    if (!duration || !Number.isFinite(rate) || rate < 8000) return undefined;
    return { duration, rate: Math.round(rate), channels };
  } finally {
    signal?.removeEventListener("abort", cancel);
  }
}

/** 浏览器原生无法解码某些容器（如 WKWebView 下的 Ogg/Opus）时，经本机 FFmpeg 转临时 WAV 解码。 */
export async function decodeFallbackWav(
  ffmpeg: BrowserFfmpegFactory,
  workspace: WorkspaceFiles,
  source: AudioSourceItem,
  signal?: AbortSignal,
): Promise<{ bytes: ArrayBuffer; meta?: AudioProbeMeta }> {
  return withTempDir(workspace, async dir => {
    const input = await resolveInputPath(workspace, dir, source, 0, signal);
    const meta = await probeAudioFile(ffmpeg, input, signal).catch(() => undefined);
    const output = `${dir}/decoded.wav`;
    const command = ffmpeg(input).output(output).noVideo().audioCodec("pcm_s16le").format("wav");
    if (meta?.channels) command.audioChannels(meta.channels);
    await runCommand(command, signal);
    signal?.throwIfAborted();
    const bytes = await workspace.read(output);
    return { bytes, meta };
  });
}

type SourceMeta = AudioProbeMeta;

type BuiltGraph = {
  inputs: string[];
  filters: string[];
  outputLabel: string;
  duration: number;
};

async function measurePeakDb(
  ffmpeg: BrowserFfmpegFactory,
  tempDir: string,
  inputs: string[],
  filters: string[],
  outputLabel: string,
  signal?: AbortSignal,
): Promise<number | null> {
  let maxVolume: number | null = null;
  const detectFilters = [...filters, `[${outputLabel}]volumedetect[vd]`];
  const command = ffmpeg(inputs[0]!);
  for (let i = 1; i < inputs.length; i++) command.input(inputs[i]!);
  command
    .complexFilter(detectFilters)
    .outputOptions("-map", "[vd]")
    .format("null")
    .output(`${tempDir}/detect.null`);
  await runCommand(command, signal, {
    onStderr(line) {
      const match = line.match(/max_volume:\s*(-?\d+(?:\.\d+)?)\s*dB/);
      if (match) maxVolume = Number(match[1]);
    },
  });
  return maxVolume !== null && Number.isFinite(maxVolume) ? maxVolume : null;
}

async function buildEditGraph(
  ffmpeg: BrowserFfmpegFactory,
  workspace: WorkspaceFiles,
  tempDir: string,
  sources: AudioSourceItem[],
  operations: AudioEditOperation[],
  metaById: Map<string, SourceMeta>,
  signal?: AbortSignal,
): Promise<BuiltGraph> {
  const primary = sources[0];
  if (!primary) throw new Error("未选择音频");
  const stagedCache = new Map<string, string>();
  const pathFor = async (source: AudioSourceItem) => {
    const cached = stagedCache.get(source.id);
    if (cached) return cached;
    const path = await resolveInputPath(workspace, tempDir, source, stagedCache.size, signal);
    stagedCache.set(source.id, path);
    return path;
  };

  const primaryPath = await pathFor(primary);
  const probedPrimary = await probeAudioFile(ffmpeg, primaryPath, signal).catch(() => undefined);
  const primaryMeta = probedPrimary ?? metaById.get(primary.id);
  if (!primaryMeta || primaryMeta.duration <= 0) throw new Error("无法获取音频时长与采样率");

  const inputs: string[] = [primaryPath];
  const sourceById = new Map(sources.map(item => [item.id, item]));
  const baseRate = primaryMeta.rate;
  const baseChannels = primaryMeta.channels;
  const baseLayout = baseChannels === 1 ? "mono" : "stereo";

  let seq = 0;
  const nextLabel = () => `s${++seq}`;
  let current = nextLabel();
  let duration = primaryMeta.duration;
  const filters: string[] = [
    `[0:a:0]aformat=sample_fmts=fltp:sample_rates=${baseRate}:channel_layouts=${baseLayout},asetpts=PTS-STARTPTS[${current}]`,
  ];

  for (const op of operations) {
    if (op.kind === "trim") {
      if (!Number.isFinite(op.start) || !Number.isFinite(op.end) || op.start < 0 || op.end <= op.start) throw new Error("选区范围无效");
      const end = Math.min(duration, op.end);
      if (end <= op.start) throw new Error("选区超出音频范围");
      const out = nextLabel();
      filters.push(`[${current}]atrim=start=${formatNumber(op.start)}:end=${formatNumber(end)},asetpts=PTS-STARTPTS[${out}]`);
      current = out;
      duration = end - op.start;
    } else if (op.kind === "cut") {
      if (!Number.isFinite(op.start) || !Number.isFinite(op.end) || op.start < 0 || op.end <= op.start) throw new Error("选区范围无效");
      const end = Math.min(duration, op.end);
      if (op.start <= 0.0005 && end >= duration - 0.0005) throw new Error("不能剪掉整段音频");
      const out = nextLabel();
      if (op.start <= 0.0005) {
        filters.push(`[${current}]atrim=start=${formatNumber(end)},asetpts=PTS-STARTPTS[${out}]`);
      } else if (end >= duration - 0.0005) {
        filters.push(`[${current}]atrim=start=0:end=${formatNumber(op.start)},asetpts=PTS-STARTPTS[${out}]`);
      } else {
        const a1 = nextLabel();
        const a2 = nextLabel();
        const p1 = nextLabel();
        const p2 = nextLabel();
        filters.push(`[${current}]asplit=outputs=2[${a1}][${a2}]`);
        filters.push(`[${a1}]atrim=start=0:end=${formatNumber(op.start)},asetpts=PTS-STARTPTS[${p1}]`);
        filters.push(`[${a2}]atrim=start=${formatNumber(end)},asetpts=PTS-STARTPTS[${p2}]`);
        filters.push(`[${p1}][${p2}]concat=n=2:v=0:a=1[${out}]`);
      }
      current = out;
      duration = Math.max(0.001, duration - (end - op.start));
    } else if (op.kind === "fadeIn" || op.kind === "fadeOut") {
      const length = op.end - op.start;
      if (!Number.isFinite(length) || length <= 0 || length > duration) throw new Error("淡化时长必须大于 0 且不超过音频时长");
      const curve = op.curve === "logarithmic" ? "log" : op.curve === "sCurve" ? "hsin" : "tri";
      const out = nextLabel();
      if (op.kind === "fadeIn") {
        filters.push(`[${current}]afade=t=in:st=0:d=${formatNumber(length)}:curve=${curve}[${out}]`);
      } else {
        const startAt = Math.max(0, duration - length);
        filters.push(`[${current}]afade=t=out:st=${formatNumber(startAt)}:d=${formatNumber(length)}:curve=${curve}[${out}]`);
      }
      current = out;
    } else if (op.kind === "gain") {
      if (!Number.isFinite(op.gain) || op.gain < -60 || op.gain > 24) throw new Error("增益必须在 -60 至 24 dB 之间");
      const out = nextLabel();
      filters.push(`[${current}]volume=volume=${formatNumber(op.gain)}dB[${out}]`);
      current = out;
    } else if (op.kind === "normalize") {
      const peakDb = await measurePeakDb(ffmpeg, tempDir, inputs, filters, current, signal);
      if (peakDb !== null && Math.abs(peakDb) > 0.01) {
        const gainDb = Math.max(-60, Math.min(60, -peakDb));
        const out = nextLabel();
        filters.push(`[${current}]volume=volume=${formatNumber(gainDb)}dB[${out}]`);
        current = out;
      }
    } else if (op.kind === "join") {
      const joinSource = sourceById.get(op.sourceId);
      if (!joinSource) throw new Error("拼接文件已失效，请重新选择");
      const joinPath = await pathFor(joinSource);
      const joinMeta = metaById.get(op.sourceId) ?? await probeAudioFile(ffmpeg, joinPath, signal).catch(() => undefined);
      if (!joinMeta) throw new Error("无法读取拼接音频的时长信息");
      const inputIdx = inputs.length;
      inputs.push(joinPath);
      const joined = nextLabel();
      const out = nextLabel();
      filters.push(`[${inputIdx}:a:0]aresample=sample_rate=${baseRate},aformat=sample_fmts=fltp:sample_rates=${baseRate}:channel_layouts=${baseLayout},asetpts=PTS-STARTPTS[${joined}]`);
      const overlap = Math.min(0.005, duration / 2, joinMeta.duration / 2);
      if (overlap >= 0.001) {
        filters.push(`[${current}][${joined}]acrossfade=d=${formatNumber(overlap)}:c1=tri:c2=tri[${out}]`);
        duration = duration + joinMeta.duration - overlap;
      } else {
        filters.push(`[${current}][${joined}]concat=n=2:v=0:a=1[${out}]`);
        duration = duration + joinMeta.duration;
      }
      current = out;
    } else if (op.kind === "transform") {
      if (!Number.isFinite(op.speed) || op.speed < 0.5 || op.speed > 2 || !Number.isFinite(op.semitones) || Math.abs(op.semitones) > 12) {
        throw new Error("速度或音高参数无效");
      }
      if (op.speed === 1 && op.semitones === 0) continue;
      const ratio = 2 ** (op.semitones / 12);
      const tempo = op.speed / ratio;
      const chain: string[] = [];
      if (op.semitones !== 0) {
        const shiftedRate = Math.max(8000, Math.round(baseRate * ratio));
        chain.push(`asetrate=r=${shiftedRate}`, `aresample=sample_rate=${baseRate}`);
      }
      let remaining = tempo;
      while (remaining < 0.5) { chain.push("atempo=tempo=0.5"); remaining /= 0.5; }
      while (remaining > 2) { chain.push("atempo=tempo=2"); remaining /= 2; }
      if (Math.abs(remaining - 1) > 1e-4) chain.push(`atempo=tempo=${formatNumber(remaining)}`);
      if (chain.length) {
        const out = nextLabel();
        filters.push(`[${current}]${chain.join(",")},asetpts=PTS-STARTPTS[${out}]`);
        current = out;
      }
      duration = duration / op.speed;
    }
  }

  return { inputs, filters, outputLabel: current, duration };
}

function applyOutputEncoding(command: BrowserFfmpegCommand, output: AudioOutputOptions, formatMeta: AudioFormat) {
  const def = formatById[formatMeta.id];
  const rate = formatMeta.id === "opus" ? 48000 : output.sampleRate;
  command.noVideo().audioCodec(formatMeta.encoder).format(def.muxer);
  if (rate) command.audioFrequency(rate);
  if (output.channels) command.audioChannels(output.channels);
  if (formatMeta.experimental) command.outputOptions("-strict", "-2");
  if (formatMeta.id === "flac") command.outputOptions("-sample_fmt", "s16");
  if (formatMeta.id === "m4a") command.outputOptions("-movflags", "+faststart");
  if (formatMeta.lossy) {
    if (formatMeta.id === "mp3" && output.vbr) {
      command.audioQuality(output.quality ?? 3);
    } else if ((formatMeta.id === "aac" || formatMeta.id === "m4a") && output.vbr) {
      const q = Math.max(0.5, Math.min(2, (output.bitrateKbps ?? 192) / 96));
      command.audioQuality(Number(q.toFixed(2)));
    } else if (formatMeta.id === "ogg" && formatMeta.encoder === "libvorbis") {
      const kbps = output.bitrateKbps ?? 192;
      const q = Math.max(0, Math.min(10, Math.round((kbps - 48) / 28)));
      command.audioQuality(q);
    } else {
      const kbps = formatMeta.id === "opus" ? Math.min(256, output.bitrateKbps ?? 128) : (output.bitrateKbps ?? 192);
      command.audioBitrate(kbps);
    }
  }
}

export async function renderPreviewViaFfmpeg(
  ffmpeg: BrowserFfmpegFactory,
  workspace: WorkspaceFiles,
  sources: AudioSourceItem[],
  operations: AudioEditOperation[],
  metaById: Map<string, SourceMeta>,
  signal?: AbortSignal,
  onProgress?: (progress: AudioProgress) => void,
): Promise<ArrayBuffer> {
  return withTempDir(workspace, async dir => {
    onProgress?.({ stage: "transform" });
    const graph = await buildEditGraph(ffmpeg, workspace, dir, sources, operations, metaById, signal);
    const outPath = `${dir}/preview.wav`;
    const command = ffmpeg(graph.inputs[0]!);
    for (let i = 1; i < graph.inputs.length; i++) command.input(graph.inputs[i]!);
    command
      .complexFilter(graph.filters)
      .outputOptions("-map", `[${graph.outputLabel}]`)
      .noVideo()
      .audioCodec("pcm_s16le")
      .format("wav")
      .output(outPath);
    await runCommand(command, signal, {
      expectedDuration: graph.duration,
      onProgress: percent => onProgress?.({ stage: "transform", percent }),
    });
    signal?.throwIfAborted();
    const bytes = await workspace.read(outPath);
    if (bytes.byteLength > maxResultBytes) throw new Error("试听结果超过 128 MiB 限制");
    return bytes;
  });
}

export async function exportEditedAudio(
  ffmpeg: BrowserFfmpegFactory,
  workspace: WorkspaceFiles,
  sources: AudioSourceItem[],
  operations: AudioEditOperation[],
  metaById: Map<string, SourceMeta>,
  output: AudioOutputOptions,
  formatMeta: AudioFormat,
  signal?: AbortSignal,
  onProgress?: (progress: AudioProgress) => void,
): Promise<AudioFileOutput> {
  return withTempDir(workspace, async dir => {
    onProgress?.({ stage: "encode" });
    const outPath = `${dir}/export.${formatMeta.id}`;
    const command = operations.length
      ? await (async () => {
        const graph = await buildEditGraph(ffmpeg, workspace, dir, sources, operations, metaById, signal);
        const cmd = ffmpeg(graph.inputs[0]!);
        for (let i = 1; i < graph.inputs.length; i++) cmd.input(graph.inputs[i]!);
        cmd.complexFilter(graph.filters).outputOptions("-map", `[${graph.outputLabel}]`).output(outPath);
        applyOutputEncoding(cmd, output, formatMeta);
        return { cmd, duration: graph.duration };
      })()
      : await (async () => {
        const inputPath = await resolveInputPath(workspace, dir, sources[0]!, 0, signal);
        const cmd = ffmpeg(inputPath).output(outPath);
        applyOutputEncoding(cmd, output, formatMeta);
        return { cmd, duration: metaById.get(sources[0]!.id)?.duration };
      })();
    await runCommand(command.cmd, signal, {
      expectedDuration: command.duration,
      onProgress: percent => onProgress?.({ stage: "encode", percent }),
    });
    signal?.throwIfAborted();
    const buffer = await workspace.read(outPath);
    if (!buffer.byteLength || buffer.byteLength > maxResultBytes) throw new Error("导出结果无效或超过 128 MiB 限制");
    const stem = sources[0]!.name.replace(/\.[^.]*$/, "") || "audio";
    return { name: `${stem}.${formatMeta.id}`, bytes: new Uint8Array(buffer), mimeType: formatMeta.mime };
  });
}

export async function splitEditedAudio(
  ffmpeg: BrowserFfmpegFactory,
  workspace: WorkspaceFiles,
  sources: AudioSourceItem[],
  operations: AudioEditOperation[],
  metaById: Map<string, SourceMeta>,
  seconds: number,
  output: AudioOutputOptions,
  formatMeta: AudioFormat,
  signal?: AbortSignal,
  onProgress?: (progress: AudioProgress) => void,
): Promise<AudioFileOutput[]> {
  return withTempDir(workspace, async dir => {
    onProgress?.({ stage: "encode" });
    const graph = await buildEditGraph(ffmpeg, workspace, dir, sources, operations, metaById, signal);
    if (!Number.isFinite(seconds) || seconds <= 0 || seconds >= graph.duration) throw new Error("分割点必须在音频内部");
    const stem = sources[0]!.name.replace(/\.[^.]*$/, "") || "audio";
    const parts: { suffix: string; filter: string; duration: number }[] = [
      { suffix: "part-1", filter: `[${graph.outputLabel}]atrim=start=0:end=${formatNumber(seconds)},asetpts=PTS-STARTPTS[out]`, duration: seconds },
      { suffix: "part-2", filter: `[${graph.outputLabel}]atrim=start=${formatNumber(seconds)},asetpts=PTS-STARTPTS[out]`, duration: graph.duration - seconds },
    ];
    const results: AudioFileOutput[] = [];
    let totalBytes = 0;
    for (const [index, part] of parts.entries()) {
      const outPath = `${dir}/${part.suffix}.${formatMeta.id}`;
      const command = ffmpeg(graph.inputs[0]!);
      for (let i = 1; i < graph.inputs.length; i++) command.input(graph.inputs[i]!);
      command.complexFilter([...graph.filters, part.filter]).outputOptions("-map", "[out]").output(outPath);
      applyOutputEncoding(command, output, formatMeta);
      await runCommand(command, signal, {
        expectedDuration: part.duration,
        onProgress: percent => onProgress?.({ stage: "encode", percent: index * 50 + percent / 2 }),
      });
      signal?.throwIfAborted();
      const buffer = await workspace.read(outPath);
      totalBytes += buffer.byteLength;
      if (!buffer.byteLength || totalBytes > maxResultBytes) throw new Error("分割结果无效或合计超过 128 MiB 限制");
      results.push({ name: `${stem}-${part.suffix}.${formatMeta.id}`, bytes: new Uint8Array(buffer), mimeType: formatMeta.mime });
    }
    return results;
  });
}

export async function convertAudioFile(
  ffmpeg: BrowserFfmpegFactory,
  workspace: WorkspaceFiles,
  source: AudioSourceItem,
  output: AudioOutputOptions,
  formatMeta: AudioFormat,
  signal?: AbortSignal,
  onProgress?: (progress: AudioProgress) => void,
): Promise<AudioFileOutput> {
  return withTempDir(workspace, async dir => {
    onProgress?.({ stage: "encode" });
    const inputPath = await resolveInputPath(workspace, dir, source, 0, signal);
    const outPath = `${dir}/converted.${formatMeta.id}`;
    const command = ffmpeg(inputPath).output(outPath);
    applyOutputEncoding(command, output, formatMeta);
    await runCommand(command, signal, {
      onProgress: percent => onProgress?.({ stage: "encode", percent }),
    });
    signal?.throwIfAborted();
    const buffer = await workspace.read(outPath);
    if (!buffer.byteLength || buffer.byteLength > maxResultBytes) throw new Error("转换结果无效或超过 128 MiB 限制");
    const stem = source.name.replace(/\.[^.]*$/, "") || "audio";
    return { name: `${stem}.${formatMeta.id}`, bytes: new Uint8Array(buffer), mimeType: formatMeta.mime };
  });
}
