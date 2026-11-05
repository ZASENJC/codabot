import { reducedMotion } from "@/pages/home/dockMotion";

// 曲线读取全局 token（规范 §9.4），不在 JS 里另写。
const token = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();
const exit = "cubic-bezier(0.4, 0, 0.9, 0.3)";

// 切换动画的起点：触发按钮中心；covered 表示首页分屏已经铺满画面，只让卡牌浮起；undefined 撤销未用上的起点。
type Origin = { x: number; y: number } | "covered";
let pendingOrigin: Origin | undefined;
export function setModeOrigin(origin: Origin | Element | undefined) {
  if (origin instanceof Element) {
    const rect = origin.getBoundingClientRect();
    pendingOrigin = { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
  } else pendingOrigin = origin;
}
function takeOrigin() {
  const origin = pendingOrigin ?? { x: window.innerWidth / 2, y: window.innerHeight / 2 };
  pendingOrigin = undefined;
  return origin;
}

function circle(x: number, y: number, radius: number) {
  return `circle(${radius}px at ${x}px ${y}px)`;
}
function farthest(x: number, y: number) {
  return Math.hypot(Math.max(x, window.innerWidth - x), Math.max(y, window.innerHeight - y));
}

// 头像、卡牌等带 data-rise 的元素依次从下方浮起。
export function riseIn(root: Element, delay = 0) {
  if (reducedMotion()) return;
  root.querySelectorAll<HTMLElement>("[data-rise]").forEach((node, index) => node.animate(
    [{ opacity: 0, transform: "translateY(28px) scale(0.92)" }, { opacity: 1, transform: "none" }],
    { duration: 560, delay: delay + Math.min(index, 12) * 36, easing: token("--uiEaseSpring"), fill: "backwards" },
  ));
}

// 切入 bot 层：从触发点圆形揭开，再让头像与卡牌依次浮起。
export function revealBotLayer(element: Element, done: () => void) {
  const origin = takeOrigin();
  element.getAnimations().forEach(animation => animation.cancel());
  if (reducedMotion()) return done();
  riseIn(element, origin === "covered" ? 80 : 200);
  if (origin === "covered") return done();
  element.animate([{ clipPath: circle(origin.x, origin.y, 0) }, { clipPath: circle(origin.x, origin.y, farthest(origin.x, origin.y)) }], { duration: 560, easing: token("--uiEaseStandard") })
    .finished.then(done, done);
}

// 离开 bot 层：收拢回触发点，露出下层的 harness。
export function concealBotLayer(element: Element, done: () => void) {
  const origin = takeOrigin();
  if (reducedMotion() || origin === "covered") return done();
  const animation = element.animate(
    [{ clipPath: circle(origin.x, origin.y, farthest(origin.x, origin.y)) }, { clipPath: circle(origin.x, origin.y, 0) }],
    { duration: 440, easing: exit, fill: "forwards" },
  );
  animation.finished.then(() => { done(); animation.cancel(); }, done);
}

