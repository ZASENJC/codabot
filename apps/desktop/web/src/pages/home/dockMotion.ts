const easing = "cubic-bezier(0.2, 0, 0, 1)";

export function reducedMotion() {
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

function visibleDialogs() {
  return [...document.querySelectorAll<HTMLElement>(".el-overlay-dialog .el-dialog, .modalDialogOverlay .modalDialogPanel")].filter(item => item.getClientRects().length);
}

// 从入口按钮以圆形扩展为全屏遮罩，新页面就绪后淡出；导航失败也会移除遮罩。
export async function expandIntoPage(origin: Element | undefined, navigate: () => Promise<unknown>) {
  if (!origin || reducedMotion()) return navigate();
  const rect = origin.getBoundingClientRect();
  const x = rect.left + rect.width / 2;
  const y = rect.top + rect.height / 2;
  const radius = Math.hypot(Math.max(x, window.innerWidth - x), Math.max(y, window.innerHeight - y));
  const cover = document.createElement("div");
  cover.setAttribute("aria-hidden", "true");
  Object.assign(cover.style, { position: "fixed", inset: "0", zIndex: "3000", background: "var(--uiBgCanvas)", pointerEvents: "none" });
  document.body.append(cover);
  try {
    await cover.animate([
      { clipPath: `circle(${rect.width / 2}px at ${x}px ${y}px)` },
      { clipPath: `circle(${radius}px at ${x}px ${y}px)` },
    ], { duration: 420, easing, fill: "forwards" }).finished;
    await navigate();
    await cover.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 200, easing, fill: "forwards" }).finished;
  } finally {
    cover.remove();
  }
}

const openDuration = 720;
const closeDuration = 520;
const dialogCleanups = new WeakMap<HTMLElement, () => void>();
const overflowLocks = new WeakMap<HTMLElement, { count: number; top: number; left: number }>();

// 卡片的 transform 会计入外层 .el-overlay-dialog（overflow: auto）的可滚动溢出，clip-path 不会减少溢出；
// 动画期间临时出现的滚动条会在底部闪出灰条并挤动对话框。开、收动画期间禁止该容器产生滚动，结束后恢复。
function lockOverflow(element: HTMLElement) {
  const lock = overflowLocks.get(element) ?? { count: 0, top: element.scrollTop, left: element.scrollLeft };
  if (!lock.count) {
    element.style.overflow = "hidden";
    element.style.overflow = "clip";
  }
  lock.count++;
  overflowLocks.set(element, lock);
  let released = false;
  return () => {
    if (released) return;
    released = true;
    if (--lock.count) return;
    overflowLocks.delete(element);
    element.style.removeProperty("overflow");
    element.scrollTop = lock.top;
    element.scrollLeft = lock.left;
  };
}

// 卡片关键帧：起点是按钮大小的圆形（以 clip-path 裁出，避免整张对话框被压成白条），途经抬起、展开、回落。
function cardFrames(dialog: HTMLElement, origin: DOMRect): Keyframe[] {
  const target = dialog.getBoundingClientRect();
  const radius = getComputedStyle(dialog).borderRadius || "0px";
  const startScale = 0.55;
  const dx = origin.left + origin.width / 2 - (target.left + target.width / 2);
  const dy = origin.top + origin.height / 2 - (target.top + target.height / 2);
  const circle = Math.min(origin.width, origin.height) / 2 / startScale;
  const seed = `inset(${Math.max(0, target.height / 2 - circle)}px ${Math.max(0, target.width / 2 - circle)}px round ${circle}px)`;
  return [
    { offset: 0, opacity: 0, transform: `translate(${dx}px, ${dy}px) scale(${startScale})`, clipPath: seed },
    { offset: 0.16, opacity: 1, transform: `translate(${dx * 0.9}px, ${dy * 0.9 - 12}px) scale(${startScale + 0.05})`, clipPath: seed },
    { offset: 0.55, transform: `translate(${dx * 0.22}px, ${dy * 0.22}px) scale(0.94)`, clipPath: `inset(${target.height * 0.16}px ${target.width * 0.05}px round ${radius})` },
    { offset: 0.82, transform: "translate(0px, -6px) scale(1.01)", clipPath: `inset(0px 0px 0px 0px round ${radius})` },
    { offset: 1, opacity: 1, transform: "none", clipPath: `inset(0px 0px 0px 0px round ${radius})` },
  ];
}

