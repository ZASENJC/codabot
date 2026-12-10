// 中栏底部输入浮岛的展开 / 收起（与 Coda Harness `messageInput.harnessSurface` 一致）：点进或聚焦即展开，有草稿、弹层开着或
// 正在拖入附件时保持展开，焦点与指针都离开浮岛（含它挂在 body 下的弹层）后收起；展开动画走完再放开工具栏的溢出，弹层才不被裁掉。
// agy（acp）与 Claude Code（cc）两个内核共用，样式见 `composerStyle.scss`。
import { computed, nextTick, onBeforeUnmount, ref, watch, type Ref } from "vue";

/** 浮岛弹出的、挂在 body 下的弹层：在里面点选或聚焦不算离开浮岛。 */
export const composerOverlaySelector =
  ".popoverSurface, .dropdownMenuSurface, .thinkingSliderPopper, .selectPopper, .modalDialogOverlay, .modalDialogPanel, [data-coda-floating-surface]";

/**
 * 在 textarea 当前选区插入文本并保留原生 ⌘Z / Ctrl+Z 撤销栈；不支持 execCommand 时退回 setRangeText。
 */
export function insertTextareaText(el: HTMLTextAreaElement | undefined, text: string): boolean {
  if (!el || el.disabled || el.readOnly) return false;
  if (document.activeElement !== el) el.focus({ preventScroll: true });
  const before = el.value;
  const start = el.selectionStart ?? before.length;
  const end = el.selectionEnd ?? before.length;
  if (typeof document.execCommand === "function" && document.execCommand("insertText", false, text)) {
    const unchangedExpected = before.slice(start, end) === text
      && el.selectionStart === start + text.length
      && el.selectionEnd === start + text.length;
    if (el.value !== before || unchangedExpected) return true;
  }
  el.setRangeText(text, start, end, "end");
  el.dispatchEvent(new Event("input", { bubbles: true }));
  return true;
}

/**
 * 整段替换 textarea 文本并保留原生 ⌘Z / Ctrl+Z 撤销栈，供斜杠命令补全与幽灵建议填入使用。
 */
export function replaceTextareaText(el: HTMLTextAreaElement | undefined, text: string): boolean {
  if (!el || el.disabled || el.readOnly) return false;
  if (document.activeElement !== el) el.focus({ preventScroll: true });
  if (el.value === text) {
    el.setSelectionRange(text.length, text.length);
    return true;
  }
  el.setSelectionRange(0, el.value.length);
  return insertTextareaText(el, text);
}

/**
 * 同步多行 textarea 高度，并在测量期间锁定父容器最小高度：
 * 避免重设高度触发同步回流时短暂拉高上方消息区、导致浏览器压低 scrollTop 并破坏贴底跟随。
 */
export function syncTextareaHeight(el: HTMLTextAreaElement | undefined, maxHeight = 164) {
  if (!el) return;
  if (!el.value) {
    el.style.height = "";
    return;
  }
  if (el.clientWidth <= 0) return;
  const currentHeight = el.offsetHeight;
  if (currentHeight >= maxHeight && el.scrollHeight > currentHeight) {
    if (el.style.height !== `${maxHeight}px`) el.style.height = `${maxHeight}px`;
    return;
  }
  const parent = el.parentElement;
  const lockedHeight = parent ? parent.offsetHeight : 0;
  const prevScrollTop = el.scrollTop;
  const prevMinHeight = parent ? parent.style.minHeight : "";
  if (parent && lockedHeight > 0) {
    parent.style.minHeight = `${lockedHeight}px`;
  }
  try {
    el.style.height = "0px";
    const nextHeight = Math.min(maxHeight, Math.max(0, el.scrollHeight));
    el.style.height = `${nextHeight}px`;
    el.scrollTop = prevScrollTop;
  } finally {
    if (parent) parent.style.minHeight = prevMinHeight;
  }
}

/**
 * 监听草稿文本与输入区宽度变化，自动同步 textarea 高度（不触发父容器瞬时塌陷）。
 */
export function useAutoGrowTextarea(
  textareaRef: Ref<HTMLTextAreaElement | undefined>,
  value: Ref<string>,
  maxHeight = 164,
) {
  let lastWidth = 0;
  let deferredTimer: ReturnType<typeof setTimeout> | undefined;
  const sync = () => syncTextareaHeight(textareaRef.value, maxHeight);
  const observer = typeof ResizeObserver !== "undefined"
    ? new ResizeObserver(entries => {
        const el = textareaRef.value;
        if (!el) return;
        const width = entries[0]?.contentRect.width ?? el.clientWidth;
        if (width <= 0) {
          lastWidth = 0;
          return;
        }
        if (Math.abs(width - lastWidth) < 0.5) return;
        lastWidth = width;
        if (!el.value) return;
        // 拖拽分栏缩放期间延迟合并重测高度，避免逐帧把 textarea 归零测 scrollHeight 造成强制同步回流。
        if (typeof document !== "undefined" && document.documentElement.classList.contains("panelResizing")) {
          if (deferredTimer !== undefined) clearTimeout(deferredTimer);
          deferredTimer = setTimeout(() => {
            deferredTimer = undefined;
            sync();
          }, 96);
          return;
        }
        sync();
      })
    : undefined;

  watch(
    textareaRef,
    el => {
      observer?.disconnect();
      lastWidth = el ? el.clientWidth : 0;
      if (el) {
        observer?.observe(el);
        if (el.value) sync();
      }
    },
    { immediate: true },
  );

  watch(value, () => {
    void nextTick(sync);
  });

  onBeforeUnmount(() => {
    if (deferredTimer !== undefined) clearTimeout(deferredTimer);
    observer?.disconnect();
  });

  return sync;
}

