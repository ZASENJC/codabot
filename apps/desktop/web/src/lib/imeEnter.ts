// 输入法里按回车上屏（例如中文输入法回车直接上屏英文字母）只交给输入法，不再触发任何「回车即执行」：发送消息、确认重命名、提交搜索等。
// ACT: macOS 的 WebKit（Safari 与桌面壳的 WKWebView）先派发 compositionend、再派发确认用的 keydown，此时 isComposing 已是 false，
// 只认 isComposing 的处理会把上屏当成发送；WebKit 给这次按键的 keyCode 是 229。个别输入法不给 229 时，只把同一次按键紧跟
// compositionend 之后、同一输入区且中间没有其他按键或交互的极短窗口内的回车算作上屏，并在非回车按键、按键抬起、重新组字、指针按下
// 或失焦时立即清除，避免空格/数字/标点上屏后紧跟按回车发送被误吞。只在 WebKit 上这样做：安卓软键盘组字时按回车是先结束组字再提交，
// 那一下是真的提交。在窗口捕获阶段最先拦下，各组件不必各自判断；终端、代码编辑器与富文本编辑器自己处理组字，不介入。

import { isLinux } from "@/lib/platform";

const selfManaged = ".xterm, .cm-editor, .monaco-editor, .ProseMirror";
const webkit = /Apple Computer/.test(navigator.vendor);
// 同一次按键先后派发的 compositionend 与 keydown 相隔仅数毫秒；macOS 收紧到一帧内避免滚键误吞，Linux 上 IBus / Fcitx5 跨进程派发延迟更高，放宽至 40ms。
const followWindowMs = isLinux ? 40 : 16;

let compositionEndedAt = -Infinity;
let compositionEndRoot: HTMLElement | null = null;
let swallowEnterKeyup = false;

function editableRoot(target: EventTarget | null): HTMLElement | null {
  const element = target instanceof Text ? target.parentElement : target;
  if (!(element instanceof HTMLElement)) return null;
  if (element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement) {
    return element.closest(selfManaged) ? null : element;
  }
  if (!element.isContentEditable || element.closest(selfManaged)) return null;
  let root: HTMLElement = element;
  while (root.parentElement?.isContentEditable) root = root.parentElement;
  return root;
}

// Windows 上的输入法把这次按键报成 key「Process」，用物理键位 code 认出回车。
function isEnterKey(event: KeyboardEvent): boolean {
  return event.key === "Enter" || event.code === "Enter" || event.code === "NumpadEnter";
}

function clearCompositionEnd() {
  compositionEndedAt = -Infinity;
  compositionEndRoot = null;
}

window.addEventListener("compositionstart", clearCompositionEnd, true);

window.addEventListener("compositionend", event => {
  if (!webkit) return;
  const root = editableRoot(event.target);
  if (!root) {
    clearCompositionEnd();
    return;
  }
  compositionEndedAt = performance.now();
  compositionEndRoot = root;
}, true);

window.addEventListener("pointerdown", clearCompositionEnd, true);

window.addEventListener("blur", event => {
  if (event.target !== window && !editableRoot(event.target)) return;
  clearCompositionEnd();
  swallowEnterKeyup = false;
}, true);

window.addEventListener("keydown", event => {
  const root = editableRoot(event.target);
  if (!root || !isEnterKey(event)) {
    clearCompositionEnd();
    return;
  }
  const composing = event.isComposing || event.keyCode === 229;
  const justCommitted = webkit
    && !event.repeat
    && !event.ctrlKey && !event.metaKey && !event.altKey
    && root === compositionEndRoot
    && performance.now() - compositionEndedAt < followWindowMs;
  clearCompositionEnd();
  if (!composing && !justCommitted) {
    swallowEnterKeyup = false;
    return;
  }
  swallowEnterKeyup = true;
  // 输入法已在 keydown 之前上屏的那种（不带 229）还会走浏览器默认的回车，拦掉以免多出换行或提交表单。
  if (!composing) event.preventDefault();
  event.stopImmediatePropagation();
}, true);

// 配对的 keyup 不带组字标记，一并拦下，免得 @keyup.enter 的处理把上屏当成确认。
window.addEventListener("keyup", event => {
  clearCompositionEnd();
  if (!swallowEnterKeyup || !isEnterKey(event)) return;
  swallowEnterKeyup = false;
  if (editableRoot(event.target)) event.stopImmediatePropagation();
}, true);
