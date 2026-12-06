import type { AudioEditOperation, AudioSummary, PcmAudio } from "./types";

const maxFrames = 32 * 1024 * 1024;
const maxPreviewSeconds = 20 * 60;

export async function decodeAudioBuffer(bytes: ArrayBuffer, preferredRate?: number): Promise<PcmAudio> {
  // ACT: 优先用浏览器原生解码获取实时波形与零延迟试听；WKWebView 不支持的格式由 FFmpeg 兜底转 WAV 再解码。
  const contextRate = preferredRate && Number.isFinite(preferredRate)
    ? Math.max(8000, Math.min(96000, Math.round(preferredRate)))
    : 48000;
  const context = new OfflineAudioContext(1, 1, contextRate);
  const buffer = await context.decodeAudioData(bytes.slice(0));
  const channels = Math.min(2, Math.max(1, buffer.numberOfChannels));
  const frames = buffer.length;
  if (!frames) throw new Error("音频内容为空");
  const data: Float32Array[] = [];
  if (buffer.numberOfChannels <= 2) {
    for (let ch = 0; ch < channels; ch++) data.push(new Float32Array(buffer.getChannelData(ch)));
  } else {
    const left = new Float32Array(frames);
    const right = new Float32Array(frames);
    for (let ch = 0; ch < buffer.numberOfChannels; ch++) {
      const src = buffer.getChannelData(ch);
      const target = ch % 2 === 0 ? left : right;
      for (let i = 0; i < frames; i++) target[i] = target[i]! + src[i]!;
    }
    const leftScale = 1 / Math.ceil(buffer.numberOfChannels / 2);
    const rightScale = 1 / Math.floor(buffer.numberOfChannels / 2);
    for (let i = 0; i < frames; i++) {
      left[i] = left[i]! * leftScale;
      right[i] = right[i]! * rightScale;
    }
    data.push(left, right);
  }
  return { rate: buffer.sampleRate, channels, data };
}

function fadeLevel(curve: "linear" | "logarithmic" | "sCurve", t: number) {
  if (curve === "logarithmic") return Math.log10(1 + 9 * t);
  if (curve === "sCurve") return t * t * (3 - 2 * t);
  return t;
}

function buildFadeEnvelope(pcm: PcmAudio, seconds: number, fadeIn: boolean, curve: "linear" | "logarithmic" | "sCurve"): [number, number][] {
  const frames = pcm.data[0]?.length ?? 0;
  const duration = frames / pcm.rate;
  const count = Math.min(frames, Math.max(1, Math.round(seconds * pcm.rate)));
  const offset = fadeIn ? 0 : frames - count;
  const steps = Math.min(64, Math.max(0, count - 1));
  const points: [number, number][] = [];
  if (!fadeIn) points.push([0, 1]);
  for (let i = 0; i <= steps; i++) {
    const t = steps === 0 ? 0 : i / steps;
    const gain = count === 1 ? 0 : fadeLevel(curve, fadeIn ? t : 1 - t);
    const time = (offset + t * Math.max(0, count - 1)) / pcm.rate;
    points.push([time, gain]);
  }
  points.push([duration, fadeIn ? 1 : 0]);
  return points;
}

export function summarizePcm(pcm: PcmAudio, lastEdit?: AudioEditOperation): AudioSummary {
  const frames = pcm.data[0]?.length ?? 0;
  const duration = frames / pcm.rate;
  const buckets = Math.min(frames, 1000);
  const peaks: number[] = new Array(buckets);
  let maximum = 0;
  for (let bucket = 0; bucket < buckets; bucket++) {
    const start = Math.floor((bucket * frames) / buckets);
    const end = Math.max(start + 1, Math.floor(((bucket + 1) * frames) / buckets));
    let peak = 0;
    for (let ch = 0; ch < pcm.channels; ch++) {
      const channel = pcm.data[ch]!;
      for (let i = start; i < end; i++) {
        const value = Math.abs(channel[i]!);
        if (value > peak) peak = value;
      }
    }
    if (peak > maximum) maximum = peak;
    peaks[bucket] = Math.min(1, peak);
  }
  const envelope = lastEdit && (lastEdit.kind === "fadeIn" || lastEdit.kind === "fadeOut")
    ? buildFadeEnvelope(pcm, lastEdit.end - lastEdit.start, lastEdit.kind === "fadeIn", lastEdit.curve)
    : [];
  return { duration, frames, rate: pcm.rate, channels: pcm.channels, peaks, peak: maximum, envelope };
}

