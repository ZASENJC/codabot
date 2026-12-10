import xSender, { type AnyTagProps, type Grid, type Options, type Write } from "x-sender";

// ACT: x-sender 1.4.6 存在两类底层缺陷，统一在此适配，库修复后可移除：
// 1. 组字路径：只在按键路径处理选区和空文字节点的占位符 ﻿，输入法组字交给浏览器原生改写 DOM；
//    且 keydown 用 keyCode === 229 置 isComposition = true 后在 compositionend / reset 不复位，导致移动端占位提示与回车失效。
// 2. 快捷键与撤销栈：
//    - 实例化时向 window 注册全局 keydown 并对所有 text-undo / text-redo 调用 preventDefault + stopPropagation，
//      直接阻断全应用其他 textarea / input 的 ⌘Z / ⇧⌘Z / Ctrl+Z / Ctrl+Y；
//    - isKeyType 未校验修饰键，导致 ⇧⌘Z 走撤销、⌘←/→ 与 ⌥←/→ 失效、⌘⌫/⌥⌫ 只删单字、Ctrl+A 在 macOS 变全选、Ctrl+Tab 被拦截；
//    - 内置撤销栈 200ms 防抖且不清空 redoHistory、renderHistory 无越界保护与 finally 复位 historyLoading。
type RangeTarget = { anchorInstance: Write; anchorOffset: number; focusInstance: Write; focusOffset: number };
type EditorRuntime = xSender["chatEditor"] & {
  $el: HTMLElement;
  isComposition: boolean;
  IME_MODEL: boolean;
  historyLoading?: boolean;
  markCursorWrite?: { instance?: Write; offset?: number };
  reset(options: unknown): Promise<void>;
  deleteRangeNode(target: RangeTarget): void;
  focusLast(): void;
  cursorView(): void;
};
type RangeOwner = { deleteRangeNode(target: RangeTarget): void };
type ModifiableSelection = Selection & {
  modify?(alter: "move" | "extend", direction: "forward" | "backward", granularity: "character" | "word" | "lineboundary" | "line"): void;
};
type CursorPos = { gridIndex: number; childIndex: number; offset: number };
type HistoryEntry = { nodes: AnyTagProps[][]; key: string; cursor: CursorPos };

export interface XSenderGuardOptions {
  /** 返回 true 表示该按键已命中当前宿主应用快捷键（如主人自定义绑定的 Ctrl 组合键），编辑器的可选 Emacs 键让位。 */
  isAppShortcut?: (event: KeyboardEvent) => boolean;
}

const voidKey = "\ufeff";
const maxHistoryEntries = 100;
const historyCoalesceMs = 380;
const isMacPlatform = typeof navigator !== "undefined" && /mac/i.test(navigator.platform || navigator.userAgent);
const cleanupByInstance = new WeakMap<xSender, (() => void)[]>();

function matchesLetter(event: KeyboardEvent, letter: string) {
  if (/^[a-z]$/i.test(event.key)) return event.key.toLowerCase() === letter;
  return event.code === `Key${letter.toUpperCase()}`;
}

function isModifiedArrow(event: KeyboardEvent) {
  const key = event.key;
  const code = event.code;
  const horizontal = key === "ArrowLeft" || key === "ArrowRight" || code === "ArrowLeft" || code === "ArrowRight";
  if (horizontal) return event.metaKey || event.ctrlKey || event.altKey;
  const vertical = key === "ArrowUp" || key === "ArrowDown" || code === "ArrowUp" || code === "ArrowDown";
  if (vertical) return event.shiftKey || event.metaKey || event.ctrlKey || event.altKey;
  return false;
}

function shouldBypassXSenderKeydown(event: KeyboardEvent): boolean {
  if (event.isComposing) return false;
  if ((event.ctrlKey || event.metaKey) && (matchesLetter(event, "z") || matchesLetter(event, "y") || matchesLetter(event, "a"))) {
    return true;
  }
  if ((event.key === "Tab" || event.code === "Tab") && (event.ctrlKey || event.metaKey || event.altKey)) {
    return true;
  }
  if (isModifiedArrow(event)) return true;
  if ((event.key === "Backspace" || event.code === "Backspace" || event.key === "Delete" || event.code === "Delete")
    && (event.metaKey || event.ctrlKey || event.altKey)) {
    return true;
  }
  return false;
}

