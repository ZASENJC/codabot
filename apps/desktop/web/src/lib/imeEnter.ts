// 输入法里按回车上屏（例如中文输入法回车直接上屏英文字母）只交给输入法，不再触发任何「回车即执行」：发送消息、确认重命名、提交搜索等。
// ACT: macOS 的 WebKit（Safari 与桌面壳的 WKWebView）先派发 compositionend、再派发确认用的 keydown，此时 isComposing 已是 false，
// 只认 isComposing 的处理会把上屏当成发送；WebKit 给这次按键的 keyCode 是 229。个别输入法不给 229 时，把 compositionend 之后紧跟的
// 第一下回车也算作上屏，只在 WebKit 上这样做：安卓软键盘组字时按回车是先结束组字再提交，那一下是真的提交。
// 在窗口捕获阶段最先拦下，各组件不必各自判断；终端、代码编辑器与富文本编辑器自己处理组字，不介入。

const selfManaged = ".xterm, .cm-editor, .monaco-editor, .ProseMirror";
const webkit = /Apple Computer/.test(navigator.vendor);
// 组字确认与随后的 keydown 由同一次按键先后派发，相隔远小于人连按两个键的间隔。
const followWindowMs = 100;

let compositionEndedAt = -Infinity;
let swallowEnterKeyup = false;

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (!(target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement || target.isContentEditable)) return false;
  return !target.closest(selfManaged);
}

// Windows 上的输入法把这次按键报成 key「Process」，用物理键位 code 认出回车。
function isEnterKey(event: KeyboardEvent): boolean {
  return event.key === "Enter" || event.code === "Enter" || event.code === "NumpadEnter";
}

window.addEventListener("compositionend", () => {
  compositionEndedAt = performance.now();
}, true);

window.addEventListener("keydown", event => {
  if (!isEnterKey(event) || !isEditableTarget(event.target)) return;
  const composing = event.isComposing || event.keyCode === 229;
  const justCommitted = webkit && performance.now() - compositionEndedAt < followWindowMs;
  if (!composing && !justCommitted) {
    swallowEnterKeyup = false;
    return;
  }
  compositionEndedAt = -Infinity;
  swallowEnterKeyup = true;
  // 输入法已在 keydown 之前上屏的那种（不带 229）还会走浏览器默认的回车，拦掉以免多出换行或提交表单。
  if (!composing) event.preventDefault();
  event.stopImmediatePropagation();
}, true);

// 配对的 keyup 不带组字标记，一并拦下，免得 @keyup.enter 的处理把上屏当成确认。
window.addEventListener("keyup", event => {
  if (!swallowEnterKeyup || !isEnterKey(event)) return;
  swallowEnterKeyup = false;
  if (isEditableTarget(event.target)) event.stopImmediatePropagation();
}, true);
