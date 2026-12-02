// 时长与缓动统一从根 CSS 变量读取（规范 §9），不在 JS 中硬编码。
function readToken(name: string, fallback = "") {
  if (typeof document === "undefined") return fallback;
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim() || fallback;
}

function readDurationToken(name: string, fallbackMs: number) {
  const raw = readToken(name);
  if (!raw) return fallbackMs;
  const parsed = Number.parseFloat(raw);
  if (!Number.isFinite(parsed) || parsed < 0) return fallbackMs;
  if (raw.endsWith("ms")) return parsed;
  if (raw.endsWith("s")) return parsed * 1000;
  return parsed;
}

function dialogMotion() {
  const slowMs = readDurationToken("--uiDurationSlow", 280);
  const standardEasing = readToken("--uiEaseStandard", "cubic-bezier(0.2, 0, 0, 1)");
  const outExpoEasing = readToken("--uiEaseOutExpo", standardEasing);
  return {
    openDuration: Math.round(slowMs * 2),
    closeDuration: Math.round(slowMs * 1.5),
    openEasing: outExpoEasing,
    closeEasing: standardEasing,
  };
}

export function reducedMotion() {
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

function visibleDialogs() {
  return [...document.querySelectorAll<HTMLElement>(".modalDialogOverlay .modalDialogPanel")].filter(item => item.getClientRects().length);
}

const dialogCleanups = new WeakMap<HTMLElement, () => void>();
const overflowLocks = new WeakMap<HTMLElement, { count: number; top: number; left: number }>();

// 卡片的 transform 会计入外层 .modalDialogOverlay（overflow: auto）的可滚动溢出，clip-path 不会减少溢出；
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
  const overlay = dialog.closest<HTMLElement>(".modalDialogOverlay");
  if (!overlay) return;
  const overlayEl: HTMLElement = overlay;
  const { closeDuration, closeEasing } = dialogMotion();
  dialogCleanups.get(overlayEl)?.();
  if (closeDuration <= 0) return;
  overlayEl.style.setProperty("--modalDialogTransitionDuration", `${closeDuration}ms`);
  let running: Animation[] = [];
  let unlock = () => {};
  const observer = new MutationObserver(() => {
    const leaving = overlayEl.classList.contains("modalDialogFade-leave-active");
    if (leaving && !running.length && !reducedMotion()) {
      const motion = dialogMotion();
      if (motion.closeDuration <= 0) return;
      unlock = lockOverflow(overlayEl);
      const frames = cardFrames(dialog, visibleRect(origin, originRect)).reverse().map(frame => ({ ...frame, offset: 1 - (frame.offset as number) }));
      const overlayBg = getComputedStyle(overlayEl).backgroundColor;
      running = [
        dialog.animate(frames, { duration: motion.closeDuration, easing: motion.closeEasing || closeEasing, fill: "forwards" }),
        overlayEl.animate([{ opacity: 1, backgroundColor: overlayBg, transform: "none" }, { opacity: 1, backgroundColor: "transparent", transform: "none" }], { duration: motion.closeDuration, easing: motion.closeEasing || closeEasing, fill: "forwards" }),
      ];
    } else if (!leaving && running.length) cleanup();
  });
  function cleanup() {
    observer.disconnect();
    running.forEach(animation => animation.cancel());
    running = [];
    unlock();
    overlayEl.style.removeProperty("--modalDialogTransitionDuration");
    if (dialogCleanups.get(overlayEl) === cleanup) dialogCleanups.delete(overlayEl);
  }
  observer.observe(overlayEl, { attributes: true, attributeFilter: ["class"] });
  dialogCleanups.set(overlayEl, cleanup);
}

// 打开对话框前调用：等对话框挂载后从按钮抽出卡片，关闭时自动反向收回。
export function drawDialogFrom(origin: Element | undefined) {
  if (!origin || reducedMotion()) return;
  const motion = dialogMotion();
  if (motion.openDuration <= 0) return;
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
    const overlay = dialog.closest<HTMLElement>(".modalDialogOverlay");
    if (!dialog.getBoundingClientRect().width || !overlay) return;
    const unlock = lockOverflow(overlay);
    dialog.animate(cardFrames(dialog, rect), { duration: motion.openDuration, easing: motion.openEasing }).finished.then(unlock, unlock);
    watchDialogClose(dialog, origin, rect);
  };
  requestAnimationFrame(step);
}
