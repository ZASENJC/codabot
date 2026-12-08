import { ref } from "vue";

/**
 * 远程终端字号：全局一份，所有终端视图共用，记在本机 localStorage（设计 harnessTermViewDesign §7）。
 * 终端聚焦时 Ctrl / ⌘ + `=` / `-` / `0` 调整，远程面板「⋯」菜单里也有。
 */
const storageKey = "coda.harness.terminalFontSize";
export const terminalFontMin = 11;
export const terminalFontMax = 24;
export const terminalFontDefault = 13;

function clamp(value: number) {
  return Math.min(terminalFontMax, Math.max(terminalFontMin, Math.round(value)));
}

function load() {
  const stored = Number(globalThis.localStorage?.getItem(storageKey));
  return Number.isFinite(stored) && stored > 0 ? clamp(stored) : terminalFontDefault;
}

export const terminalFontSize = ref(load());

export function setTerminalFontSize(value: number) {
  const next = clamp(value);
  if (next === terminalFontSize.value) return;
  terminalFontSize.value = next;
  try {
    if (next === terminalFontDefault) globalThis.localStorage?.removeItem(storageKey);
    else globalThis.localStorage?.setItem(storageKey, String(next));
  } catch {
    // 存储不可用时只在本次运行内生效。
  }
}

export const zoomTerminalFont = (step: number) => setTerminalFontSize(terminalFontSize.value + step);
export const resetTerminalFont = () => setTerminalFontSize(terminalFontDefault);

/**
 * 字号快捷键：Ctrl / ⌘ + `=`（或 `+`）放大、`-` 缩小、`0` 复位；不带 Shift 以外的其他修饰键。
 * 命中时返回要做的调整，调用方吞掉按键（不送到远端）。
 */
export function fontKeyStep(event: KeyboardEvent): "in" | "out" | "reset" | undefined {
  const mod = /Mac/i.test(navigator.platform) ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
  if (!mod || event.altKey) return undefined;
  if (event.key === "=" || event.key === "+" || event.code === "NumpadAdd") return "in";
  if ((event.key === "-" || event.code === "NumpadSubtract") && !event.shiftKey) return "out";
  if ((event.key === "0" || event.code === "Numpad0") && !event.shiftKey) return "reset";
  return undefined;
}

/**
 * 终端字体栈：拉丁等宽字体之后接中文等宽 / 系统中文字体，保证中英 2:1 对齐（更纱黑体等宽版优先，未安装时用系统字体）。
 */
export function terminalFontFamily(base: string) {
  const cjk = ['"Sarasa Mono SC"', '"Sarasa Term SC"', '"Noto Sans Mono CJK SC"', '"PingFang SC"', '"Microsoft YaHei UI"', '"Microsoft YaHei"', '"Noto Sans CJK SC"'];
  const list = (base || "monospace").split(",").map(item => item.trim()).filter(Boolean);
  const generic = list.filter(item => item === "monospace");
  const named = list.filter(item => item !== "monospace");
  return [...named, ...cjk.filter(item => !named.includes(item)), ...(generic.length ? generic : ["monospace"])].join(", ");
}