/**
 * 创建 x-sender 实例：在构造期间屏蔽其会阻断全应用撤销/重做的 window 全局 keydown 监听，
 * 并包装 richText 的内置 keydown 以放行带修饰键的导航、删除、选区与全局快捷键。
 * 请配合 `guardXSenderComposition(instance)` 使用，卸载时一并清理包装后的监听。
 */
export function createXSender(element: HTMLElement, options?: Options): xSender {
  const cleanups: (() => void)[] = [];
  const originalAdd = EventTarget.prototype.addEventListener;
  EventTarget.prototype.addEventListener = function (
    type: string,
    listener: EventListenerOrEventListenerObject | null,
    listenerOptions?: boolean | AddEventListenerOptions,
  ) {
    if (type === "keydown" && typeof listener === "function") {
      const source = Function.prototype.toString.call(listener);
      if (source.includes("text-undo")) {
        if (this === window) return;
        if (this instanceof HTMLElement && element.contains(this)) {
          const wrapped: EventListener = event => {
            if (event instanceof KeyboardEvent && shouldBypassXSenderKeydown(event)) return;
            listener.call(this, event);
          };
          originalAdd.call(this, type, wrapped, listenerOptions);
          cleanups.push(() => this.removeEventListener(type, wrapped, listenerOptions));
          return;
        }
      }
    }
    originalAdd.call(this, type, listener, listenerOptions);
  };
  let instance: xSender;
  try {
    instance = new xSender(element, options);
  } catch (error) {
    for (const cleanup of cleanups) cleanup();
    throw error;
  } finally {
    EventTarget.prototype.addEventListener = originalAdd;
  }
  cleanupByInstance.set(instance, cleanups);
  return instance;
}

function isEditorDisabled(instance: xSender) {
  return instance.chatElement.rollBox.classList.contains("disabled")
    || instance.chatElement.richText.getAttribute("contenteditable") === "false";
}

function syncLiveWriteTexts(chatEditor: EditorRuntime) {
  for (const grid of chatEditor.NODES) {
    for (const child of grid.children) {
      if (child.type === "Write" && child.$el.isConnected) {
        child.text = (child.$el.textContent ?? "").replaceAll(voidKey, "");
      }
    }
  }
}

function cloneNodes(nodes: AnyTagProps[][]): AnyTagProps[][] {
  if (!nodes.length) return [[{ type: "Write", text: "" }]];
  return nodes.map(line => line.length ? line.map(tag => ({ ...tag })) : [{ type: "Write", text: "" }]);
}

function cloneLiveNodes(chatEditor: EditorRuntime): AnyTagProps[][] {
  const compiled = chatEditor.compileNodes(chatEditor.NODES);
  if (!compiled.length) return [[{ type: "Write", text: "" }]];
  return compiled.map((line, lineIndex) => line.map((tag, tagIndex) => {
    if (tag.type !== "Write") return { ...tag };
    const live = chatEditor.NODES[lineIndex]?.children[tagIndex];
    if (live?.type === "Write" && live.$el.isConnected) {
      return { type: "Write", text: (live.$el.textContent ?? "").replaceAll(voidKey, "") };
    }
    return { ...tag };
  }));
}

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

function normalizeVoidCaret(instance: xSender, editor: HTMLElement) {
  const selection = instance.getSelection();
  if (!selection.rangeCount || !selection.isCollapsed) return;
  const node = selection.focusNode;
  if (selection.focusOffset === 0 && node?.nodeType === Node.TEXT_NODE && node.textContent === voidKey && editor.contains(node)) {
    selection.collapse(node, 1);
  }
}