function clonePcm(pcm: PcmAudio): PcmAudio {
  return { rate: pcm.rate, channels: pcm.channels, data: pcm.data.map(ch => new Float32Array(ch)) };
}

async function matchFormat(pcm: PcmAudio, rate: number, channels: number): Promise<PcmAudio> {
  let working = pcm;
  if (working.channels !== channels) {
    const frames = working.data[0]?.length ?? 0;
    if (channels === 1 && working.channels === 2) {
      const mono = new Float32Array(frames);
      const l = working.data[0]!;
      const r = working.data[1]!;
      for (let i = 0; i < frames; i++) mono[i] = (l[i]! + r[i]!) * 0.5;
      working = { rate: working.rate, channels: 1, data: [mono] };
    } else if (channels === 2 && working.channels === 1) {
      working = { rate: working.rate, channels: 2, data: [new Float32Array(working.data[0]!), new Float32Array(working.data[0]!)] };
    }
  }
  if (working.rate === rate) return working;
  const frames = working.data[0]?.length ?? 0;
  const targetFrames = Math.max(1, Math.ceil((frames * rate) / working.rate));
  const offline = new OfflineAudioContext(working.channels, targetFrames, rate);
  const buffer = offline.createBuffer(working.channels, frames, working.rate);
  for (let ch = 0; ch < working.channels; ch++) buffer.copyToChannel(new Float32Array(working.data[ch]!), ch);
  const source = offline.createBufferSource();
  source.buffer = buffer;
  source.connect(offline.destination);
  source.start(0);
  const rendered = await offline.startRendering();
  const data: Float32Array[] = [];
  for (let ch = 0; ch < working.channels; ch++) data.push(new Float32Array(rendered.getChannelData(ch)));
  return { rate, channels: working.channels, data };
}

function frameAt(frames: number, rate: number, seconds: number) {
  if (!Number.isFinite(seconds) || seconds < 0 || seconds > frames / rate + 0.5 / rate) {
    throw new Error("选区超出音频范围");
  }
  return Math.min(frames, Math.round(seconds * rate));
}

