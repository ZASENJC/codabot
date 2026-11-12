// 小票打印与撕纸的音效：用 Web Audio 现场合成（白噪声经滤波加包络，走纸再叠一点电机低鸣），不打包音频文件。
// ACT: 目前没有音效开关，跟随系统音量；以后要静音时在设置里加开关，在这里统一判断。
let context: AudioContext | undefined;
let noise: AudioBuffer | undefined;

// 浏览器只允许在用户手势里启动音频：点开胶囊时调用一次，之后到点自动撕纸也能出声。
export function prepareReceiptSound() {
  if (typeof AudioContext === "undefined") return;
  context ??= new AudioContext();
  void context.resume().catch(() => {});
}

function running() {
  return context?.state === "running" ? context : undefined;
}

function noiseSource(audio: AudioContext) {
  if (!noise) {
    noise = audio.createBuffer(1, audio.sampleRate, audio.sampleRate);
    const samples = noise.getChannelData(0);
    for (let index = 0; index < samples.length; index++) samples[index] = Math.random() * 2 - 1;
  }
  const source = audio.createBufferSource();
  source.buffer = noise;
  source.loop = true;
  return source;
}

// 一段滤波噪声：起音 12ms，指数衰减到 duration 结束；可选让滤波频率一路滑到 sweepTo。
type Burst = { at: number; duration: number; frequency: number; sweepTo?: number; q: number; gain: number; type?: BiquadFilterType };
function burst(audio: AudioContext, { at, duration, frequency, sweepTo, q, gain, type = "bandpass" }: Burst, output: AudioNode = audio.destination) {
  const source = noiseSource(audio);
  const filter = audio.createBiquadFilter();
  filter.type = type;
  filter.Q.value = q;
  filter.frequency.setValueAtTime(frequency, at);
  if (sweepTo) filter.frequency.exponentialRampToValueAtTime(sweepTo, at + duration);
  const level = audio.createGain();
  level.gain.setValueAtTime(0, at);
  level.gain.linearRampToValueAtTime(gain, at + 0.012);
  level.gain.exponentialRampToValueAtTime(0.0001, at + duration);
  source.connect(filter).connect(level).connect(output);
  source.start(at);
  source.stop(at + duration + 0.02);
}

function hum(audio: AudioContext, at: number, duration: number) {
  const motor = audio.createOscillator();
  motor.type = "square";
  motor.frequency.setValueAtTime(92, at);
  motor.frequency.linearRampToValueAtTime(118, at + duration);
  const filter = audio.createBiquadFilter();
  filter.type = "lowpass";
  filter.frequency.value = 520;
  const level = audio.createGain();
  level.gain.setValueAtTime(0, at);
  level.gain.linearRampToValueAtTime(0.035, at + 0.02);
  level.gain.exponentialRampToValueAtTime(0.0001, at + duration);
  motor.connect(filter).connect(level).connect(audio.destination);
  motor.start(at);
  motor.stop(at + duration + 0.02);
}

// 走纸：与出纸动画的四段（dailyUsage 的 receiptFeed 关键帧 0/30/55/80%）对齐，每段先「咔」一下再「滋——」地走纸。
const feedSteps = [[0, 0.3], [0.3, 0.25], [0.55, 0.25], [0.8, 0.2]] as const;
export function playFeedSound(delayMs: number, durationMs: number) {
  const audio = running();
  if (!audio) return;
  const start = audio.currentTime + delayMs / 1000;
  // 减弱动效时动画时长为 0，仍响一小段让人知道打印过。
  const total = Math.max(durationMs, 240) / 1000;
  for (const [offset, length] of feedSteps) {
    const at = start + offset * total;
    const duration = length * total * 0.9;
    burst(audio, { at, duration: 0.03, frequency: 3800, q: 0.7, gain: 0.07, type: "highpass" });
    burst(audio, { at, duration, frequency: 2300, sweepTo: 1700, q: 1.4, gain: 0.06 });
    hum(audio, at, duration);
  }
}

// 撕纸：高频噪声一路扫低，中间断续几下，像纸纤维被一根根扯开。
export function playTearSound() {
  const audio = running();
  if (!audio) return;
  const at = audio.currentTime;
  const crackle = audio.createGain();
  crackle.connect(audio.destination);
  crackle.gain.setValueAtTime(1, at);
  for (let index = 1; index < 7; index++) {
    const dip = at + index * 0.04 + Math.random() * 0.015;
    crackle.gain.setValueAtTime(0.25, dip);
    crackle.gain.setValueAtTime(1, dip + 0.012);
  }
  burst(audio, { at, duration: 0.34, frequency: 5200, sweepTo: 1300, q: 0.9, gain: 0.16 }, crackle);
}
