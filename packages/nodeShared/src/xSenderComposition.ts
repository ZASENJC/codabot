import type xSender from "x-sender";
import type { Grid, Write } from "x-sender";

// ACT: x-sender 1.4.6 只在按键路径处理选区和空文字节点的占位符 ﻿，输入法组字交给浏览器原生改写 DOM：
// 选区跨节点时原生替换会删掉库依赖的结构（input 回调读取 $el.children[0] 报错，DOM 与模型错位、上屏丢字）；
// 光标停在占位符之前时，WebKit 把组字光标画到最后一个字中间。组字开始前按库的删除逻辑清掉选区，
// 再把光标移到占位符之后。只适配 Write 与行内标签（行内 Input 标签目前无人使用），库修复后可移除。
type RangeTarget = { anchorInstance: Write; anchorOffset: number; focusInstance: Write; focusOffset: number };
type EditorRuntime = xSender["chatEditor"] & {
  $el: HTMLElement;
  isComposition: boolean;
  IME_MODEL: boolean;
  reset(options: unknown): Promise<void>;
  deleteRangeNode(target: RangeTarget): void;
};
type RangeOwner = { deleteRangeNode(target: RangeTarget): void };

const voidKey = "﻿";

// 把选区端点换成文字节点内的位置；端点落在行内标签或行首尾时改用相邻的文字节点，库保证标签两侧都有文字节点。
function writePoint(editor: EditorRuntime, container: Node, offset: number, atStart: boolean) {
  let grid: Grid | undefined;
  let index: number;
  let textOffset: number | undefined;
  if (container === editor.$el) {
    grid = editor.NODES[atStart ? offset : offset - 1];
    index = atStart ? 0 : (grid?.children.length ?? 0) - 1;
  } else {
    grid = editor.NODES.find(item => item.$el.contains(container));
    if (!grid) return;
    if (container === grid.$el) index = atStart ? offset : offset - 1;
    else {
      index = grid.children.findIndex(child => child.$el.contains(container));
      const child = grid.children[index];
      if (child?.type === "Write") {
        const range = document.createRange();
        range.setStart(child.$el, 0);
        range.setEnd(container, offset);
        textOffset = range.toString().replaceAll(voidKey, "").length;
      }
    }
  }
  let write = grid?.children[index];
  if (write?.type !== "Write") {
    write = grid?.children[atStart ? index - 1 : index + 1];
    if (write?.type === "Write") textOffset = atStart ? write.text.length : 0;
  }
  if (write?.type !== "Write") return;
  return { write, offset: textOffset ?? (atStart ? 0 : write.text.length) };
}

function prepareComposition(instance: xSender) {
  const editor = instance.chatEditor as EditorRuntime;
  const selection = instance.getSelection();
  if (!selection.rangeCount) return;
  const range = selection.getRangeAt(0);
  if (!editor.$el.contains(range.startContainer) || !editor.$el.contains(range.endContainer)) return;
  if (!range.collapsed) {
    const start = writePoint(editor, range.startContainer, range.startOffset, true);
    const end = writePoint(editor, range.endContainer, range.endOffset, false);
    if (!start || !end) return;
    const target = { anchorInstance: start.write, anchorOffset: start.offset, focusInstance: end.write, focusOffset: end.offset };
    const owner = start.write === end.write ? start.write : start.write.context === end.write.context ? start.write.context : editor;
    (owner as unknown as RangeOwner).deleteRangeNode(target);
  }
  const node = selection.focusNode;
  if (selection.isCollapsed && selection.focusOffset === 0 && node?.nodeType === Node.TEXT_NODE && node.textContent === voidKey) {
    selection.collapse(node, 1);
  }
}

function syncPlaceholder(instance: xSender, chatEditor: EditorRuntime) {
  const element = instance.chatElement.placeholder;
  if (!element) return;
  const visible = !chatEditor.isComposition && instance.isEmpty(false);
  element.classList.toggle("chat-view-show", visible);
  element.classList.toggle("chat-view-hidden", !visible);
  element.style.display = visible ? "block" : "none";
}

/**
 * 为 x-sender 编辑器挂上输入法组字修正，返回卸载函数：
 * 1. 桌面端组字开始前清掉跨节点选区并把光标移到空节点占位符后；
 * 2. ACT: x-sender 1.4.6 在 keydown 中用 `keyCode === 229` 置 `isComposition = true`，且 `compositionend` 与 `reset()`
 *    不恢复该标志与占位提示，导致 Android WebView 软键盘输入或清空后 `isComposition` 常驻为真、占位提示永久消失且回车无法换行；
 *    在非组字 input/keyup、组字结束、失焦及 reset 前复位并同步占位提示，库修复后可移除。
 */
export function guardXSenderComposition(instance: xSender) {
  const editor = instance.chatElement.richText;
  const chatEditor = instance.chatEditor as EditorRuntime;
  const isPc = instance.deviceInfo.isPc;
  const prepare = () => prepareComposition(instance);
  const onBeforeInputSync = (event: Event) => {
    if (event instanceof InputEvent && !event.isComposing) chatEditor.isComposition = false;
  };
  const onKeyUp = (event: KeyboardEvent) => {
    if (!event.isComposing && chatEditor.isComposition) {
      chatEditor.isComposition = false;
      syncPlaceholder(instance, chatEditor);
    }
  };
  const onCompositionSettled = () => {
    chatEditor.isComposition = false;
    syncPlaceholder(instance, chatEditor);
  };
  const originalReset = chatEditor.reset;
  chatEditor.reset = async function (options: unknown) {
    chatEditor.isComposition = false;
    chatEditor.IME_MODEL = false;
    return await originalReset.call(this, options);
  };
  if (isPc) editor.addEventListener("compositionstart", prepare, true);
  editor.addEventListener("input", onBeforeInputSync, true);
  editor.addEventListener("keyup", onKeyUp);
  editor.addEventListener("compositionend", onCompositionSettled);
  editor.addEventListener("blur", onCompositionSettled);
  return () => {
    chatEditor.reset = originalReset;
    if (isPc) editor.removeEventListener("compositionstart", prepare, true);
    editor.removeEventListener("input", onBeforeInputSync, true);
    editor.removeEventListener("keyup", onKeyUp);
    editor.removeEventListener("compositionend", onCompositionSettled);
    editor.removeEventListener("blur", onCompositionSettled);
  };
}
