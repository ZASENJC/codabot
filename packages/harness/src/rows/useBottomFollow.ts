import { nextTick, onBeforeUnmount, ref, watch, type Ref } from "vue";

// 对话消息流的贴底跟随与视口底缘锚定（本机 ACP 与远程 TUI 共用）：
// - 点进或切换会话、内容加载完成时默认滚到最底展示最新消息，并在短窗口内屏蔽布局变化导致的误判；
// - 停在底部附近时，回复流式输出、代码块 / 图片撑高、任务条或输入浮岛高度变化都自动贴底；
// - 输入长文、展开浮岛或添加引用 / 附件使输入框增高时，即使不在贴底态也保持底缘随输入框顶部上移（回落时同步回退），避免底部内容被遮挡；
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
  let lastClientHeight = 0;
  let settling = false;
  let settleTimer: ReturnType<typeof setTimeout> | undefined;
  let rafId = 0;

  function scrollToEnd() {
    const el = options.scrollRef.value;
    if (!el || !options.contentRef.value) return;
    el.scrollTop = el.scrollHeight;
    lastTop = el.scrollTop;
    if (el.clientHeight > 0) lastClientHeight = el.clientHeight;
  }

  function syncViewportHeight() {
    const el = options.scrollRef.value;
    if (!el) return false;
    const nextHeight = el.clientHeight;
    if (nextHeight <= 0) {
      lastClientHeight = 0;
      return false;
    }
    const prevHeight = lastClientHeight;
    lastClientHeight = nextHeight;
    if (prevHeight <= 0 || Math.abs(nextHeight - prevHeight) < 0.5) return false;
    if (following.value) {
      scrollToEnd();
      return true;
    }
    const maxTop = Math.max(el.scrollHeight - nextHeight, 0);
    const target = Math.max(0, Math.min(maxTop, lastTop + (prevHeight - nextHeight)));
    if (Math.abs(el.scrollTop - target) > 0.5) {
      el.scrollTop = target;
    }
    lastTop = el.scrollTop;
    return true;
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
    if (!el || !options.contentRef.value || el.clientHeight <= 0) return;
    if (settling) {
      if (following.value) scrollToEnd();
      else {
        lastTop = el.scrollTop;
        lastClientHeight = el.clientHeight;
      }
      return;
    }
    if (syncViewportHeight()) return;
    if (Math.abs(el.scrollTop - lastTop) < 0.5) return;
    const gap = el.scrollHeight - el.clientHeight - el.scrollTop;
    if (el.scrollTop < lastTop - 0.5 && gap > 1) following.value = false;
    else if (gap <= followGap) following.value = true;
    lastTop = el.scrollTop;
    if (!following.value && el.scrollTop < topThreshold) options.onReachTop?.();
  }

  const lastObservedHeights = new WeakMap<Element, number>();
  const observer = typeof ResizeObserver !== "undefined"
    ? new ResizeObserver(entries => {
        // 仅高度变化时才同步视口与贴底：纯水平拖拽（行未换行或宽屏阅读列不变）跳过 scrollHeight 读取与 scrollTop 写入。
        let heightChanged = false;
        for (const entry of entries) {
          const nextHeight = entry.borderBoxSize?.[0]?.blockSize ?? entry.contentRect.height;
          const prevHeight = lastObservedHeights.get(entry.target);
          lastObservedHeights.set(entry.target, nextHeight);
          if (prevHeight === undefined || Math.abs(nextHeight - prevHeight) >= 0.5) {
            heightChanged = true;
          }
        }
        if (!heightChanged || !options.contentRef.value) return;
        if (syncViewportHeight()) return;
        if (following.value) scrollToEnd();
      })
    : undefined;

  watch(
    [options.scrollRef, options.contentRef],
    ([viewport, messages]) => {
      observer?.disconnect();
      if (!viewport) return;
      // 新会话显示的是配置和历史入口，不能被消息贴底逻辑卷走。
      if (!messages) {
        viewport.scrollTop = 0;
        lastTop = 0;
        lastClientHeight = 0;
        following.value = true;
        return;
      }
      observer?.observe(viewport);
      observer?.observe(messages);
    },
    { immediate: true },
  );

  watch(
    options.scrollRef,
    (el, _prev, onCleanup) => {
      if (!el) {
        lastClientHeight = 0;
        return;
      }
      lastTop = el.scrollTop;
      lastClientHeight = el.clientHeight > 0 ? el.clientHeight : 0;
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
