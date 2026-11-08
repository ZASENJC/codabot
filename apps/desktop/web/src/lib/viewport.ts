import { readonly, ref } from "vue";

// 宿主能力与布局分开：安卓、浏览器接力和缩窄的桌面窗口使用同一断点。
const narrowQuery = window.matchMedia("(max-width: 640px)");
const touchQuery = window.matchMedia("(hover: none) and (pointer: coarse)");
// CSS orientation 会在软键盘压缩视口后翻转；横屏缩放必须跟随物理屏幕方向。
const screenOrientation = window.screen.orientation;
const readPortrait = () => screenOrientation?.type ? screenOrientation.type.startsWith("portrait") : window.screen.width <= window.screen.height;
const narrow = ref(narrowQuery.matches);
const touch = ref(touchQuery.matches);
const portrait = ref(readPortrait());
export const narrowScreen = readonly(narrow);
export const touchInput = readonly(touch);
export const portraitScreen = readonly(portrait);
const updateNarrow = () => { narrow.value = narrowQuery.matches; };
const updateTouch = () => { touch.value = touchQuery.matches; };
const updatePortrait = () => { portrait.value = readPortrait(); scheduleViewport(); };
narrowQuery.addEventListener("change", updateNarrow);
touchQuery.addEventListener("change", updateTouch);
screenOrientation?.addEventListener("change", updatePortrait);
window.addEventListener("orientationchange", updatePortrait);

// 一个视口监听服务所有页面与传送到 body 的弹层；键盘弹出时只改 CSS 变量，不逐帧重排 Vue 树。
const viewport = window.visualViewport;
let frame = 0;
let layoutHeight = window.innerHeight;
let layoutWidth = window.innerWidth;
function updateViewport() {
  frame = 0;
  const root = document.documentElement;
  const unscaled = !viewport || Math.abs(viewport.scale - 1) < 0.01;
  const height = unscaled && viewport ? viewport.height : window.innerHeight;
  const heightValue = `${Math.round(height)}px`;
  const topValue = `${unscaled && viewport ? Math.round(viewport.offsetTop) : 0}px`;
  const heightChanged = root.style.getPropertyValue("--appHeight") !== heightValue;
  if (heightChanged) root.style.setProperty("--appHeight", heightValue);
  if (root.style.getPropertyValue("--appTop") !== topValue) root.style.setProperty("--appTop", topValue);
  const editing = document.activeElement?.matches("input, textarea, [contenteditable='true']");
  // adjustResize / resizes-content 会连布局视口一起缩小，保留输入前高度才能识别键盘。
  if (!editing || !unscaled || layoutWidth !== window.innerWidth) {
    layoutHeight = window.innerHeight;
    layoutWidth = window.innerWidth;
  } else layoutHeight = Math.max(layoutHeight, window.innerHeight);
  root.classList.toggle("keyboardOpen", Boolean(touch.value && editing && unscaled && layoutHeight - height > 120));
  if (heightChanged) window.dispatchEvent(new Event("coda:viewport-resize"));
}
function scheduleViewport() {
  if (!frame) frame = requestAnimationFrame(updateViewport);
}
viewport?.addEventListener("resize", scheduleViewport);
viewport?.addEventListener("scroll", scheduleViewport);
window.addEventListener("resize", scheduleViewport);
document.addEventListener("focusin", scheduleViewport);
document.addEventListener("focusout", scheduleViewport);
updateViewport();

let mobileBackHandler: (() => boolean) | undefined;
export function registerMobileBack(handler: () => boolean) {
  mobileBackHandler = handler;
  return () => { if (mobileBackHandler === handler) mobileBackHandler = undefined; };
}

function isVisible(element: Element | null | undefined): element is HTMLElement {
  if (!(element instanceof HTMLElement)) return false;
  const rect = element.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0 || element.getClientRects().length === 0) return false;
  const style = window.getComputedStyle(element);
  return style.display !== "none" && style.visibility !== "hidden" && Number(style.opacity) > 0;
}

export function handleMobileBack(): boolean {
  const modelSheet = document.querySelector<HTMLElement>(".mobileModelSplitOverlay");
  if (isVisible(modelSheet)) {
    modelSheet.click();
    return true;
  }
  const imageViewer = document.querySelector(".el-image-viewer__wrapper");
  if (isVisible(imageViewer)) {
    const closeBtn = imageViewer.querySelector<HTMLElement>(".el-image-viewer__close");
    if (closeBtn) { closeBtn.click(); return true; }
  }
  const messageBoxes = Array.from(document.querySelectorAll(".el-overlay-message-box")).filter(box => {
    const overlay = box.closest(".el-overlay");
    return (!overlay || isVisible(overlay)) && isVisible(box);
  });
  if (messageBoxes.length) {
    const topBox = messageBoxes.at(-1)!;
    const cancelBtn = topBox.querySelector<HTMLElement>(".el-message-box__headerbtn, .el-message-box__btns .el-button:not(.el-button--primary)");
    if (cancelBtn) { cancelBtn.click(); return true; }
  }
  const poppers = Array.from(document.querySelectorAll('.el-popper[aria-hidden="false"]')).filter(isVisible);
  if (poppers.length) {
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", code: "Escape", keyCode: 27, bubbles: true, cancelable: true }));
    document.body.click();
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
    return true;
  }
  const dialogs = Array.from(document.querySelectorAll(".el-overlay-dialog")).filter(dialog => {
    const overlay = dialog.closest(".el-overlay");
    return (!overlay || isVisible(overlay)) && isVisible(dialog);
  });
  if (dialogs.length) {
    const topDialog = dialogs.at(-1)!;
    const closeBtn = topDialog.querySelector<HTMLElement>(".el-dialog__headerbtn");
    if (closeBtn) { closeBtn.click(); return true; }
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", code: "Escape", keyCode: 27, bubbles: true, cancelable: true }));
    return true;
  }
  const providerEditorClose = document.querySelector<HTMLElement>(".providersPanel .editorSection .editorHeader .iconBtn");
  if (isVisible(providerEditorClose)) {
    providerEditorClose.click();
    return true;
  }
  return mobileBackHandler ? mobileBackHandler() : false;
}

(window as Window & { codaHandleBack?: () => boolean }).codaHandleBack = handleMobileBack;
window.addEventListener("coda:mobile-back", () => {
  if (!handleMobileBack()) window.location.href = "coda://exit";
});

if (import.meta.hot) import.meta.hot.dispose(() => {
  cancelAnimationFrame(frame);
  narrowQuery.removeEventListener("change", updateNarrow);
  touchQuery.removeEventListener("change", updateTouch);
  screenOrientation?.removeEventListener("change", updatePortrait);
  window.removeEventListener("orientationchange", updatePortrait);
  viewport?.removeEventListener("resize", scheduleViewport);
  viewport?.removeEventListener("scroll", scheduleViewport);
  window.removeEventListener("resize", scheduleViewport);
  document.removeEventListener("focusin", scheduleViewport);
  document.removeEventListener("focusout", scheduleViewport);
});