function captureCursor(instance: xSender, chatEditor: EditorRuntime, nodes: AnyTagProps[][]): CursorPos {
  const selection = instance.getSelection();
  if (selection.rangeCount > 0 && selection.focusNode && chatEditor.$el.contains(selection.focusNode)) {
    const point = writePoint(chatEditor, selection.focusNode, selection.focusOffset, false);
    if (point) {
      const gridIndex = chatEditor.NODES.indexOf(point.write.context);
      const childIndex = point.write.context.children.indexOf(point.write);
      if (gridIndex >= 0 && childIndex >= 0) {
        return { gridIndex, childIndex, offset: point.offset };
      }
    }
  }
  const marked = chatEditor.markCursorWrite?.instance;
  if (marked) {
    const gridIndex = chatEditor.NODES.indexOf(marked.context);
    const childIndex = gridIndex >= 0 ? marked.context.children.indexOf(marked) : -1;
    if (gridIndex >= 0 && childIndex >= 0) {
      const rawText = marked.$el.isConnected ? (marked.$el.textContent ?? "").replaceAll(voidKey, "") : marked.text;
      const offset = Math.max(0, Math.min(chatEditor.markCursorWrite?.offset ?? rawText.length, rawText.length));
      return { gridIndex, childIndex, offset };
    }
  }
  const lastGridIndex = Math.max(0, nodes.length - 1);
  const lastLine = nodes[lastGridIndex] ?? [];
  const lastChildIndex = Math.max(0, lastLine.length - 1);
  const lastTag = lastLine[lastChildIndex];
  const offset = lastTag?.type === "Write" ? lastTag.text.length : 0;
  return { gridIndex: lastGridIndex, childIndex: lastChildIndex, offset };
}

function captureSnapshot(instance: xSender, chatEditor: EditorRuntime): HistoryEntry {
  const nodes = cloneLiveNodes(chatEditor);
  return { nodes, key: JSON.stringify(nodes), cursor: captureCursor(instance, chatEditor, nodes) };
}

function restoreCursor(chatEditor: EditorRuntime, cursor: CursorPos) {
  if (!chatEditor.NODES.length) return;
  const gridIndex = Math.max(0, Math.min(cursor.gridIndex, chatEditor.NODES.length - 1));
  const grid = chatEditor.NODES[gridIndex];
  if (!grid?.children.length) return;
  const childIndex = Math.max(0, Math.min(cursor.childIndex, grid.children.length - 1));
  let target: Grid["children"][number] | undefined = grid.children[childIndex];
  if (target?.type !== "Write" && target?.type !== "Input") {
    target = grid.children.find(child => child.type === "Write" || child.type === "Input");
  }
  if (target?.type === "Write" || target?.type === "Input") {
    const offset = target.text.length ? Math.max(0, Math.min(cursor.offset, target.text.length)) : 1;
    target.focus(offset);
  } else {
    chatEditor.focusLast();
  }
  chatEditor.cursorView();
}

function deleteSelectedRange(instance: xSender, chatEditor: EditorRuntime): boolean {
  const selection = instance.getSelection();
  if (!selection.rangeCount) return false;
  const range = selection.getRangeAt(0);
  if (range.collapsed) return false;
  if (!chatEditor.$el.contains(range.startContainer) || !chatEditor.$el.contains(range.endContainer)) return false;
  syncLiveWriteTexts(chatEditor);
  const start = writePoint(chatEditor, range.startContainer, range.startOffset, true);
  const end = writePoint(chatEditor, range.endContainer, range.endOffset, false);
  if (!start || !end) return false;
  if (start.write === end.write && start.offset === end.offset) return false;
  const target: RangeTarget = {
    anchorInstance: start.write,
    anchorOffset: start.offset,
    focusInstance: end.write,
    focusOffset: end.offset,
  };
  const owner = start.write === end.write ? start.write : start.write.context === end.write.context ? start.write.context : chatEditor;
  (owner as unknown as RangeOwner).deleteRangeNode(target);
  normalizeVoidCaret(instance, chatEditor.$el);
  return true;
}

function gridBoundaryNode(grid: Grid, atStart: boolean) {
  const child = atStart ? grid.children[0] : grid.children.at(-1);
  const textNode = child?.$el.children[0]?.childNodes[0];
  if (!textNode) return;
  const text = textNode.textContent ?? "";
  const offset = atStart ? (text === voidKey ? 1 : 0) : (text === voidKey ? 1 : text.length);
  return { node: textNode, offset };
}

