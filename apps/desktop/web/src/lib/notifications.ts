import axios from "axios";
import { isLinux, isMacWindow, isTauriShell } from "@/lib/platform";
import { notificationSettings, type NotificationDeliveryMode, type NotificationSoundStyle } from "@/stores/settings";

export type AttentionEventKind = "done" | "ask" | "approval";

export type AttentionNotice = {
  kind: AttentionEventKind;
  title?: string;
  body?: string;
  dedupeKey?: string;
};

export type NotificationDeliveryOption = {
  value: NotificationDeliveryMode;
  label: string;
};

export const notificationDeliveryOptions: readonly NotificationDeliveryOption[] = [
  { value: "unfocused", label: "仅在未聚焦时" },
  { value: "always", label: "始终提醒" },
  { value: "off", label: "关闭" },
];

export type NotificationSoundOption = {
  value: NotificationSoundStyle;
  label: string;
  desc: string;
};

export const notificationSoundOptions: readonly NotificationSoundOption[] = [
  { value: "off", label: "关闭", desc: "不播放提示音" },
  { value: "glass", label: "清透玻璃", desc: "干净通透的双音泛音，轻盈克制" },
  { value: "marimba", label: "温润木琴", desc: "柔和琴槌瞬态与低通共鸣，圆润耐听" },
  { value: "rhodes", label: "柔和电钢琴", desc: "微失谐和弦轻拂与空间余韵，温和松弛" },
  { value: "system", label: "系统默认", desc: "跟随系统通知播放自带提示音" },
];

const defaultTitles: Record<AttentionEventKind, string> = {
  done: "任务已完成",
  ask: "Coda 向你提问",
  approval: "需要你授权确认",
};

// 去重与防连环打扰窗口：同 key 10 秒内只触发一次，全局 1.2 秒内合并多次提示。
const dedupeWindowMs = 10_000;
const throttleWindowMs = 1_200;
const seenKeys = new Map<string, number>();
let lastNotifiedAt = 0;

type SynthGraph = {
  ctx: AudioContext;
  bus: DynamicsCompressorNode;
  reverbSend: GainNode;
  noiseBuffer?: AudioBuffer;
};

let graph: SynthGraph | undefined;
let unlockBound = false;
// 发声结束后静默 1.5s 主动挂起 AudioContext，释放 Linux PipeWire 等系统的常驻活跃音频流。
const idleSuspendMs = 1_500;
const soundTailMs: Record<Exclude<NotificationSoundStyle, "off" | "system">, number> = {
  glass: 1_150,
  marimba: 1_050,
  rhodes: 1_250,
};
let suspendTimer: ReturnType<typeof setTimeout> | undefined;
let suspendDeadlineMs = 0;
let suspendToken = 0;
let playToken = 0;
let suspending: Promise<void> | undefined;

function clearIdleSuspend() {
  if (suspendTimer !== undefined) {
    clearTimeout(suspendTimer);
    suspendTimer = undefined;
  }
  suspendDeadlineMs = 0;
}

function suspendContext(ctx: AudioContext, expectedToken: number) {
  if (expectedToken !== playToken || suspendTimer !== undefined || ctx.state !== "running" || suspending) return;
  let task: Promise<void>;
  task = ctx.suspend().catch(() => {}).finally(() => {
    if (suspending === task) suspending = undefined;
  });
  suspending = task;
}

async function ensureRunning(ctx: AudioContext): Promise<boolean> {
  while (suspending) await suspending;
  if (ctx.state !== "running") {
    await ctx.resume();
  }
  while (suspending) {
    await suspending;
    if (ctx.state !== "running") await ctx.resume();
  }
  return ctx.state === "running";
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
    if (graph) suspendContext(graph.ctx, suspendToken);
  }, delay);
}

