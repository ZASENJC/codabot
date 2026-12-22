import { appShortcutFromEvent } from "@coda/contracts/appShortcuts";

// 终端自己处理、不发往远端的组合键；按所印字符认键，与应用快捷键一致。

export const isMac = /Mac/i.test(navigator.platform);

/** 点击链接时要按住的键：macOS 只认 ⌘，Control 加单击是右键；其他系统为 Ctrl。 */
export const withOpenKey = (event: MouseEvent) => event.metaKey || (!isMac && event.ctrlKey);

/** 查找键：macOS 为 ⌘F；其他系统为 Ctrl+Shift+F，Ctrl+F 留给 shell 与 vim。 */
export const isFindKey = (event: KeyboardEvent) => appShortcutFromEvent(event) === (isMac ? "Meta+KeyF" : "Ctrl+Shift+KeyF");

// Windows / Linux 上 Ctrl+V 是粘贴：不交给 xterm（它会发出 0x16），由 WebView 照常触发粘贴事件，文字与图片都走终端的粘贴处理。
// macOS 用 ⌘V 粘贴，Ctrl+V 照常发往远端。Windows / Linux 上要发按键本身用右键菜单「发送 Ctrl+V」。
export const isPasteKey = (event: KeyboardEvent) => !isMac && appShortcutFromEvent(event) === "Ctrl+KeyV";

/**
 * 复制键：macOS 为 ⌘C；其他系统为 Ctrl+Shift+C、Ctrl+Insert，有选中内容时 Ctrl+C 也复制，与 Windows Terminal 一致。
 * 由终端直接写剪贴板：WebView2 里 Ctrl+Shift+C 不会触发浏览器复制，WKWebView 在终端的隐藏输入框里也没有可复制的选区。
 */
export function isCopyKey(event: KeyboardEvent, selected: boolean) {
  const key = event.key.toLowerCase();
  if (isMac) return event.metaKey && !event.ctrlKey && !event.altKey && key === "c";
  if (!event.ctrlKey || event.altKey || event.metaKey) return false;
  if (key === "insert") return !event.shiftKey;
  return key === "c" && (event.shiftKey || selected);
}
