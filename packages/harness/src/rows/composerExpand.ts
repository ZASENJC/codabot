// 中栏底部输入浮岛的展开 / 收起（与 Coda Harness `messageInput.harnessSurface` 一致）：点进或聚焦即展开，有草稿、弹层开着或
// 正在拖入附件时保持展开，焦点与指针都离开浮岛（含它挂在 body 下的弹层）后收起；展开动画走完再放开工具栏的溢出，弹层才不被裁掉。
// agy（acp）与 Claude Code（cc）两个内核共用，样式见 `composerStyle.scss`。
import { computed, nextTick, onBeforeUnmount, ref, watch, type Ref } from "vue";

/** 浮岛弹出的、挂在 body 下的弹层：在里面点选或聚焦不算离开浮岛。 */
export const composerOverlaySelector =
  ".popoverSurface, .dropdownMenuSurface, .thinkingSliderPopper, .selectPopper, .modalDialogOverlay, .modalDialogPanel, [data-coda-floating-surface]";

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

  return { engaged, expanded, overflowVisible, expand, onPointerDown, onFocusIn, onFocusOut };
}
