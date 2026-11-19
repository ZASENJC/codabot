import { spawn, type ChildProcessByStdio } from "node:child_process";
import type { Readable, Writable } from "node:stream";
import type { DesktopRuntime, MusicPulseFrame } from "@coda/contracts/desktop";
import { resolveMusicCapture } from "./platform";

// 定位条音乐律动：有订阅者时启动平台辅助程序抓系统混音，约 30 帧/秒算出 8 段频带强度与节拍，全部退订后停止。
// 声音只在本进程内存里做频谱计算，不保存、不上传；对外只给数值，且只在判定为正在播放时推送。
const frameInterval = 33;
const windowSize = 1024;
const bandCount = 8;
const lowHz = 50;
const highHz = 12000;
// 持续约 0.8 秒高于 -50 dBFS 才算在播放，静音约 2 秒后停止；超过 150ms 没收到样本按静音处理（Windows 回环无声时不出数据）。
const silenceRms = 0.003;
const playOnFrames = 24;
const playOffFrames = 60;
const staleAfter = 150;
// 各频段按自身近期峰值归一化：峰值每帧衰减 0.5%，并设下限，避免把底噪放大成律动。
const peakDecay = 0.995;
const minPeak = 0.5;
const restartDelay = 3000;
// 辅助程序退出码 2：当前系统或设备不支持，本轮订阅不再重启。
const unsupportedExit = 2;

const hann = Float64Array.from({ length: windowSize }, (_, index) => 0.5 - 0.5 * Math.cos((2 * Math.PI * index) / (windowSize - 1)));
const twiddleRe = Float64Array.from({ length: windowSize / 2 }, (_, index) => Math.cos((-2 * Math.PI * index) / windowSize));
const twiddleIm = Float64Array.from({ length: windowSize / 2 }, (_, index) => Math.sin((-2 * Math.PI * index) / windowSize));
const bitReverse = Uint16Array.from({ length: windowSize }, (_, index) => {
  let reversed = 0;
  for (let bit = 1, value = index; bit < windowSize; bit <<= 1, value >>= 1) reversed = (reversed << 1) | (value & 1);
  return reversed;
});

// 原地基 2 FFT，输入加汉宁窗。
function fft(samples: Float32Array, re: Float64Array, im: Float64Array) {
  for (let index = 0; index < windowSize; index++) {
    re[bitReverse[index]!] = samples[index]! * hann[index]!;
    im[bitReverse[index]!] = 0;
  }
  for (let size = 2; size <= windowSize; size <<= 1) {
    const half = size >> 1;
    const stride = windowSize / size;
    for (let start = 0; start < windowSize; start += size) {
      for (let offset = 0; offset < half; offset++) {
        const a = start + offset;
        const b = a + half;
        const wr = twiddleRe[offset * stride]!;
        const wi = twiddleIm[offset * stride]!;
        const tr = wr * re[b]! - wi * im[b]!;
        const ti = wr * im[b]! + wi * re[b]!;
        re[b] = re[a]! - tr;
        im[b] = im[a]! - ti;
        re[a] = re[a]! + tr;
        im[a] = im[a]! + ti;
      }
    }
  }
}

function createAnalyzer(sampleRate: number) {
  const ring = new Float32Array(windowSize);
  const ordered = new Float32Array(windowSize);
  const re = new Float64Array(windowSize);
  const im = new Float64Array(windowSize);
  // 频段按对数均分 50 Hz 到 12 kHz（低采样率时截到奈奎斯特频率以内），换算成 FFT 下标，每段至少一个下标。
  const topHz = Math.min(highHz, sampleRate * 0.45);
  const edges = Array.from({ length: bandCount + 1 }, (_, index) => Math.min(windowSize / 2, Math.max(1, Math.round(lowHz * (topHz / lowHz) ** (index / bandCount) * windowSize / sampleRate))));
  const peaks = new Array<number>(bandCount).fill(minPeak);
  const levels = new Array<number>(bandCount).fill(0);
  let write = 0;
  let pending = Buffer.alloc(0);
  let lastSampleAt = 0;
  let loud = 0;
  let quiet = 0;
  let playing = false;
  let bassAverage = 0;
  let lastBeat = 0;

  function push(chunk: Buffer, now: number) {
    const data = pending.length ? Buffer.concat([pending, chunk]) : chunk;
    const usable = data.length - (data.length % 4);
    for (let offset = 0; offset < usable; offset += 4) {
      ring[write] = data.readFloatLE(offset);
      write = (write + 1) % windowSize;
    }
    pending = Buffer.from(data.subarray(usable));
    if (usable) lastSampleAt = now;
  }

  function frame(now: number): MusicPulseFrame | undefined {
    const stale = now - lastSampleAt > staleAfter;
    let energy = 0;
    for (let index = 0; index < windowSize; index++) {
      const sample = stale ? 0 : ring[(write + index) % windowSize]!;
      ordered[index] = sample;
      energy += sample * sample;
    }
    if (Math.sqrt(energy / windowSize) > silenceRms) { loud++; quiet = 0; } else { quiet++; loud = 0; }
    const wasPlaying = playing;
    if (!playing && loud >= playOnFrames) playing = true;
    if (playing && quiet >= playOffFrames) playing = false;
    if (!playing) {
      levels.fill(0);
      return wasPlaying ? { bands: [...levels], beat: false, playing: false } : undefined;
    }
    fft(ordered, re, im);
    const amplitudes = edges.slice(0, bandCount).map((from, band) => {
      const to = Math.max(edges[band + 1]!, from + 1);
      let sum = 0;
      for (let bin = from; bin < to; bin++) sum += re[bin]! ** 2 + im[bin]! ** 2;
      return Math.sqrt(sum / (to - from));
    });
    amplitudes.forEach((amplitude, band) => {
      peaks[band] = Math.max(amplitude, peaks[band]! * peakDecay, minPeak);
      const target = (amplitude / peaks[band]!) ** 0.7;
      const current = levels[band]!;
      levels[band] = current + (target - current) * (target > current ? 0.6 : 0.2);
    });
    // 节拍：低频两段的能量明显高于近期均值，且距上一拍至少 250ms。
    const bass = amplitudes[0]! + amplitudes[1]!;
    const beat = bass > bassAverage * 1.4 && levels[0]! > 0.3 && now - lastBeat > 250;
    bassAverage = bassAverage * 0.92 + bass * 0.08;
    if (beat) lastBeat = now;
    return { bands: levels.map(level => Math.round(level * 100) / 100), beat, playing: true };
  }

  return { push, frame, get playing() { return playing; } };
}

