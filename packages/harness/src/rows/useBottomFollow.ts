import { nextTick, onBeforeUnmount, ref, watch, type Ref } from "vue";

// 对话消息流的贴底跟随（本机 ACP 与远程 TUI 共用）：
// - 点进或切换会话、内容加载完成时默认滚到最底展示最新消息，并在短窗口内屏蔽布局变化导致的误判；
// - 停在底部附近时，回复流式输出、代码块 / 图片撑高、任务条或输入浮岛高度变化都自动贴底；
// - 主人向上滚动（滚轮、触控、滚动条拖动或键盘上翻）立即解除跟随，滚回底部附近恢复跟随。
export function useBottomFollow(options: {
  scrollRef: Ref<HTMLElement | undefined>;
  contentRef: Ref<HTMLElement | undefined>;
  onReachTop?: () => void;
}) {
  const followGap = 48;
  const topThreshold = 40;
  const settleWindowMs = 180;
  const following = ref(true);

  let lastTop = 0;
  let settling = false;
  let settleTimer: ReturnType<typeof setTimeout> | undefined;
  let rafId = 0;

  function scrollToEnd() {
    const el = options.scrollRef.value;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
    lastTop = el.scrollTop;
  }

  function endSettle() {
    settling = false;
    if (settleTimer !== undefined) {
      clearTimeout(settleTimer);
      settleTimer = undefined;
    }
  }

  function pinToBottom() {
    following.value = true;
    settling = true;
    if (settleTimer !== undefined) clearTimeout(settleTimer);
    settleTimer = setTimeout(() => {
      settling = false;
      settleTimer = undefined;
    }, settleWindowMs);
    scrollToEnd();
    void nextTick(() => {
      if (!following.value) return;
      scrollToEnd();
      if (rafId) cancelAnimationFrame(rafId);
      rafId = requestAnimationFrame(() => {
        rafId = 0;
        if (following.value) scrollToEnd();
      });
    });
  }

  function onWheel(event: WheelEvent) {
    if (event.deltaY < 0) endSettle();
  }

  function onTouchMove() {
    endSettle();
  }

  function onPointerDown(event: PointerEvent) {
    const el = options.scrollRef.value;
    if (!el || event.target !== el) return;
    const rect = el.getBoundingClientRect();
    if (event.clientX >= rect.right - 18) endSettle();
  }

  function onKeydown(event: KeyboardEvent) {
    if (event.key === "ArrowUp" || event.key === "PageUp" || event.key === "Home") endSettle();
  }

  function onScroll() {
    const el = options.scrollRef.value;
    if (!el) return;
    if (settling) {
      if (following.value) scrollToEnd();
      return;
    }
    const gap = el.scrollHeight - el.clientHeight - el.scrollTop;
    if (el.scrollTop < lastTop - 0.5 && gap > 1) following.value = false;
    else if (gap <= followGap) following.value = true;
    lastTop = el.scrollTop;
    if (!following.value && el.scrollTop < topThreshold) options.onReachTop?.();
  }

  const observer = typeof ResizeObserver !== "undefined"
    ? new ResizeObserver(() => {
        if (following.value) scrollToEnd();
      })
    : undefined;

  watch(
    [options.scrollRef, options.contentRef],
    elements => {
      observer?.disconnect();
      for (const el of elements) if (el) observer?.observe(el);
    },
    { immediate: true },
  );

  watch(
    options.scrollRef,
    (el, _prev, onCleanup) => {
      if (!el) return;
      el.addEventListener("wheel", onWheel, { passive: true });
      el.addEventListener("touchmove", onTouchMove, { passive: true });
      el.addEventListener("pointerdown", onPointerDown, { passive: true });
      el.addEventListener("keydown", onKeydown, { passive: true });
      onCleanup(() => {
        el.removeEventListener("wheel", onWheel);
        el.removeEventListener("touchmove", onTouchMove);
        el.removeEventListener("pointerdown", onPointerDown);
        el.removeEventListener("keydown", onKeydown);
      });
    },
    { immediate: true },
  );

  onBeforeUnmount(() => {
    endSettle();
    if (rafId) cancelAnimationFrame(rafId);
    observer?.disconnect();
  });

  return { following, scrollToEnd, pinToBottom, onScroll };
}
