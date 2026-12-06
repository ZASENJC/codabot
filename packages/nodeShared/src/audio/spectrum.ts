import type { AudioSpectrumWindow, PcmAudio } from "./types";

function fft(real: Float32Array, imag: Float32Array) {
  const n = real.length;
  let j = 0;
  for (let i = 1; i < n; i++) {
    let bit = n >> 1;
    while (j & bit) {
      j ^= bit;
      bit >>= 1;
    }
    j ^= bit;
    if (i < j) {
      const tr = real[i]!;
      real[i] = real[j]!;
      real[j] = tr;
      const ti = imag[i]!;
      imag[i] = imag[j]!;
      imag[j] = ti;
    }
  }
  for (let size = 2; size <= n; size <<= 1) {
    const half = size >> 1;
    const angle = (-2 * Math.PI) / size;
    const wr = Math.cos(angle);
    const wi = Math.sin(angle);
    for (let start = 0; start < n; start += size) {
      let ur = 1;
      let ui = 0;
      for (let k = 0; k < half; k++) {
        const a = start + k;
        const b = a + half;
        const tr = ur * real[b]! - ui * imag[b]!;
        const ti = ur * imag[b]! + ui * real[b]!;
        real[b] = real[a]! - tr;
        imag[b] = imag[a]! - ti;
        real[a] = real[a]! + tr;
        imag[a] = imag[a]! + ti;
        const nextUr = ur * wr - ui * wi;
        ui = ur * wi + ui * wr;
        ur = nextUr;
      }
    }
  }
}

export function analyzeSpectrum(pcm: PcmAudio, windowSize: 512 | 1024 | 2048 | 4096, scale: "linear" | "logarithmic"): AudioSpectrumWindow[] {
  if (![512, 1024, 2048, 4096].includes(windowSize)) throw new Error("频谱窗口必须为 512、1024、2048 或 4096");
  const frames = pcm.data[0]?.length ?? 0;
  if (!frames) throw new Error("音频内容为空");
  const logarithmic = scale === "logarithmic";
  const columns = Math.max(1, Math.min(256, Math.ceil(frames / (windowSize / 2))));
  const rows = 128;
  const maxHz = pcm.rate / 2;
  const minHz = Math.min(20, maxHz);
  const duration = frames / pcm.rate;
  const half = windowSize >> 1;
  const hann = new Float32Array(windowSize);
  for (let i = 0; i < windowSize; i++) hann[i] = 0.5 - 0.5 * Math.cos((2 * Math.PI * i) / windowSize);

  const rowBounds = new Int32Array(rows + 1);
  const frequencies = new Float32Array(rows);
  for (let r = 0; r <= rows; r++) {
    const t = r / rows;
    const hz = logarithmic ? minHz * (maxHz / minHz) ** t : maxHz * t;
    const bin = Math.min(half, Math.floor((hz * windowSize) / pcm.rate));
    rowBounds[r] = bin;
    if (r < rows) frequencies[r] = bin * (pcm.rate / windowSize);
  }

  const real = new Float32Array(windowSize);
  const imag = new Float32Array(windowSize);
  const power = new Float32Array(half + 1);
  const windows: AudioSpectrumWindow[] = [];

  for (let col = 0; col < columns; col++) {
    const center = Math.floor((col * frames) / columns);
    power.fill(0);
    for (let ch = 0; ch < pcm.channels; ch++) {
      const channel = pcm.data[ch]!;
      for (let i = 0; i < windowSize; i++) {
        const frame = center + i - half;
        real[i] = frame >= 0 && frame < frames ? channel[frame]! * hann[i]! : 0;
        imag[i] = 0;
      }
      fft(real, imag);
      for (let i = 0; i <= half; i++) {
        power[i] = power[i]! + (real[i]! * real[i]! + imag[i]! * imag[i]!) / pcm.channels;
      }
    }
    const magnitudes = new Float32Array(rows);
    for (let row = 0; row < rows; row++) {
      const a = rowBounds[row]!;
      const b = Math.min(half + 1, Math.max(a + 1, rowBounds[row + 1]!));
      let peak = 0;
      for (let i = a; i < b; i++) {
        const mag = (Math.sqrt(power[i]!) * 4) / windowSize;
        if (mag > peak) peak = mag;
      }
      const db = 20 * Math.log10(Math.max(peak, 0.00001));
      magnitudes[row] = Math.max(-100, Math.min(0, db));
    }
    windows.push({ time: (col * duration) / columns, frequencies, magnitudes });
  }
  return windows;
}