export default function createMusicPulse(resourcesFolder: string): DesktopRuntime["musicPulse"] {
  const capture = resolveMusicCapture(resourcesFolder);
  if (!capture) return undefined;
  const listeners = new Set<(frame: MusicPulseFrame) => void>();
  let child: ChildProcessByStdio<Writable, Readable, Readable> | undefined;
  let analyzer: ReturnType<typeof createAnalyzer> | undefined;
  let ticker: ReturnType<typeof setInterval> | undefined;
  let restartTimer: ReturnType<typeof setTimeout> | undefined;
  let unsupported = false;

  const emit = (frame: MusicPulseFrame) => listeners.forEach(listener => listener(frame));

  function halt() {
    clearInterval(ticker);
    ticker = undefined;
    if (analyzer?.playing) emit({ bands: new Array<number>(bandCount).fill(0), beat: false, playing: false });
    analyzer = undefined;
  }

  function start() {
    if (child || unsupported || !listeners.size) return;
    const proc = spawn(capture!.command, capture!.args, { stdio: ["pipe", "pipe", "pipe"], windowsHide: true });
    child = proc;
    let header = capture!.sampleRate === undefined ? Buffer.alloc(0) : undefined;
    if (capture!.sampleRate) analyzer = createAnalyzer(capture!.sampleRate);
    let errorText = "";
    proc.stdout.on("data", (chunk: Buffer) => {
      if (child !== proc) return;
      let data = chunk;
      if (header) {
        header = Buffer.concat([header, data]);
        if (header.length < 4) return;
        const sampleRate = header.readUInt32LE(0);
        data = header.subarray(4);
        header = undefined;
        if (sampleRate < 8000 || sampleRate > 384000) {
          errorText = `采样率无效：${sampleRate}`;
          unsupported = true;
          proc.kill();
          return;
        }
        analyzer = createAnalyzer(sampleRate);
      }
      analyzer?.push(data, performance.now());
    });
    proc.stderr.on("data", (chunk: Buffer) => { errorText = (errorText + chunk.toString()).slice(-500); });
    proc.stdin.on("error", () => {});
    proc.on("error", error => {
      if (child !== proc) return;
      console.error("音乐律动采集无法启动：", error);
      unsupported = true;
      child = undefined;
      halt();
    });
    proc.on("exit", code => {
      if (child !== proc) return;
      child = undefined;
      halt();
      if (errorText.trim()) console.error(`音乐律动采集已结束（${code}）：${errorText.trim()}`);
      if (code === unsupportedExit) unsupported = true;
      // ACT: 输出设备切换等导致的退出隔 3 秒重启，读取新设备的采样率；不做逐次退避。
      else if (listeners.size) restartTimer = setTimeout(start, restartDelay);
    });
    ticker = setInterval(() => {
      const frame = analyzer?.frame(performance.now());
      if (frame) emit(frame);
    }, frameInterval);
  }

  function stop() {
    clearTimeout(restartTimer);
    const proc = child;
    child = undefined;
    // 下次订阅（重新进入 Coda 页）时再试一次，接上新插入的设备。
    unsupported = false;
    halt();
    if (proc) {
      proc.stdin.end();
      proc.kill();
    }
  }

  return {
    subscribe(listener) {
      listeners.add(listener);
      start();
      return () => {
        listeners.delete(listener);
        if (!listeners.size) stop();
      };
    },
  };
}
