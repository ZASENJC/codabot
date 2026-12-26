// 小票打印与撕纸的音效：用 Web Audio 现场合成（白噪声经滤波加包络，走纸再叠一点电机低鸣），不打包音频文件。
// ACT: 目前没有音效开关，跟随系统音量；以后要静音时在设置里加开关，在这里统一判断。
import { isLinux } from "@/lib/platform";

let context: AudioContext | undefined;
let noise: AudioBuffer | undefined;
// 音效播放结束后静默 1.5s 主动挂起 AudioContext，释放 PipeWire 等系统的常驻活跃音频流。
const idleSuspendMs = 1_500;
let suspendTimer: ReturnType<typeof setTimeout> | undefined;
let suspendDeadlineMs = 0;
let suspendToken = 0;
let playToken = 0;
let suspending: Promise<void> | undefined;

function ensureContext(): AudioContext | undefined {
  if (typeof AudioContext === "undefined") return undefined;
  context ??= new AudioContext();
  return context;
}

function clearIdleSuspend() {
  if (suspendTimer !== undefined) {
    clearTimeout(suspendTimer);
    suspendTimer = undefined;
  }
  suspendDeadlineMs = 0;
}

function suspendContext(audio: AudioContext, expectedToken: number) {
  if (expectedToken !== playToken || suspendTimer !== undefined || audio.state !== "running" || suspending) return;
  let task: Promise<void>;
  task = audio.suspend().catch(() => {}).finally(() => {
    if (suspending === task) suspending = undefined;
  });
  suspending = task;
}

async function ensureRunning(audio: AudioContext): Promise<boolean> {
  while (suspending) await suspending;
  if (audio.state !== "running") {
    await audio.resume();
  }
  while (suspending) {
    await suspending;
    if (audio.state !== "running") await audio.resume();
  }
  return audio.state === "running";
}

function scheduleIdleSuspend(tailMs: number) {
  suspendToken = playToken;
  const target = Date.now() + Math.max(0, tailMs) + idleSuspendMs;
  if (target <= suspendDeadlineMs && suspendTimer !== undefined) return;
  suspendDeadlineMs = target;
  if (suspendTimer !== undefined) clearTimeout(suspendTimer);
  const delay = Math.max(0, suspendDeadlineMs - Date.now());
  suspendTimer = setTimeout(() => {
    suspendTimer = undefined;
    suspendDeadlineMs = 0;
    if (context) suspendContext(context, suspendToken);
  }, delay);
}

// 浏览器只允许在用户手势里启动音频：点开胶囊时调用一次，之后到点自动撕纸也能出声；Linux 下空闲后自动挂起。
export function prepareReceiptSound() {
  if (!isLinux) {
    if (typeof AudioContext === "undefined") return;
    context ??= new AudioContext();
    void context.resume().catch(() => {});
    return;
  }
  const audio = ensureContext();
  if (!audio) return;
  const token = playToken;
  void ensureRunning(audio).then(running => {
    if (running && token === playToken && suspendTimer === undefined) {
      scheduleIdleSuspend(0);
    }
  }).catch(() => {});
}

function withAudio(play: (audio: AudioContext) => number) {
  if (!isLinux) {
    if (context?.state === "running") play(context);
    return;
  }
  const audio = context;
  if (!audio) return;
  playToken += 1;
  clearIdleSuspend();
  const run = () => {
    const tailMs = play(audio);
    scheduleIdleSuspend(tailMs);
  };
  if (!suspending && audio.state === "running") {
    run();
    return;
  }
  void ensureRunning(audio).then(running => {
    if (running) run();
  }).catch(() => {});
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
  withAudio(audio => {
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
    return Math.max(0, delayMs) + total * 1000 + 60;
  });
}

// 撕纸：高频噪声一路扫低，中间断续几下，像纸纤维被一根根扯开。
export function playTearSound() {
  withAudio(audio => {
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
    return 400;
  });
}
