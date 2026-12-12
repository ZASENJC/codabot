/**
 * 文档编辑器专用输入法（IME）组合态守卫。
 *
 * 宿主全局 `imeEnter` 守卫只拦回车；文档编辑（单元格跳格、方向键导航、Tab 缩进/切格、快捷键提交）
 * 在组合输入期间（`isComposing`、`keyCode === 229` 或 `compositionstart` 至 `compositionend` 之间）
 * 必须同样放行给输入法候选框，禁止触发编辑器跳格或提交。
 */

const blockedKeysDuringComposition = new Set([
  "Enter",
  "Tab",
  "ArrowUp",
  "ArrowDown",
  "ArrowLeft",
  "ArrowRight",
  "Escape",
]);

export interface ImeGuard {
  readonly active: boolean;
  onCompositionStart(): void;
  onCompositionEnd(): void;
  isComposingEvent(event: KeyboardEvent): boolean;
  shouldBlockKey(event: KeyboardEvent): boolean;
  attach(element: HTMLElement): () => void;
}

export function createImeGuard(): ImeGuard {
  let composing = false;
  // macOS Safari / WKWebView 下 `compositionend` 与确认回车的 `keydown` 可能落在同一事件循环
  let endedAt = Number.NEGATIVE_INFINITY;

  const onCompositionStart = () => {
    composing = true;
  };

  const onCompositionEnd = () => {
    composing = false;
    endedAt = performance.now();
  };

  const onBlur = () => {
    composing = false;
  };

  const isComposingEvent = (event: KeyboardEvent): boolean => {
    if (composing || event.isComposing || event.keyCode === 229) return true;
    if (event.key === "Enter" && performance.now() - endedAt < 40) return true;
    return false;
  };

  const shouldBlockKey = (event: KeyboardEvent): boolean => {
    if (!isComposingEvent(event)) return false;
    return blockedKeysDuringComposition.has(event.key);
  };

  const attach = (element: HTMLElement): (() => void) => {
    element.addEventListener("compositionstart", onCompositionStart);
    element.addEventListener("compositionend", onCompositionEnd);
    element.addEventListener("blur", onBlur, true);
    return () => {
      composing = false;
      element.removeEventListener("compositionstart", onCompositionStart);
      element.removeEventListener("compositionend", onCompositionEnd);
      element.removeEventListener("blur", onBlur, true);
    };
  };

  return {
    get active() {
      return composing;
    },
    onCompositionStart,
    onCompositionEnd,
    isComposingEvent,
    shouldBlockKey,
    attach,
  };
}