function ensureGraph(): SynthGraph | undefined {
  if (typeof window === "undefined") return undefined;
  const AudioContextCtor = window.AudioContext ?? (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (!AudioContextCtor) return undefined;
  if (!graph) {
    const ctx = new AudioContextCtor();
    const bus = ctx.createDynamicsCompressor();
    bus.threshold.value = -14;
    bus.knee.value = 18;
    bus.ratio.value = 4;
    bus.attack.value = 0.004;
    bus.release.value = 0.16;

    const masterGain = ctx.createGain();
    masterGain.gain.value = 0.78;

    // 轻柔短延迟营造一点空气空间感，避免纯正弦音干瘪。
    const delay = ctx.createDelay(0.4);
    delay.delayTime.value = 0.085;
    const feedback = ctx.createGain();
    feedback.gain.value = 0.22;
    const damp = ctx.createBiquadFilter();
    damp.type = "lowpass";
    damp.frequency.value = 2800;
    const wet = ctx.createGain();
    wet.gain.value = 0.18;

    const reverbSend = ctx.createGain();
    reverbSend.gain.value = 1;
    reverbSend.connect(delay);
    delay.connect(damp);
    damp.connect(feedback);
    feedback.connect(delay);
    damp.connect(wet);
    wet.connect(bus);

    bus.connect(masterGain);
    masterGain.connect(ctx.destination);
    graph = { ctx, bus, reverbSend };
  }
  if (!isLinux && graph.ctx.state === "suspended") {
    void graph.ctx.resume().catch(() => {});
  }
  return graph;
}

function getNoiseBuffer(active: SynthGraph): AudioBuffer {
  if (!active.noiseBuffer) {
    const length = Math.floor(active.ctx.sampleRate * 0.2);
    const buffer = active.ctx.createBuffer(1, length, active.ctx.sampleRate);
    const samples = buffer.getChannelData(0);
    for (let index = 0; index < length; index++) samples[index] = Math.random() * 2 - 1;
    active.noiseBuffer = buffer;
  }
  return active.noiseBuffer;
}

// 在首次用户手势时解锁 AudioContext；Linux 下验证成功立即挂起，等真正发声时再唤醒并在播完后挂起，避免空转音频流。
export function initNotificationAudio() {
  if (unlockBound || typeof window === "undefined") return;
  unlockBound = true;
  const unlock = () => {
    const active = ensureGraph();
    if (!active) return;
    if (!isLinux) {
      void active.ctx.resume().then(() => {
        if (active.ctx.state === "running") {
          window.removeEventListener("pointerdown", unlock, true);
          window.removeEventListener("keydown", unlock, true);
          window.removeEventListener("touchstart", unlock, true);
        }
      }).catch(() => {});
      return;
    }
    const token = playToken;
    void ensureRunning(active.ctx).then(running => {
      if (!running) return;
      window.removeEventListener("pointerdown", unlock, true);
      window.removeEventListener("keydown", unlock, true);
      window.removeEventListener("touchstart", unlock, true);
      if (token === playToken && suspendTimer === undefined) {
        suspendContext(active.ctx, token);
      }
    }).catch(() => {});
  };
  window.addEventListener("pointerdown", unlock, true);
  window.addEventListener("keydown", unlock, true);
  window.addEventListener("touchstart", unlock, true);
}

function playGlass(active: SynthGraph, start: number) {
  const { ctx, bus, reverbSend } = active;
  const note = (freq: number, at: number, dur: number, gain: number) => {
    const out = ctx.createGain();
    out.gain.setValueAtTime(0.0001, at);
    out.gain.linearRampToValueAtTime(gain, at + 0.007);
    out.gain.exponentialRampToValueAtTime(0.0001, at + dur);
    out.connect(bus);
    out.connect(reverbSend);

    const osc1 = ctx.createOscillator();
    osc1.type = "sine";
    osc1.frequency.setValueAtTime(freq, at);
    osc1.connect(out);
    osc1.start(at);
    osc1.stop(at + dur + 0.03);

    const osc2 = ctx.createOscillator();
    osc2.type = "sine";
    osc2.frequency.setValueAtTime(freq * 2, at);
    const g2 = ctx.createGain();
    g2.gain.setValueAtTime(0.0001, at);
    g2.gain.linearRampToValueAtTime(gain * 0.22, at + 0.005);
    g2.gain.exponentialRampToValueAtTime(0.0001, at + dur * 0.55);
    osc2.connect(g2).connect(bus);
    g2.connect(reverbSend);
    osc2.start(at);
    osc2.stop(at + dur * 0.6 + 0.02);
  };
  note(659.25, start, 0.34, 0.2);
  note(987.77, start + 0.115, 0.56, 0.22);
  note(1318.5, start + 0.12, 0.42, 0.06);
}

function playMarimba(active: SynthGraph, start: number) {
  const { ctx, bus, reverbSend } = active;
  const noise = getNoiseBuffer(active);
  const note = (freq: number, at: number, dur: number, gain: number) => {
    const filter = ctx.createBiquadFilter();
    filter.type = "lowpass";
    filter.frequency.setValueAtTime(Math.min(2800, freq * 3.8), at);
    filter.Q.value = 0.7;
    filter.connect(bus);
    filter.connect(reverbSend);

    const body = ctx.createOscillator();
    body.type = "sine";
    body.frequency.setValueAtTime(freq, at);
    const bodyGain = ctx.createGain();
    bodyGain.gain.setValueAtTime(0.0001, at);
    bodyGain.gain.linearRampToValueAtTime(gain, at + 0.005);
    bodyGain.gain.exponentialRampToValueAtTime(0.0001, at + dur);
    body.connect(bodyGain).connect(filter);
    body.start(at);
    body.stop(at + dur + 0.03);

    const bar = ctx.createOscillator();
    bar.type = "sine";
    bar.frequency.setValueAtTime(freq * 4, at);
    const barGain = ctx.createGain();
    barGain.gain.setValueAtTime(0.0001, at);
    barGain.gain.linearRampToValueAtTime(gain * 0.14, at + 0.003);
    barGain.gain.exponentialRampToValueAtTime(0.0001, at + 0.068);
    bar.connect(barGain).connect(filter);
    bar.start(at);
    bar.stop(at + 0.09);

    const mallet = ctx.createBufferSource();
    mallet.buffer = noise;
    const bp = ctx.createBiquadFilter();
    bp.type = "bandpass";
    bp.frequency.setValueAtTime(freq * 2.1, at);
    bp.Q.value = 2.4;
    const mGain = ctx.createGain();
    mGain.gain.setValueAtTime(0.0001, at);
    mGain.gain.linearRampToValueAtTime(gain * 0.16, at + 0.002);
    mGain.gain.exponentialRampToValueAtTime(0.0001, at + 0.016);
    mallet.connect(bp).connect(mGain).connect(filter);
    mallet.start(at);
    mallet.stop(at + 0.024);
  };
  note(523.25, start, 0.26, 0.25);
  note(659.25, start + 0.085, 0.28, 0.27);
  note(783.99, start + 0.175, 0.44, 0.29);
}

function playRhodes(active: SynthGraph, start: number) {
  const { ctx, bus, reverbSend } = active;
  const note = (freq: number, at: number, dur: number, gain: number) => {
    const lp = ctx.createBiquadFilter();
    lp.type = "lowpass";
    lp.frequency.setValueAtTime(1900, at);
    lp.frequency.exponentialRampToValueAtTime(950, at + dur);
    lp.Q.value = 0.6;

    const env = ctx.createGain();
    env.gain.setValueAtTime(0.0001, at);
    env.gain.linearRampToValueAtTime(gain, at + 0.014);
    env.gain.exponentialRampToValueAtTime(gain * 0.45, at + Math.min(0.14, dur * 0.35));
    env.gain.exponentialRampToValueAtTime(0.0001, at + dur);

    lp.connect(env);
    env.connect(bus);
    env.connect(reverbSend);

    const oscA = ctx.createOscillator();
    oscA.type = "sine";
    oscA.frequency.setValueAtTime(freq, at);
    oscA.detune.value = -2.5;

    const oscB = ctx.createOscillator();
    oscB.type = "triangle";
    oscB.frequency.setValueAtTime(freq, at);
    oscB.detune.value = 2.5;
    const mixB = ctx.createGain();
    mixB.gain.value = 0.45;

    const tine = ctx.createOscillator();
    tine.type = "sine";
    tine.frequency.setValueAtTime(freq * 2, at);
    const tineGain = ctx.createGain();
    tineGain.gain.setValueAtTime(0.0001, at);
    tineGain.gain.linearRampToValueAtTime(gain * 0.2, at + 0.006);
    tineGain.gain.exponentialRampToValueAtTime(0.0001, at + 0.09);

    oscA.connect(lp);
    oscB.connect(mixB).connect(lp);
    tine.connect(tineGain).connect(lp);

    oscA.start(at);
    oscB.start(at);
    tine.start(at);
    oscA.stop(at + dur + 0.04);
    oscB.stop(at + dur + 0.04);
    tine.stop(at + 0.12);
  };
  [523.25, 659.25, 783.99, 987.77].forEach((freq, index) => {
    note(freq, start + index * 0.032, 0.68, 0.135);
  });
}

export function playSynthesizedSound(style: Exclude<NotificationSoundStyle, "off" | "system">) {
  const active = ensureGraph();
  if (!active) return;
  if (!isLinux) {
    const playNow = () => {
      const start = active.ctx.currentTime + 0.01;
      if (style === "marimba") playMarimba(active, start);
      else if (style === "rhodes") playRhodes(active, start);
      else playGlass(active, start);
    };
    if (active.ctx.state === "running") {
      playNow();
    } else {
      void active.ctx.resume().then(() => {
        if (active.ctx.state === "running") playNow();
      }).catch(() => {});
    }
    return;
  }
  playToken += 1;
  clearIdleSuspend();
  const playNow = () => {
    const start = active.ctx.currentTime + 0.01;
    if (style === "marimba") playMarimba(active, start);
    else if (style === "rhodes") playRhodes(active, start);
    else playGlass(active, start);
    scheduleIdleSuspend(soundTailMs[style]);
  };
  if (!suspending && active.ctx.state === "running") {
    playNow();
  } else {
    void ensureRunning(active.ctx).then(running => {
      if (running) playNow();
    }).catch(() => {});
  }
}

export type SystemNotificationPermission = NotificationPermission | "unsupported";

// macOS 的 WKWebView 不提供网页通知接口，改经外壳走系统通知中心（UNUserNotificationCenter）；
// Windows（WebView2）与 Linux（WebKitGTK，外壳放行通知权限）用网页通知接口。
const nativeNotifications = isMacWindow && isTauriShell;
const desktopHeaders = { "x-coda-desktop": "1" };

export function systemNotificationSupported(): boolean {
  return nativeNotifications || (typeof window !== "undefined" && typeof Notification !== "undefined");
}

async function nativePermission(request: boolean): Promise<SystemNotificationPermission> {
  try {
    const { data } = await axios.post<{ data?: { permission?: string } }>("/api/desktop/notification/permission", { request }, { headers: desktopHeaders });
    const permission = data?.data?.permission;
    return permission === "granted" || permission === "denied" || permission === "default" ? permission : "unsupported";
  } catch {
    return "unsupported";
  }
}

export async function systemNotificationPermission(): Promise<SystemNotificationPermission> {
  if (nativeNotifications) return nativePermission(false);
  return systemNotificationSupported() ? Notification.permission : "unsupported";
}

let permissionRequest: Promise<SystemNotificationPermission> | undefined;

export async function requestSystemNotificationPermission(): Promise<SystemNotificationPermission> {
  if (!systemNotificationSupported()) return "unsupported";
  if (nativeNotifications) {
    permissionRequest ??= nativePermission(true).finally(() => { permissionRequest = undefined; });
    return permissionRequest;
  }
  if (Notification.permission !== "default") return Notification.permission;
  if (!permissionRequest) {
    permissionRequest = Notification.requestPermission()
      .catch(() => Notification.permission)
      .finally(() => { permissionRequest = undefined; });
  }
  return permissionRequest;
}

function isWindowBackground(): boolean {
  if (typeof document === "undefined") return false;
  return document.hidden || !document.hasFocus();
}

function compactBody(text?: string): string | undefined {
  const cleaned = text?.replace(/\s+/g, " ").trim();
  if (!cleaned) return undefined;
  return cleaned.length > 100 ? `${cleaned.slice(0, 99)}…` : cleaned;
}

function dispatchSystemNotification(title: string, body: string | undefined, silent: boolean) {
  if (!systemNotificationSupported()) return;
  if (nativeNotifications) {
    // 外壳按需申请授权；点按通知由外壳把窗口带到前台。
    void axios.post("/api/desktop/notification/show", { title, body: body ?? null, silent }, { headers: desktopHeaders }).catch(() => {});
    return;
  }
  const emit = () => {
    try {
      const notice = new Notification(title, {
        body,
        silent,
      });
      notice.onclick = () => {
        try { window.focus(); } catch { /* 忽略无法聚焦 */ }
        notice.close();
      };
    } catch {
      // 忽略受限环境下的通知异常。
    }
  };
  if (Notification.permission === "granted") {
    emit();
  } else if (Notification.permission === "default") {
    void requestSystemNotificationPermission().then(result => {
      if (result === "granted") emit();
    });
  }
}

export async function previewNotificationSound(style: NotificationSoundStyle): Promise<"played" | "denied" | "unsupported"> {
  if (style === "off") return "played";
  if (style !== "system") {
    playSynthesizedSound(style);
    return "played";
  }
  if (!systemNotificationSupported()) return "unsupported";
  const perm = await requestSystemNotificationPermission();
  if (perm !== "granted") return "denied";
  dispatchSystemNotification("Coda 提示音试听", "当前使用系统默认通知提示音。", false);
  return "played";
}

export function notifyAttention(notice: AttentionNotice) {
  const { doneMode, approvalEnabled, askEnabled, soundStyle } = notificationSettings.value;
  // 各事件的开关同时决定横幅与提示音：关闭即完全不打扰；「仅在未聚焦时」与授权、提问提醒在窗口位于前台时都不发声。
  const wanted = notice.kind === "done"
    ? (doneMode === "always" || (doneMode === "unfocused" && isWindowBackground()))
    : notice.kind === "approval"
      ? (approvalEnabled && isWindowBackground())
      : (askEnabled && isWindowBackground());
  if (!wanted) return;

  const now = Date.now();
  if (notice.dedupeKey) {
    for (const [key, at] of seenKeys) {
      if (now - at > dedupeWindowMs) seenKeys.delete(key);
    }
    const prev = seenKeys.get(notice.dedupeKey);
    if (prev !== undefined && now - prev <= dedupeWindowMs) return;
    seenKeys.set(notice.dedupeKey, now);
  }
  if (now - lastNotifiedAt < throttleWindowMs) return;
  lastNotifiedAt = now;

  const title = compactBody(notice.title) || defaultTitles[notice.kind];
  const body = compactBody(notice.body);

  // 选用合成音或关闭提示音时系统通知一律传 silent: true，避免与 Coda 提示音叠音冲突；选「系统默认」时声音交给系统通知。
  dispatchSystemNotification(title, body, soundStyle !== "system");
  if (soundStyle !== "off" && soundStyle !== "system") playSynthesizedSound(soundStyle);
}
