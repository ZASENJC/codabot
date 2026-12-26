import type { IBufferCell, IBufferLine, IDisposable, ILink, Terminal } from "@xterm/xterm";
import { createLinkResolver, type LinkResolverOptions, type LinkTarget } from "./linkResolver";
import { withOpenKey } from "./terminalKeys";

// 远程终端里的链接：网址与核实过的远端路径（识别与核实见 `linkResolver.ts`）悬停时加下划线，
// 都要按住 Ctrl（macOS 为 ⌘）点击才打开，单击仍是聚焦与选择。
// Claude Code、Codex 等 TUI 自己按宽度折行（不是终端的自动折行）：上一行正好写到最右一列时与下一行拼起来识别。
// 这些 TUI 还会接管鼠标（把点击当作自己的事件，收到后重绘，xterm 当前悬停的链接随之被清掉）：所以 Ctrl / ⌘ 按下时
// 先在捕获阶段按缓存同步查出点中的链接，查到就直接打开，并把这次按下、松开与点击整个拦下，不再交给 xterm 与远端程序。

export type TerminalLinkOptions = LinkResolverOptions & {
  open(target: LinkTarget): void;
  /** 终端的外层容器（xterm 挂载处）：在它上面以捕获阶段拦截 Ctrl / ⌘ 点击。 */
  host: HTMLElement;
  hover(target: LinkTarget, event: MouseEvent): void;
  leave(): void;
};

// 一个逻辑行最多拼接的行数（终端自动折行与 CLI 折行合计），以及其中 CLI 折行向上、向下各自最多拼几行。
const joinedRowsMax = 24;
const hardRowsMax = 8;

type Cell = { x: number; y: number; width: number };

/** 该行最后一个非空格子的右边界（列数，按宽字符占两格计）；空行为 0。 */
function rowEnd(line: IBufferLine | undefined, cell?: IBufferCell) {
  if (!line) return 0;
  for (let x = line.length - 1; x >= 0; x -= 1) {
    const current = line.getCell(x, cell);
    if (!current || current.getWidth() === 0) continue;
    const chars = current.getChars();
    if (chars && chars !== " ") return x + current.getWidth();
  }
  return 0;
}

/**
 * 拼出 `row` 所在的逻辑行：终端自动折行（`isWrapped`）原样相接；上一行写到最右一列、下一行又不是自动折行时，
 * 视为 CLI 自己折的行，去掉续行开头的缩进后相接，并记下拼接点（`joins`）。同时记下每个 UTF-16 码元对应的格子。
 */
function logicalLine(term: Terminal, row: number) {
  const buffer = term.buffer.active;
  const reachesEdge = (y: number) => y >= 0 && rowEnd(buffer.getLine(y)) >= term.cols;
  let top = row;
  let hardUp = 0;
  while (top > 0 && row - top < joinedRowsMax) {
    if (buffer.getLine(top)?.isWrapped) top -= 1;
    else if (hardUp < hardRowsMax && reachesEdge(top - 1)) {
      top -= 1;
      hardUp += 1;
    } else break;
  }
  let bottom = row;
  let hardDown = 0;
  while (bottom - top < joinedRowsMax) {
    const next = buffer.getLine(bottom + 1);
    if (!next) break;
    if (next.isWrapped) bottom += 1;
    else if (hardDown < hardRowsMax && reachesEdge(bottom)) {
      bottom += 1;
      hardDown += 1;
    } else break;
  }
  let text = "";
  const cells: Cell[] = [];
  const joins: number[] = [];
  let cell: IBufferCell | undefined;
  for (let y = top; y <= bottom; y += 1) {
    const line = buffer.getLine(y);
    if (!line) break;
    const hardJoin = y > top && !line.isWrapped;
    if (hardJoin) joins.push(text.length);
    let indent = hardJoin;
    for (let x = 0; x < line.length; x += 1) {
      cell = line.getCell(x, cell);
      if (!cell) break;
      const width = cell.getWidth();
      if (width === 0) continue;
      const chars = cell.getChars() || " ";
      if (indent && chars === " ") continue;
      indent = false;
      for (let index = 0; index < chars.length; index += 1) cells.push({ x, y, width });
      text += chars;
    }
  }
  return { text, cells, joins };
}

export function installTerminalLinks(term: Terminal, options: TerminalLinkOptions): IDisposable {
  const resolver = createLinkResolver(options);

  async function linksFor(row: number): Promise<ILink[] | undefined> {
    const { text, cells, joins } = logicalLine(term, row);
    // 查询失败时只是没有新的路径链接，网址照常
    await resolver.load(text, joins).catch(() => {});
    const links: ILink[] = [];
    for (const item of resolver.pick(text, joins)) {
      const first = cells[item.start];
      const last = cells[item.end - 1];
      if (!first || !last || first.y > row || last.y < row) continue;
      const target = item.target;
      links.push({
        range: { start: { x: first.x + 1, y: first.y + 1 }, end: { x: last.x + last.width, y: last.y + 1 } },
        text: text.slice(item.start, item.end),
        activate(event) {
          if (!withOpenKey(event)) return;
          event.preventDefault();
          options.open(target);
        },
        hover: event => options.hover(target, event),
        leave: () => options.leave(),
      });
    }
    return links.length ? links : undefined;
  }

  /** 鼠标所在的缓冲区格子（0 起）；不在画面上时为空。 */
  function cellAt(event: MouseEvent) {
    const screen = term.element?.querySelector(".xterm-screen");
    const rect = screen?.getBoundingClientRect();
    if (!rect?.width || !rect.height) return undefined;
    const x = Math.floor((event.clientX - rect.left) / (rect.width / term.cols));
    const y = Math.floor((event.clientY - rect.top) / (rect.height / term.rows));
    if (x < 0 || y < 0 || x >= term.cols || y >= term.rows) return undefined;
    return { x, y: y + term.buffer.active.viewportY };
  }

  /** 同步查出某格上的链接（只用缓存，悬停时已经查过）。 */
  function linkAt(x: number, y: number) {
    const { text, cells, joins } = logicalLine(term, y);
    const at = (cell: Cell) => cell.y * term.cols + cell.x;
    const here = y * term.cols + x;
    return resolver.pick(text, joins).find(item => {
      const first = cells[item.start];
      const last = cells[item.end - 1];
      return first && last && at(first) <= here && here < at(last) + last.width;
    })?.target;
  }

  let swallowUntil = 0;
  const stop = (event: Event) => {
    event.preventDefault();
    event.stopPropagation();
  };
  function onDown(event: MouseEvent) {
    if (event.button !== 0 || !withOpenKey(event)) return;
    const cell = cellAt(event);
    const target = cell && linkAt(cell.x, cell.y);
    if (!target) return;
    stop(event);
    swallowUntil = Date.now() + 1500;
    options.open(target);
  }
  function onUpOrClick(event: MouseEvent) {
    if (event.button !== 0 || Date.now() > swallowUntil) return;
    stop(event);
    if (event.type === "click") swallowUntil = 0;
  }
  options.host.addEventListener("mousedown", onDown, true);
  options.host.addEventListener("mouseup", onUpOrClick, true);
  options.host.addEventListener("click", onUpOrClick, true);

  const provider = term.registerLinkProvider({
    provideLinks(bufferLineNumber, callback) {
      linksFor(bufferLineNumber - 1).then(callback, () => callback(undefined));
    },
  });
  return {
    dispose() {
      provider.dispose();
      options.host.removeEventListener("mousedown", onDown, true);
      options.host.removeEventListener("mouseup", onUpOrClick, true);
      options.host.removeEventListener("click", onUpOrClick, true);
    },
  };
}