export function useComposerExpand(options: {
  composerRef: Ref<HTMLElement | undefined>;
  textareaRef: Ref<HTMLTextAreaElement | undefined>;
  /** 除了点进浮岛之外保持展开的原因（有草稿、弹层开着、正在拖入等）。 */
  keepOpen: () => boolean;
  /** 自己管着的弹层开着：失焦时不收起。 */
  popoverOpen: () => boolean;
  /** 输入框暂不可用：不去抢焦点。 */
  disabled: () => boolean;
  /** 在浮岛外按下指针、收起之前（关掉浮岛自己的浮层等）。 */
  onOutside?: () => void;
}) {
  const { composerRef, textareaRef } = options;
  const engaged = ref(false);
  const overflowVisible = ref(false);
  let blurRaf: number | undefined;
  let overflowTimer: ReturnType<typeof setTimeout> | undefined;

  const expanded = computed(() => engaged.value || options.keepOpen());

  watch(expanded, value => {
    if (overflowTimer !== undefined) {
      clearTimeout(overflowTimer);
      overflowTimer = undefined;
    }
    if (!value) {
      overflowVisible.value = false;
      return;
    }
    overflowTimer = setTimeout(() => {
      overflowTimer = undefined;
      if (expanded.value) overflowVisible.value = true;
    }, 240);
  });

  watch(engaged, value => {
    if (typeof window === "undefined") return;
    if (value) window.addEventListener("pointerdown", onOutsidePointerDown, true);
    else window.removeEventListener("pointerdown", onOutsidePointerDown, true);
  });

  function hasDomExpandedPopover(): boolean {
    if (options.popoverOpen()) return true;
    return Boolean(composerRef.value?.querySelector('[aria-expanded="true"]'));
  }

  function expand(focusEditor = false) {
    engaged.value = true;
    if (focusEditor && !options.disabled()) {
      void nextTick(() => textareaRef.value?.focus());
    }
  }

  /** 空展开态按 Esc 收起并失焦（与 Coda 内核 messageInput.vue 保持一致）。 */
  function collapseIfIdle(): boolean {
    if (!engaged.value || options.keepOpen() || hasDomExpandedPopover()) return false;
    engaged.value = false;
    const activeEl = document.activeElement as HTMLElement | null;
    if (activeEl && composerRef.value?.contains(activeEl)) activeEl.blur();
    return true;
  }

  function onPointerDown(event: PointerEvent) {
    const target = event.target as HTMLElement | null;
    if (target?.closest(".harnessSendCluster")) return;
    if (blurRaf !== undefined) {
      cancelAnimationFrame(blurRaf);
      blurRaf = undefined;
    }
    if (!engaged.value) {
      engaged.value = true;
      if (!options.disabled() && !target?.closest("textarea, button, input, [role='button']")) {
        requestAnimationFrame(() => {
          if (engaged.value && !options.disabled()) textareaRef.value?.focus();
        });
      }
    }
  }

  function onFocusIn() {
    if (blurRaf !== undefined) {
      cancelAnimationFrame(blurRaf);
      blurRaf = undefined;
    }
    engaged.value = true;
  }

  function onFocusOut(event: FocusEvent) {
    if (!engaged.value) return;
    const nextTarget = event.relatedTarget as HTMLElement | null;
    if (nextTarget && (composerRef.value?.contains(nextTarget) || nextTarget.closest(composerOverlaySelector))) return;
    if (blurRaf !== undefined) cancelAnimationFrame(blurRaf);
    blurRaf = requestAnimationFrame(() => {
      blurRaf = undefined;
      const activeEl = document.activeElement as HTMLElement | null;
      if (!activeEl || activeEl === document.body || activeEl === document.documentElement) return;
      if (composerRef.value?.contains(activeEl) || activeEl.closest(composerOverlaySelector)) return;
      if (hasDomExpandedPopover()) return;
      engaged.value = false;
    });
  }

  function onOutsidePointerDown(event: PointerEvent) {
    const target = event.target as HTMLElement | null;
    if (!target) return;
    if (composerRef.value?.contains(target) || target.closest(composerOverlaySelector)) return;
    options.onOutside?.();
    engaged.value = false;
    const activeEl = document.activeElement as HTMLElement | null;
    if (activeEl && composerRef.value?.contains(activeEl)) activeEl.blur();
  }

  onBeforeUnmount(() => {
    if (typeof window !== "undefined") window.removeEventListener("pointerdown", onOutsidePointerDown, true);
    if (blurRaf !== undefined) cancelAnimationFrame(blurRaf);
    if (overflowTimer !== undefined) clearTimeout(overflowTimer);
  });

  return { engaged, expanded, overflowVisible, expand, collapseIfIdle, onPointerDown, onFocusIn, onFocusOut };
}
