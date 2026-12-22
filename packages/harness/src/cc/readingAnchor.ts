import { onBeforeUnmount, watch, type Ref } from "vue";

// 上翻阅读时保持位置：往前插入一页时按到底部的距离还原；WebKit 没有滚动锚定，行又用了 `content-visibility`（滚近才量出
// 真实高度），上方的行长高时按首个可见消息把视口补回来。浏览器自带滚动锚定时后一步交给浏览器。
export function useReadingAnchor(options: {
  scrollRef: Ref<HTMLElement | undefined>;
  contentRef: Ref<HTMLElement | undefined>;
  following: Ref<boolean>;
}) {
  // `offset` 是消息在内容里的位置，与滚动无关：它变了就是上方内容的高度变了。
  let anchor: { el: Element; offset: number } | undefined;

  function browserAnchors(viewport: HTMLElement): boolean {
    return (getComputedStyle(viewport) as CSSStyleDeclaration & { overflowAnchor?: string }).overflowAnchor === "auto";
  }

  /** 记下首个已渲染的可见消息；还没渲染的行高度是占位值，长高时不能拿它当基准。 */
  function capture() {
    anchor = undefined;
    const viewport = options.scrollRef.value;
    const content = options.contentRef.value;
    if (!viewport || !content || options.following.value || browserAnchors(viewport)) return;
    const { top, bottom } = viewport.getBoundingClientRect();
    const rows = content.querySelectorAll(":scope > .convMsg");
    let low = 0;
    let high = rows.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (rows[middle]!.getBoundingClientRect().bottom > top) high = middle;
      else low = middle + 1;
    }
    for (let index = low; index < rows.length; index += 1) {
      const el = rows[index]!;
      const rowTop = el.getBoundingClientRect().top;
      if (rowTop >= bottom) break;
      if (el.firstElementChild?.checkVisibility?.({ contentVisibilityAuto: true }) === false) continue;
      anchor = { el, offset: rowTop - top + viewport.scrollTop };
      break;
    }
  }

  function compensate() {
    const viewport = options.scrollRef.value;
    if (!viewport || !anchor?.el.isConnected || options.following.value) return;
    const offset = anchor.el.getBoundingClientRect().top - viewport.getBoundingClientRect().top + viewport.scrollTop;
    const shift = offset - anchor.offset;
    anchor.offset = offset;
    if (Math.abs(shift) >= 0.5) viewport.scrollTop += shift;
  }

  function onScroll() {
    // WebKit 里行长高后可能先来滚动事件、后来尺寸通知：先补回再换基准
    compensate();
    capture();
  }

  /** 插入更早的消息前调用；返回的函数在 DOM 更新后调用，把视口移回原来的内容。 */
  function holdForInsert(): () => void {
    const viewport = options.scrollRef.value;
    if (!viewport || options.following.value) return () => {};
    compensate();
    anchor = undefined;
    const fromEnd = viewport.scrollHeight - viewport.scrollTop;
    return () => {
      viewport.scrollTop = viewport.scrollHeight - fromEnd;
      capture();
    };
  }

  const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(compensate) : undefined;

  watch(
    options.contentRef,
    content => {
      observer?.disconnect();
      anchor = undefined;
      if (content) observer?.observe(content);
    },
    { immediate: true },
  );
  onBeforeUnmount(() => observer?.disconnect());

  return { onScroll, holdForInsert };
}