/** 对不含 transform 的编辑历史执行毫秒级内存试听渲染；含 transform 时返回 null 交由 FFmpeg 渲染精确预览。 */
export async function applyEditsInMemory(
  sources: Map<string, PcmAudio>,
  primaryId: string,
  operations: AudioEditOperation[],
): Promise<PcmAudio | null> {
  if (operations.some(op => op.kind === "transform")) return null;
  const base = sources.get(primaryId);
  if (!base) throw new Error("未找到初始音频");
  if (!operations.length) return base;
  let current = clonePcm(base);

  for (const op of operations) {
    const frames = current.data[0]?.length ?? 0;
    const duration = frames / current.rate;
    if (op.kind === "trim") {
      const a = frameAt(frames, current.rate, op.start);
      const b = frameAt(frames, current.rate, op.end);
      if (a >= b) throw new Error("选区结束时间必须晚于开始时间");
      current = { rate: current.rate, channels: current.channels, data: current.data.map(ch => ch.slice(a, b)) };
    } else if (op.kind === "cut") {
      const a = frameAt(frames, current.rate, op.start);
      const b = frameAt(frames, current.rate, op.end);
      if (a >= b) throw new Error("选区结束时间必须晚于开始时间");
      if (b - a === frames) throw new Error("不能剪掉整段音频");
      const nextLen = frames - (b - a);
      current = {
        rate: current.rate,
        channels: current.channels,
        data: current.data.map(ch => {
          const out = new Float32Array(nextLen);
          out.set(ch.subarray(0, a), 0);
          out.set(ch.subarray(b), a);
          return out;
        }),
      };
    } else if (op.kind === "gain" || op.kind === "normalize") {
      let scale = 1;
      if (op.kind === "gain") {
        if (!Number.isFinite(op.gain) || op.gain < -60 || op.gain > 24) throw new Error("增益必须在 -60 至 24 dB 之间");
        scale = 10 ** (op.gain / 20);
      } else {
        let peak = 0;
        for (const ch of current.data) {
          for (let i = 0; i < ch.length; i++) {
            const v = Math.abs(ch[i]!);
            if (v > peak) peak = v;
          }
        }
        scale = peak > 0 ? 1 / peak : 1;
      }
      for (const ch of current.data) {
        for (let i = 0; i < ch.length; i++) ch[i] = ch[i]! * scale;
      }
    } else if (op.kind === "fadeIn" || op.kind === "fadeOut") {
      const seconds = op.end - op.start;
      if (!Number.isFinite(seconds) || seconds <= 0 || seconds > duration) throw new Error("淡化时长必须大于 0 且不超过音频时长");
      const count = Math.min(frames, Math.max(1, Math.round(seconds * current.rate)));
      const fadeIn = op.kind === "fadeIn";
      const first = fadeIn ? 0 : frames - count;
      for (let i = 0; i < count; i++) {
        const value = count === 1 ? 0 : fadeLevel(op.curve, fadeIn ? i / (count - 1) : 1 - i / (count - 1));
        for (const ch of current.data) ch[first + i] = ch[first + i]! * value;
      }
    } else if (op.kind === "join") {
      const otherRaw = sources.get(op.sourceId);
      if (!otherRaw) throw new Error("拼接文件已失效，请重新选择");
      const other = await matchFormat(otherRaw, current.rate, current.channels);
      const otherFrames = other.data[0]?.length ?? 0;
      const overlap = Math.min(Math.floor(current.rate / 200), frames, otherFrames);
      const nextFrames = frames + otherFrames - overlap;
      if (nextFrames > maxFrames || nextFrames / current.rate > maxPreviewSeconds) {
        throw new Error("拼接后音频超出预览时长限制");
      }
      const nextData = current.data.map((ch, idx) => {
        const otherCh = other.data[idx]!;
        const out = new Float32Array(nextFrames);
        out.set(ch, 0);
        const offset = frames - overlap;
        for (let i = 0; i < overlap; i++) {
          const weight = (i + 1) / (overlap + 1);
          out[offset + i] = ch[offset + i]! * (1 - weight) + otherCh[i]! * weight;
        }
        out.set(otherCh.subarray(overlap), frames);
        return out;
      });
      current = { rate: current.rate, channels: current.channels, data: nextData };
    }
  }
  return current;
}

/** 编码 16-bit PCM WAV 供 <audio> 即时试听，避免在主线程依赖外部编码库。 */
export function encodeWavPreview(pcm: PcmAudio): Uint8Array {
  const frames = pcm.data[0]?.length ?? 0;
  const channels = pcm.channels;
  const dataBytes = frames * channels * 2;
  const buffer = new ArrayBuffer(44 + dataBytes);
  const view = new DataView(buffer);
  const writeAscii = (offset: number, text: string) => {
    for (let i = 0; i < text.length; i++) view.setUint8(offset + i, text.charCodeAt(i));
  };
  writeAscii(0, "RIFF");
  view.setUint32(4, 36 + dataBytes, true);
  writeAscii(8, "WAVE");
  writeAscii(12, "fmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, channels, true);
  view.setUint32(24, pcm.rate, true);
  view.setUint32(28, pcm.rate * channels * 2, true);
  view.setUint16(32, channels * 2, true);
  view.setUint16(34, 16, true);
  writeAscii(36, "data");
  view.setUint32(40, dataBytes, true);

  let offset = 44;
  for (let i = 0; i < frames; i++) {
    for (let ch = 0; ch < channels; ch++) {
      const sample = Math.max(-1, Math.min(1, pcm.data[ch]![i]!));
      view.setInt16(offset, sample < 0 ? Math.round(sample * 32768) : Math.round(sample * 32767), true);
      offset += 2;
    }
  }
  return new Uint8Array(buffer);
}