function selectAllSafe(instance: xSender, chatEditor: EditorRuntime) {
  const firstGrid = chatEditor.NODES[0];
  const lastGrid = chatEditor.NODES.at(-1);
  if (!firstGrid || !lastGrid) return;
  const start = gridBoundaryNode(firstGrid, true);
  const end = gridBoundaryNode(lastGrid, false);
  if (!start || !end) return;
  const range = document.createRange();
  range.setStart(start.node, start.offset);
  range.setEnd(end.node, end.offset);
  const selection = instance.getSelection();
  selection.removeAllRanges();
  selection.addRange(range);
}

function prepareComposition(instance: xSender) {
  const editor = instance.chatEditor as EditorRuntime;
  deleteSelectedRange(instance, editor);
  normalizeVoidCaret(instance, editor.$el);
}

function syncPlaceholder(instance: xSender, chatEditor: EditorRuntime) {
  const element = instance.chatElement.placeholder;
  if (!element) return;
  const visible = !chatEditor.isComposition && instance.isEmpty(false);
  element.classList.toggle("chat-view-show", visible);
  element.classList.toggle("chat-view-hidden", !visible);
  element.style.display = visible ? "block" : "none";
}

function isPrimaryMod(event: KeyboardEvent) {
  return isMacPlatform ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
}

function syncMarkToSelection(instance: xSender, chatEditor: EditorRuntime): boolean {
  const selection = instance.getSelection();
  if (!selection.rangeCount || !selection.focusNode || !chatEditor.$el.contains(selection.focusNode)) return false;
  syncLiveWriteTexts(chatEditor);
  const point = writePoint(chatEditor, selection.focusNode, selection.focusOffset, false);
  if (!point) return false;
  point.write.focus(point.write.text.length ? point.offset : 1);
  return true;
}

function isUndoKey(event: KeyboardEvent) {
  return isPrimaryMod(event) && !event.altKey && !event.shiftKey && matchesLetter(event, "z");
}

function isRedoKey(event: KeyboardEvent) {
  if (!isPrimaryMod(event) || event.altKey) return false;
  if (event.shiftKey && matchesLetter(event, "z")) return true;
  return !isMacPlatform && !event.shiftKey && matchesLetter(event, "y");
}

function isSelectAllKey(event: KeyboardEvent) {
  return isPrimaryMod(event) && !event.altKey && !event.shiftKey && matchesLetter(event, "a");
}

function isPrintableWriteKey(event: KeyboardEvent) {
  if (event.ctrlKey || event.metaKey || event.altKey) return false;
  return event.key.length === 1;
}

/**
 * 为 x-sender 编辑器挂上输入法组字修正、可靠撤销/重做栈与通用编辑快捷键支持，返回卸载函数：
 * 1. 桌面端组字开始前清掉跨节点选区并把光标移到空节点占位符后；
 * 2. 复位移动端软键盘 `keyCode === 229` 与 `reset()` 遗留的组字状态并同步空状态占位提示；
 * 3. 接管撤销/重做（⌘Z / ⇧⌘Z，非 macOS Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y 及 `beforeinput` `historyUndo`/`historyRedo`）、
 *    全选（⌘A / Ctrl+A）、按词/按行删除（⌥⌫ / ⌘⌫ / Ctrl+Backspace / Ctrl+Delete / macOS Ctrl+K）与光标规整，
 *    同时阻止 contenteditable 误触发粗体/斜体/下划线富文本格式。
 */
