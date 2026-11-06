import { reducedMotion } from "@/pages/home/dockMotion";

const followEase = 0.2;

// 让一个数值每帧缓动到目标：Coda 卡牌栏的 scrollLeft、Work 首页幻灯片的位置共用。
// 自己记录小数位置，避免浏览器把 scrollLeft 取整后停不下来。settle 为视作到达的距离，单位与数值相同。
export function createEasedFollow(options: { read(): number; apply(value: number): void; settle: number }) {
  let target = 0;
  let position = 0;
  let frame = 0;

  function step() {
    position += (target - position) * followEase;
    if (Math.abs(target - position) < options.settle) position = target;
    options.apply(position);
    frame = position !== target ? requestAnimationFrame(step) : 0;
  }

  function stop() {
    cancelAnimationFrame(frame);
    frame = 0;
  }

  return {
    get target() { return target; },
    to(value: number) {
      target = value;
      if (reducedMotion()) {
        stop();
        position = value;
        options.apply(value);
        return;
      }
      if (frame) return;
      position = options.read();
      frame = requestAnimationFrame(step);
    },
    stop,
  };
}