function visibleRect(element: Element | undefined, fallback: DOMRect) {
  const rect = element?.isConnected ? element.getBoundingClientRect() : undefined;
  return rect && rect.width && rect.height ? rect : fallback;
}

// 对话框离开时反向收回到入口按钮；只淡出遮罩底色，卡片保持可见直到收回。隐藏后清理动画与临时样式。
function watchDialogClose(dialog: HTMLElement, origin: Element, originRect: DOMRect) {
  const overlay = dialog.closest<HTMLElement>(".el-overlay, .modalDialogOverlay");
  const wrapper = dialog.closest<HTMLElement>(".el-overlay-dialog, .modalDialogOverlay");
  if (!overlay || !wrapper) return;
  dialogCleanups.get(overlay)?.();
  overlay.style.setProperty("--el-transition-duration", `${closeDuration}ms`);
  overlay.style.setProperty("--modalDialogTransitionDuration", `${closeDuration}ms`);
  let running: Animation[] = [];
  let unlock = () => {};
  const observer = new MutationObserver(() => {
    const leaving = overlay.classList.contains("dialog-fade-leave-active") || overlay.classList.contains("modalDialogFade-leave-active");
    if (leaving && !running.length && !reducedMotion()) {
      unlock = lockOverflow(wrapper);
      const frames = cardFrames(dialog, visibleRect(origin, originRect)).reverse().map(frame => ({ ...frame, offset: 1 - (frame.offset as number) }));
      const overlayBg = getComputedStyle(overlay).backgroundColor;
      running = [
        dialog.animate(frames, { duration: closeDuration, easing, fill: "forwards" }),
        overlay === wrapper
          ? overlay.animate([{ opacity: 1, backgroundColor: overlayBg, transform: "none" }, { opacity: 1, backgroundColor: "transparent", transform: "none" }], { duration: closeDuration, easing, fill: "forwards" })
          : overlay.animate([{ opacity: 1, backgroundColor: overlayBg }, { opacity: 1, backgroundColor: "transparent" }], { duration: closeDuration, easing, fill: "forwards" }),
        ...(overlay === wrapper ? [] : [wrapper.animate([{ opacity: 1, transform: "none" }, { opacity: 1, transform: "none" }], { duration: closeDuration, fill: "forwards" })]),
      ];
    } else if (!leaving && running.length) cleanup();
  });
  function cleanup() {
    observer.disconnect();
    running.forEach(animation => animation.cancel());
    running = [];
    unlock();
    overlay!.style.removeProperty("--el-transition-duration");
    overlay!.style.removeProperty("--modalDialogTransitionDuration");
    if (dialogCleanups.get(overlay!) === cleanup) dialogCleanups.delete(overlay!);
  }
  observer.observe(overlay, { attributes: true, attributeFilter: ["class"] });
  dialogCleanups.set(overlay, cleanup);
}

// 打开对话框前调用：等对话框挂载后从按钮抽出卡片，关闭时自动反向收回。
export function drawDialogFrom(origin: Element | undefined) {
  if (!origin || reducedMotion()) return;
  const before = new Set(visibleDialogs());
  const rect = origin.getBoundingClientRect();
  let frames = 0;
  // ACT: 异步加载的对话框最多等待约 30 帧，超时则直接显示，不补动画。
  const step = () => {
    const dialog = visibleDialogs().find(item => !before.has(item));
    if (!dialog) {
      if (++frames < 30) requestAnimationFrame(step);
      return;
    }
    const wrapper = dialog.closest<HTMLElement>(".el-overlay-dialog, .modalDialogOverlay");
    if (!dialog.getBoundingClientRect().width || !wrapper) return;
    const unlock = lockOverflow(wrapper);
    dialog.animate(cardFrames(dialog, rect), { duration: openDuration, easing }).finished.then(unlock, unlock);
    watchDialogClose(dialog, origin, rect);
  };
  requestAnimationFrame(step);
}