export function guardXSenderComposition(instance: xSender, options?: XSenderGuardOptions) {
  const editor = instance.chatElement.richText;
  const chatEditor = instance.chatEditor as EditorRuntime;
  const isPc = instance.deviceInfo.isPc;
  const historyBusKey = Symbol("xSenderHistory");

  let undoStack: HistoryEntry[] = [captureSnapshot(instance, chatEditor)];
  let redoStack: HistoryEntry[] = [];
  let lastKey = undoStack[0]!.key;
  let restoring = false;
  let resettingDepth = 0;
  let pendingClearHistory = false;
  let pendingRestoreReset = false;
  let lastRestoredCursor: CursorPos | undefined;
  let inChangeMicrotask = false;
  let pendingKind: "insert" | "delete" | null = null;
  let immediateCommit = false;
  let coalesceTimer: ReturnType<typeof setTimeout> | undefined;
  let caretRaf: number | undefined;

  function clearCoalesce() {
    if (coalesceTimer !== undefined) {
      clearTimeout(coalesceTimer);
      coalesceTimer = undefined;
    }
    pendingKind = null;
  }

  function pushUndo(entry: HistoryEntry) {
    const top = undoStack.at(-1);
    if (top && top.key === entry.key) {
      top.cursor = entry.cursor;
      return;
    }
    undoStack.push(entry);
    if (undoStack.length > maxHistoryEntries) undoStack.shift();
  }

  function flushPending() {
    clearCoalesce();
    if (restoring || resettingDepth > 0 || chatEditor.isComposition) return;
    const current = captureSnapshot(instance, chatEditor);
    lastKey = current.key;
    if (undoStack.at(-1)?.key !== current.key) pushUndo(current);
  }

  async function restoreEntry(entry: HistoryEntry) {
    clearCoalesce();
    immediateCommit = false;
    restoring = true;
    lastRestoredCursor = entry.cursor;
    chatEditor.historyLoading = true;
    chatEditor.isComposition = false;
    chatEditor.IME_MODEL = false;
    try {
      await originalReset.call(chatEditor, { chatNode: cloneNodes(entry.nodes), clearHistory: false });
      if (!editor.isConnected) return;
      restoreCursor(chatEditor, entry.cursor);
      normalizeVoidCaret(instance, editor);
      syncPlaceholder(instance, chatEditor);
      lastKey = captureSnapshot(instance, chatEditor).key;
    } finally {
      chatEditor.historyLoading = false;
      restoring = false;
      if (resettingDepth === 0) lastRestoredCursor = undefined;
    }
  }

  async function performUndo() {
    if (restoring || resettingDepth > 0 || isEditorDisabled(instance)) return;
    clearCoalesce();
    const live = captureSnapshot(instance, chatEditor);
    const top = undoStack.at(-1);
    if (!top) return;
    if (live.key !== top.key) {
      redoStack.push(live);
      if (redoStack.length > maxHistoryEntries) redoStack.shift();
      await restoreEntry(top);
      return;
    }
    if (undoStack.length <= 1) return;
    const popped = undoStack.pop()!;
    popped.cursor = live.cursor;
    redoStack.push(popped);
    if (redoStack.length > maxHistoryEntries) redoStack.shift();
    await restoreEntry(undoStack.at(-1)!);
  }

  async function performRedo() {
    if (restoring || resettingDepth > 0 || isEditorDisabled(instance) || !redoStack.length) return;
    clearCoalesce();
    const live = captureSnapshot(instance, chatEditor);
    if (undoStack.at(-1)?.key !== live.key) pushUndo(live);
    const next = redoStack.pop()!;
    pushUndo(next);
    await restoreEntry(next);
  }

  function safeBackspace(delta: -1 | 1) {
    if (!syncMarkToSelection(instance, chatEditor)) return;
    immediateCommit = true;
    void instance.backspace(delta);
  }

  function deleteByGranularity(direction: "backward" | "forward", granularity: "word" | "lineboundary") {
    if (isEditorDisabled(instance)) return;
    flushPending();
    const selection = instance.getSelection() as ModifiableSelection;
    if (!selection.rangeCount) return;

    const finalizeDelete = () => {
      syncPlaceholder(instance, chatEditor);
      immediateCommit = true;
      editor.dispatchEvent(new Event("input"));
    };

    if (!selection.isCollapsed) {
      if (deleteSelectedRange(instance, chatEditor)) finalizeDelete();
      return;
    }

    syncLiveWriteTexts(chatEditor);
    normalizeVoidCaret(instance, editor);
    const anchorNode = selection.focusNode;
    const anchorOffset = selection.focusOffset;
    if (!anchorNode || !editor.contains(anchorNode)) return;
    const startGrid = chatEditor.NODES.find(item => item.$el.contains(anchorNode));

    const extendToGridBoundary = (grid: Grid): boolean => {
      const boundary = gridBoundaryNode(grid, direction === "backward");
      if (!boundary) return false;
      try {
        selection.setBaseAndExtent(anchorNode, anchorOffset, boundary.node, boundary.offset);
        return !selection.isCollapsed;
      } catch {
        selection.collapse(anchorNode, anchorOffset);
        return false;
      }
    };

    if (typeof selection.modify === "function") {
      selection.modify("extend", direction, granularity);
    }

    const focusNode = selection.focusNode;
    const escapedEditor = !focusNode || !editor.contains(focusNode);
    const escapedLine = granularity === "lineboundary" && startGrid && focusNode && !startGrid.$el.contains(focusNode);
    if (escapedEditor || escapedLine) {
      const targetGrid = granularity === "lineboundary" && startGrid
        ? startGrid
        : (direction === "backward" ? chatEditor.NODES[0] : chatEditor.NODES.at(-1));
      if (!targetGrid || !extendToGridBoundary(targetGrid)) {
        selection.collapse(anchorNode, anchorOffset);
      }
    }

    if (!selection.isCollapsed && deleteSelectedRange(instance, chatEditor)) {
      finalizeDelete();
      return;
    }

    if (anchorNode.isConnected) {
      try {
        selection.collapse(anchorNode, anchorOffset);
      } catch { /* 节点已更新时忽略 */ }
    }

    // 光标紧邻行内不可编辑标签（Mention / Custom）时，原生 selection.modify 常在标签边界停住；按行删除退回整行端点。
    if (granularity === "lineboundary" && startGrid && extendToGridBoundary(startGrid)) {
      if (deleteSelectedRange(instance, chatEditor)) {
        finalizeDelete();
        return;
      }
      if (anchorNode.isConnected) {
        try {
          selection.collapse(anchorNode, anchorOffset);
        } catch { /* 节点已更新时忽略 */ }
      }
      return;
    }

    if (granularity === "word") {
      safeBackspace(direction === "backward" ? -1 : 1);
    }
  }

  function scheduleCaretNormalize() {
    if (caretRaf !== undefined) cancelAnimationFrame(caretRaf);
    caretRaf = requestAnimationFrame(() => {
      caretRaf = undefined;
      if (editor.isConnected) normalizeVoidCaret(instance, editor);
    });
  }

  const onEditorChange = () => {
    if (restoring || resettingDepth > 0 || chatEditor.isComposition) return;
    inChangeMicrotask = true;
    queueMicrotask(() => { inChangeMicrotask = false; });
    const snap = captureSnapshot(instance, chatEditor);
    if (snap.key === lastKey) return;
    lastKey = snap.key;
    redoStack = [];
    if (immediateCommit) {
      immediateCommit = false;
      clearCoalesce();
      pushUndo(snap);
      return;
    }
    if (coalesceTimer !== undefined) clearTimeout(coalesceTimer);
    coalesceTimer = setTimeout(() => {
      coalesceTimer = undefined;
      pendingKind = null;
      if (!restoring && resettingDepth === 0 && !chatEditor.isComposition && editor.isConnected) {
        pushUndo(captureSnapshot(instance, chatEditor));
      }
    }, historyCoalesceMs);
  };

  const onKeydownCapture = (event: KeyboardEvent) => {
    if (event.isComposing || event.defaultPrevented) return;
    if (isUndoKey(event)) {
      event.preventDefault();
      event.stopPropagation();
      void performUndo();
      return;
    }
    if (isRedoKey(event)) {
      event.preventDefault();
      event.stopPropagation();
      void performRedo();
      return;
    }
    if (isSelectAllKey(event)) {
      event.preventDefault();
      event.stopPropagation();
      selectAllSafe(instance, chatEditor);
      return;
    }

    const isBackspace = event.key === "Backspace" || event.code === "Backspace";
    const isDelete = event.key === "Delete" || event.code === "Delete";
    if (isBackspace || isDelete) {
      if (isMacPlatform && event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey) {
        event.preventDefault();
        event.stopPropagation();
        deleteByGranularity(isBackspace ? "backward" : "forward", "lineboundary");
        return;
      }
      const isWordMod = isMacPlatform
        ? event.altKey && !event.metaKey && !event.ctrlKey && !event.shiftKey
        : event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey;
      if (isWordMod) {
        event.preventDefault();
        event.stopPropagation();
        deleteByGranularity(isBackspace ? "backward" : "forward", "word");
        return;
      }
      if (!event.metaKey && !event.ctrlKey && !event.altKey) {
        if (pendingKind === "insert") flushPending();
        immediateCommit = false;
        pendingKind = "delete";
      }
      return;
    }

    // macOS 原生 Cocoa 文本快捷键（Ctrl+K 删至行尾、Ctrl+H/D 单字删、Ctrl+A/E 行首尾）：若主人已将其绑为应用快捷键则让位。
    if (isMacPlatform && event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey && !options?.isAppShortcut?.(event)) {
      if (matchesLetter(event, "k")) {
        event.preventDefault();
        event.stopPropagation();
        deleteByGranularity("forward", "lineboundary");
        return;
      }
      const isCtrlH = matchesLetter(event, "h");
      if (isCtrlH || matchesLetter(event, "d")) {
        event.preventDefault();
        event.stopPropagation();
        if (!isEditorDisabled(instance)) {
          flushPending();
          const selection = instance.getSelection();
          if (!selection.isCollapsed) {
            if (deleteSelectedRange(instance, chatEditor)) {
              syncPlaceholder(instance, chatEditor);
              immediateCommit = true;
              editor.dispatchEvent(new Event("input"));
            }
          } else {
            safeBackspace(isCtrlH ? -1 : 1);
          }
        }
        return;
      }
      if (matchesLetter(event, "a") || matchesLetter(event, "e")) {
        scheduleCaretNormalize();
        return;
      }
    }

    if (event.key === "Enter" || event.code === "Enter" || event.code === "NumpadEnter") {
      flushPending();
      immediateCommit = true;
      return;
    }

    if (isModifiedArrow(event) || event.key === "Home" || event.key === "End") {
      scheduleCaretNormalize();
      return;
    }

    if (isPrintableWriteKey(event)) {
      if (pendingKind === "delete") flushPending();
      immediateCommit = false;
      pendingKind = "insert";
    }
  };

  const onBeforeInputCapture = (event: Event) => {
    if (!(event instanceof InputEvent)) return;
    if (event.inputType === "historyUndo") {
      event.preventDefault();
      event.stopImmediatePropagation();
      void performUndo();
      return;
    }
    if (event.inputType === "historyRedo") {
      event.preventDefault();
      event.stopImmediatePropagation();
      void performRedo();
      return;
    }
    // 聊天与提示词输入区不做粗体/斜体/下划线富文本，避免 ⌘B / ⌘I / ⌘U 注入 <b>/<i>/<u> 破坏节点结构。
    if (event.inputType.startsWith("format")) {
      event.preventDefault();
    }
  };

  const onClipboardBoundary = () => {
    flushPending();
    immediateCommit = true;
  };

  const onCompositionStartCapture = () => {
    flushPending();
    if (isPc) prepareComposition(instance);
  };

  const onBeforeInputSync = (event: Event) => {
    if (event instanceof InputEvent && !event.isComposing) chatEditor.isComposition = false;
  };
  const onKeyUp = (event: KeyboardEvent) => {
    if (!event.isComposing && chatEditor.isComposition) {
      chatEditor.isComposition = false;
      syncPlaceholder(instance, chatEditor);
    }
  };
  const onCompositionEnd = () => {
    chatEditor.isComposition = false;
    immediateCommit = true;
    syncPlaceholder(instance, chatEditor);
  };
  const onBlur = () => {
    chatEditor.isComposition = false;
    flushPending();
    syncPlaceholder(instance, chatEditor);
  };

  const originalReset = chatEditor.reset;
  const originalUndo = instance.undo;
  const originalRedo = instance.redo;

  chatEditor.reset = async function (resetOptions: unknown) {
    chatEditor.isComposition = false;
    chatEditor.IME_MODEL = false;
    const clearHistory = (resetOptions as { clearHistory?: boolean } | undefined)?.clearHistory !== false;
    if (restoring) {
      pendingRestoreReset = true;
      resettingDepth++;
      try {
        return await originalReset.call(this, resetOptions);
      } finally {
        resettingDepth--;
        if (resettingDepth === 0 && editor.isConnected) {
          const cursor = lastRestoredCursor;
          pendingRestoreReset = false;
          lastRestoredCursor = undefined;
          if (cursor) {
            restoreCursor(chatEditor, cursor);
            normalizeVoidCaret(instance, editor);
          }
          syncPlaceholder(instance, chatEditor);
          lastKey = captureSnapshot(instance, chatEditor).key;
        }
      }
    }
    if (clearHistory) {
      pendingClearHistory = true;
    } else if (resettingDepth === 0 && !pendingRestoreReset && !pendingClearHistory && !inChangeMicrotask) {
      flushPending();
    }
    resettingDepth++;
    try {
      return await originalReset.call(this, resetOptions);
    } finally {
      resettingDepth--;
      if (resettingDepth === 0 && editor.isConnected) {
        const shouldClear = pendingClearHistory;
        const fromRestore = pendingRestoreReset;
        const cursor = lastRestoredCursor;
        pendingClearHistory = false;
        pendingRestoreReset = false;
        lastRestoredCursor = undefined;
        clearCoalesce();
        immediateCommit = false;
        if (fromRestore && !shouldClear && cursor) {
          restoreCursor(chatEditor, cursor);
          normalizeVoidCaret(instance, editor);
          syncPlaceholder(instance, chatEditor);
        }
        const snap = captureSnapshot(instance, chatEditor);
        lastKey = snap.key;
        if (shouldClear) {
          undoStack = [snap];
          redoStack = [];
        } else if (!fromRestore && undoStack.at(-1)?.key !== snap.key) {
          redoStack = [];
          pushUndo(snap);
        }
      }
    }
  };

  instance.undo = () => performUndo();
  instance.redo = () => performRedo();

  instance.bus.on(historyBusKey, xSender.EventSet.EVENT_COMMON_CHANGE, onEditorChange);
  editor.addEventListener("keydown", onKeydownCapture, true);
  editor.addEventListener("beforeinput", onBeforeInputCapture, true);
  editor.addEventListener("paste", onClipboardBoundary, true);
  editor.addEventListener("cut", onClipboardBoundary, true);
  editor.addEventListener("compositionstart", onCompositionStartCapture, true);
  editor.addEventListener("input", onBeforeInputSync, true);
  editor.addEventListener("keyup", onKeyUp);
  editor.addEventListener("compositionend", onCompositionEnd);
  editor.addEventListener("blur", onBlur);

  return () => {
    clearCoalesce();
    if (caretRaf !== undefined) {
      cancelAnimationFrame(caretRaf);
      caretRaf = undefined;
    }
    chatEditor.reset = originalReset;
    instance.undo = originalUndo;
    instance.redo = originalRedo;
    instance.bus.offKeyEvent(historyBusKey);
    editor.removeEventListener("keydown", onKeydownCapture, true);
    editor.removeEventListener("beforeinput", onBeforeInputCapture, true);
    editor.removeEventListener("paste", onClipboardBoundary, true);
    editor.removeEventListener("cut", onClipboardBoundary, true);
    editor.removeEventListener("compositionstart", onCompositionStartCapture, true);
    editor.removeEventListener("input", onBeforeInputSync, true);
    editor.removeEventListener("keyup", onKeyUp);
    editor.removeEventListener("compositionend", onCompositionEnd);
    editor.removeEventListener("blur", onBlur);
    const ctorCleanups = cleanupByInstance.get(instance);
    if (ctorCleanups) {
      cleanupByInstance.delete(instance);
      for (const cleanup of ctorCleanups) cleanup();
    }
  };
}
