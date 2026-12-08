import { readonly, ref } from "vue";
import { isMobile } from "./platform";

// 宿主能力与布局分开：安卓、浏览器接力和缩窄的桌面窗口使用同一断点。
const narrowQuery = window.matchMedia("(max-width: 640px)");
const touchQuery = window.matchMedia("(hover: none) and (pointer: coarse)");
// CSS orientation 会在软键盘压缩视口后翻转；横屏缩放必须跟随物理屏幕方向。
const screenOrientation = window.screen.orientation;
const readPortrait = () => screenOrientation?.type ? screenOrientation.type.startsWith("portrait") : window.screen.width <= window.screen.height;
const narrow = ref(narrowQuery.matches);
const touch = ref(touchQuery.matches);
const portrait = ref(readPortrait());
const keyboard = ref(false);
export const narrowScreen = readonly(narrow);
export const touchInput = readonly(touch);
export const portraitScreen = readonly(portrait);
export const keyboardOpen = readonly(keyboard);
const updateNarrow = () => { narrow.value = narrowQuery.matches; };
const updateTouch = () => { touch.value = touchQuery.matches; };
const updatePortrait = () => { portrait.value = readPortrait(); scheduleViewport(); };
narrowQuery.addEventListener("change", updateNarrow);
touchQuery.addEventListener("change", updateTouch);
screenOrientation?.addEventListener("change", updatePortrait);
window.addEventListener("orientationchange", updatePortrait);

const nonTextInputs = new Set(["button", "checkbox", "color", "file", "hidden", "image", "radio", "range", "reset", "submit"]);
function isTextInput(element: Element | null): boolean {
  if (element instanceof HTMLTextAreaElement) return !element.disabled && !element.readOnly;
  if (element instanceof HTMLInputElement) return !element.disabled && !element.readOnly && !nonTextInputs.has(element.type);
  return element instanceof HTMLElement && element.isContentEditable;
}

// 一个视口监听服务所有页面与传送到 body 的弹层；桌面常规缩放由 CSS 100dvh 同步跟手，只在移动端或视口偏离布局视口时写入像素变量，避免逐帧修改 :root 触发整页样式失效。
const viewport = window.visualViewport;
let frame = 0;
let settleTimer: ReturnType<typeof setTimeout> | undefined;
let layoutHeight = window.innerHeight;
let layoutWidth = window.innerWidth;
let lastReportedHeight = -1;
let lastReportedTop = -1;
let lastReportedWidth = -1;
let customHeightActive = false;
let customTopActive = false;
let lastEditAt = 0;
function updateViewport() {
  frame = 0;
  const root = document.documentElement;
  const unscaled = !viewport || Math.abs(viewport.scale - 1) < 0.01;
  const rawHeight = unscaled && viewport ? viewport.height : window.innerHeight;
  const rawTop = unscaled && viewport ? viewport.offsetTop : 0;
  const rawWidth = unscaled && viewport ? viewport.width : window.innerWidth;
  const height = Math.round(rawHeight);
  const top = Math.round(rawTop);
  const width = Math.round(rawWidth);
  const editing = isTextInput(document.activeElement);
  const mobileInput = touch.value || isMobile;
  const needsCustomHeight = mobileInput || !unscaled || Math.abs(rawHeight - window.innerHeight) > 1;
  const needsCustomTop = top !== 0;
  if (needsCustomHeight) {
    const heightValue = `${height}px`;
    if (!customHeightActive || root.style.getPropertyValue("--appHeight") !== heightValue) {
      root.style.setProperty("--appHeight", heightValue);
    }
    customHeightActive = true;
  } else if (customHeightActive) {
    root.style.removeProperty("--appHeight");
    customHeightActive = false;
  }
  if (needsCustomTop) {
    const topValue = `${top}px`;
    if (!customTopActive || root.style.getPropertyValue("--appTop") !== topValue) {
      root.style.setProperty("--appTop", topValue);
    }
    customTopActive = true;
  } else if (customTopActive) {
    root.style.removeProperty("--appTop");
    customTopActive = false;
  }
  const changed = height !== lastReportedHeight || top !== lastReportedTop || width !== lastReportedWidth;
  lastReportedHeight = height;
  lastReportedTop = top;
  lastReportedWidth = width;
  if (editing) lastEditAt = performance.now();
  // adjustResize / resizes-content 会连布局视口一起缩小，保留输入前高度才能识别键盘；失焦瞬间键盘仍在收起途中，等收起后再接受更矮的分屏高度。
  if (!unscaled || layoutWidth !== window.innerWidth || !mobileInput) {
    layoutHeight = Math.max(window.innerHeight, unscaled ? rawHeight : 0);
    layoutWidth = window.innerWidth;
  } else if (window.innerHeight >= layoutHeight || (!editing && performance.now() - lastEditAt > 360)) {
    layoutHeight = window.innerHeight;
  } else if (!editing) {
    clearTimeout(settleTimer);
    settleTimer = setTimeout(scheduleViewport, 380);
  }
  const nextKeyboard = Boolean(mobileInput && editing && unscaled && layoutHeight - rawHeight > 120);
  if (keyboard.value !== nextKeyboard) keyboard.value = nextKeyboard;
  root.classList.toggle("keyboardOpen", nextKeyboard);
  if (changed) window.dispatchEvent(new Event("coda:viewport-resize"));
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
  const imageDialog = document.querySelector<HTMLDialogElement>("dialog.chatImagePreview[open]");
  if (imageDialog) {
    imageDialog.querySelector<HTMLButtonElement>(".chatImageClose")?.click();
    return true;
  }
  const modelSheet = document.querySelector<HTMLElement>(".mobileModelSplitOverlay");
  if (isVisible(modelSheet)) {
    modelSheet.click();
    return true;
  }
  const imageLightbox = document.querySelector<HTMLElement>(".imageLightbox");
  if (isVisible(imageLightbox)) {
    const closeBtn = imageLightbox.querySelector<HTMLElement>(".lightboxClose");
    if (closeBtn) { closeBtn.click(); return true; }
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", code: "Escape", keyCode: 27, bubbles: true, cancelable: true }));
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
  const floatingPoppers = Array.from(document.querySelectorAll(".popoverSurface, .dropdownMenuSurface, .selectPopper, .popConfirmSurface")).filter(isVisible);
  const elPoppers = Array.from(document.querySelectorAll('.el-popper[aria-hidden="false"]')).filter(isVisible);
  if (floatingPoppers.length || elPoppers.length) {
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", code: "Escape", keyCode: 27, bubbles: true, cancelable: true }));
    if (elPoppers.length) document.body.click();
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
    return true;
  }
  const dialogs = Array.from(
    document.querySelectorAll<HTMLElement>(".modalDialogOverlay, .markdownModalOverlay, [data-stream-markdown='alert-backdrop']"),
  ).filter(isVisible);
  if (dialogs.length) {
    const resolveZIndex = (element: HTMLElement) => {
      const value = Number.parseInt(window.getComputedStyle(element).zIndex, 10);
      return Number.isNaN(value) ? 0 : value;
    };
    const topDialog = dialogs.reduce((best, item) => (resolveZIndex(item) >= resolveZIndex(best) ? item : best));
    if (topDialog.classList.contains("markdownModalOverlay") || topDialog.dataset.streamMarkdown === "alert-backdrop") {
      topDialog.click();
      return true;
    }
    const closeBtn = topDialog.querySelector<HTMLElement>(".modalDialogClose");
    if (closeBtn) { closeBtn.click(); return true; }
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", code: "Escape", keyCode: 27, bubbles: true, cancelable: true }));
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
  clearTimeout(settleTimer);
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
