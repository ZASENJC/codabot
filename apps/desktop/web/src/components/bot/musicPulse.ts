import { onBeforeUnmount, ref, watch, type Ref } from "vue";
import type { MusicPulseFrame } from "@coda/contracts/desktop";

const bandCount = 8;
// 节拍余辉每帧衰减到 80%，约 0.3 秒褪完。
const glowDecay = 0.8;

// 定位条音乐律动：wanted 为真时连接本机律动流，把 8 段频带写成目标元素上的 --pulse0…7 与节拍余辉 --pulseGlow。
// 逐帧数值直接写样式变量，不经 Vue 响应式重渲染；只有开始与停止播放时改 playing。
// 接口拒绝（当前系统不支持）后本次挂载不再重连；断线时由 EventSource 自行重连。
export function useMusicPulse(target: Ref<HTMLElement | undefined>, wanted: () => boolean) {
  const playing = ref(false);
  let source: EventSource | undefined;
  let refused = false;
  let glow = 0;

  function clear() {
    playing.value = false;
    glow = 0;
    const element = target.value;
    if (!element) return;
    for (let index = 0; index < bandCount; index++) element.style.removeProperty(`--pulse${index}`);
    element.style.removeProperty("--pulseGlow");
  }

  function paint(frame: MusicPulseFrame) {
    const element = target.value;
    if (!element) return;
    frame.bands.slice(0, bandCount).forEach((value, index) => element.style.setProperty(`--pulse${index}`, String(Math.min(1, Math.max(0, value)))));
    glow = frame.beat ? 1 : glow * glowDecay;
    element.style.setProperty("--pulseGlow", glow.toFixed(2));
  }

  function close() {
    source?.close();
    source = undefined;
    clear();
  }

  function open() {
    if (source || refused) return;
    const events = new EventSource("/api/desktop/musicPulse");
    source = events;
    events.onmessage = event => {
      let frame: MusicPulseFrame;
      try { frame = JSON.parse(event.data); }
      catch { return; }
      if (!Array.isArray(frame?.bands)) return;
      if (!frame.playing) return clear();
      playing.value = true;
      paint(frame);
    };
    events.onerror = () => {
      if (events.readyState !== EventSource.CLOSED) return;
      refused = true;
      close();
    };
  }

  watch(wanted, value => value ? open() : close(), { immediate: true });
  onBeforeUnmount(close);
  return { playing };
}
