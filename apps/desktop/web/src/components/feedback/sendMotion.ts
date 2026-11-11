import { reducedMotion } from "@/pages/home/dockMotion";

// 反馈弹窗提交时的动效：弹窗缩成一张卡片、显出卡面并微微抬起（fold），发送成功后加速向下滑出视口（slideOut），失败则弹回原样（unfold）。
// 只动 transform 与 opacity；遮罩只淡掉底色。时长与曲线读取设计 token，减弱动效时返回 null，由调用方直接收起。

const cardScale = 0.5;
const lift = -12;

function token(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

function duration(name: string): number {
  const value = token(name);
  return value.endsWith("ms") ? parseFloat(value) : (parseFloat(value) || 0) * 1000;
}

function pose(y: number, rotate: number, scale: number): string {
  return `translateY(${y}px) rotate(${rotate}deg) scale(${scale})`;
}

export function foldIntoCard(dialog: HTMLElement | null | undefined, face: HTMLElement | null | undefined) {
  const overlay = dialog?.closest<HTMLElement>(".el-overlay");
  const wrapper = dialog?.closest<HTMLElement>(".el-overlay-dialog");
  if (!dialog || !face || !overlay || !wrapper || reducedMotion() || !duration("--uiDurationSlow")) return null;
  const slow = duration("--uiDurationSlow");
  const base = duration("--uiDurationBase");
  const expo = token("--uiEaseOutExpo");
  const running: Animation[] = [];
  const play = (element: HTMLElement, frames: Keyframe[], options: KeyframeAnimationOptions) => {
    const animation = element.animate(frames, { fill: "forwards", ...options });
    running.push(animation);
    return animation.finished;
  };
  // 卡片位移会撑出外层滚动容器的溢出，动效期间不让它出现滚动条。
  const overflow = wrapper.style.overflow;
  wrapper.style.overflow = "hidden";
  const restore = () => {
    running.splice(0).forEach(animation => animation.cancel());
    wrapper.style.overflow = overflow;
  };

  const folded = Promise.all([
    play(dialog, [{ transform: pose(0, 0, 1) }, { transform: pose(lift, 0, cardScale) }], { duration: slow, easing: expo }),
    play(face, [{ opacity: 0 }, { opacity: 1 }], { duration: base, easing: expo }),
  ]).then(() => {});

  return {
    folded,
    async slideOut() {
      const distance = window.innerHeight - dialog.getBoundingClientRect().top + 48;
      const exit = { duration: slow, easing: token("--uiEaseExit") };
      await Promise.all([
        play(dialog, [{ transform: pose(lift, 0, cardScale) }, { transform: pose(lift + distance, -6, cardScale) }], exit),
        play(overlay, [{ backgroundColor: getComputedStyle(overlay).backgroundColor }, { backgroundColor: "transparent" }], exit),
      ]);
    },
    async unfold() {
      await Promise.all([
        play(dialog, [{ transform: pose(lift, 0, cardScale) }, { transform: pose(0, 0, 1) }], { duration: duration("--uiDurationSpring"), easing: token("--uiEaseSpring") }),
        play(face, [{ opacity: 1 }, { opacity: 0 }], { duration: base, easing: expo }),
      ]);
      restore();
    },
    restore,
  };
}
