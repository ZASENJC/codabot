// 中栏会话里鼠标处的文字（只看页面，不访问文件）：取出所在的一段连续文字，供识别其中的路径与网址；识别结果按下标换回页面上的范围。

/** 鼠标前后各取这么多字：路径与网址里没有空白，再长的行也只看这一段。 */
const reach = 300;
/** 空白之后再带一小段，认得 `File "a.py", line 12`。 */
const suffixReach = 24;

export type TextSpot = {
  text: string;
  /** 鼠标在 `text` 里的位置。 */
  at: number;
  rangeOf(start: number, end: number): Range;
};

type Piece = { node: Text; from: number; text: string };

function caretAt(x: number, y: number) {
  const position = document.caretPositionFromPoint?.(x, y);
  const range = position ? undefined : document.caretRangeFromPoint?.(x, y);
  const node = position?.offsetNode ?? range?.startContainer;
  return node instanceof Text ? { node, offset: position?.offset ?? range?.startOffset ?? 0 } : undefined;
}

// 行内代码自成一段；其余以所在的块为界，块里按语法着色拆开的文字连起来算。
function segmentOf(node: Text) {
  const code = node.parentElement?.closest("code");
  if (code && !code.closest("pre")) return code;
  let element = node.parentElement;
  while (element && getComputedStyle(element).display.startsWith("inline")) element = element.parentElement;
  return element;
}

/** 从鼠标处向前或向后收集同一段、同一行的文字。 */
function gather(segment: Element, start: Text, offset: number, forward: boolean) {
  const walker = document.createTreeWalker(segment, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
  walker.currentNode = start;
  const pieces: Piece[] = [];
  let room = reach;
  for (let node: Node | null = start; node && room > 0 && node.nodeName !== "BR"; node = forward ? walker.nextNode() : walker.previousNode()) {
    if (!(node instanceof Text)) continue;
    if (node !== start && segmentOf(node) !== segment) break;
    const from = node === start ? offset : forward ? 0 : node.data.length;
    const near = forward ? node.data.slice(from, from + room) : node.data.slice(Math.max(0, from - room), from);
    const wrap = forward ? near.indexOf("\n") : near.lastIndexOf("\n");
    const text = wrap < 0 ? near : forward ? near.slice(0, wrap) : near.slice(wrap + 1);
    pieces.push({ node, from: forward ? from : from - text.length, text });
    if (wrap >= 0) break;
    room -= near.length;
  }
  return forward ? pieces : pieces.reverse();
}

export function textAt(x: number, y: number): TextSpot | undefined {
  const caret = caretAt(x, y);
  const segment = caret && segmentOf(caret.node);
  if (!segment) return undefined;
  const before = gather(segment, caret.node, caret.offset, false);
  const pieces = [...before, ...gather(segment, caret.node, caret.offset, true)];
  const whole = pieces.map(piece => piece.text).join("");
  const here = before.reduce((sum, piece) => sum + piece.text.length, 0);
  const from = whole.slice(0, here).search(/\S*$/u);
  const gap = whole.slice(here).search(/\s/u);
  const text = whole.slice(from, gap < 0 ? undefined : here + gap + suffixReach);
  if (!text.trim()) return undefined;

  /** `text` 里第 `index` 个字所在的节点与位置。 */
  function pointOf(index: number) {
    let rest = from + index;
    for (const piece of pieces) {
      if (rest < piece.text.length) return { node: piece.node, offset: piece.from + rest };
      rest -= piece.text.length;
    }
    return { node: caret!.node, offset: caret!.offset };
  }

  return {
    text,
    at: here - from,
    rangeOf(start, end) {
      const range = document.createRange();
      const first = pointOf(start);
      const last = pointOf(end - 1);
      range.setStart(first.node, first.offset);
      range.setEnd(last.node, last.offset + 1);
      return range;
    },
  };
}

/** 元素里按下标的一段文字。 */
export function rangeWithin(element: Element, start: number, end: number) {
  const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
  const range = document.createRange();
  range.selectNodeContents(element);
  let from = 0;
  for (let node = walker.nextNode() as Text | null; node; node = walker.nextNode() as Text | null) {
    const to = from + node.data.length;
    if (from <= start && start < to) range.setStart(node, start - from);
    if (from < end && end <= to) range.setEnd(node, end - from);
    from = to;
  }
  return range;
}

/** 给页面上的若干段文字统一加样式（`::highlight(name)`），不改动消息节点；浏览器不支持时不显示，不影响点击。 */
export function paintRanges(name: string, ranges: readonly AbstractRange[]) {
  if (typeof Highlight === "undefined" || !CSS.highlights) return;
  if (ranges.length) CSS.highlights.set(name, new Highlight(...ranges));
  else CSS.highlights.delete(name);
}
