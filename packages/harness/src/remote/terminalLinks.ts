import type { IBufferCell, IBufferLine, IDisposable, ILink, Terminal } from "@xterm/xterm";
import { harnessRemoteFileStatMax, type HarnessRemoteFileKind } from "@coda/contracts/harnessRemote";
import { findPathRuns, resolveAgainst } from "./terminalPaths";
import { findUrls, loopbackTarget } from "./terminalUrls";

// 远程终端里的链接：http(s) 网址直接做成链接；像路径的片段悬停时经 `files/stat` 核实（相对路径依次接到终端的各个当前目录），
// 只给远端真实存在的文件或目录加下划线。都要按住 Ctrl（macOS 为 ⌘）点击才打开，单击仍是聚焦与选择。
// Claude Code、Codex 等 TUI 自己按宽度折行（不是终端的自动折行）：上一行正好写到最右一列时与下一行拼起来识别。

/** 核实后的路径目标。 */
export type PathTarget = {
  /** 远端绝对路径（服务端归一后）。 */
  path: string;
  kind: "file" | "dir";
  line?: number;
  column?: number;
};

/** 网址目标；`local` 表示指向远端本机，打开前要先转发端口。 */
export type UrlTarget = { kind: "url"; url: string; local: boolean };

export type LinkTarget = PathTarget | UrlTarget;

export type TerminalLinkOptions = {
  /** 相对路径的基准目录，按优先顺序（Agent 工作目录、窗格目录、起始目录）；为空时服务端按家目录解析。 */
  bases(): string[];
  /** 批量查询，结果与输入逐项对应；失败时抛错（本次悬停不出路径链接，也不写缓存）。 */
  stat(paths: string[]): Promise<Array<{ path: string; kind?: HarnessRemoteFileKind }>>;
  open(target: LinkTarget): void;
  hover(target: LinkTarget, event: MouseEvent): void;
  leave(): void;
};

type Cached = { at: number; path: string; kind?: "file" | "dir" };

// 存在的结果缓存久一些；不存在的很快过期，刚写出的文件能尽快变成链接。
const foundTtlMs = 60_000;
const missingTtlMs = 8_000;
const cacheMax = 2000;
// 一个逻辑行最多拼接的行数（终端自动折行与 CLI 折行合计），以及其中 CLI 折行向上、向下各自最多拼几行。
const joinedRowsMax = 24;
const hardRowsMax = 8;

type Cell = { x: number; y: number; width: number };
type Span = { start: number; end: number };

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

const overlaps = (taken: Span[], span: Span) => taken.some(item => span.start < item.end && span.end > item.start);

export function installTerminalLinks(term: Terminal, options: TerminalLinkOptions): IDisposable {
  const cache = new Map<string, Cached>();
  const inflight = new Map<string, Promise<void>>();

  function fresh(key: string) {
    const hit = cache.get(key);
    if (!hit) return undefined;
    if (Date.now() - hit.at > (hit.kind ? foundTtlMs : missingTtlMs)) {
      cache.delete(key);
      return undefined;
    }
    return hit;
  }

  function remember(key: string, value: Cached) {
    if (cache.size >= cacheMax) cache.delete(cache.keys().next().value as string);
    cache.set(key, value);
  }

  async function fetchChunk(paths: string[]) {
    const items = await options.stat(paths);
    const now = Date.now();
    paths.forEach((key, index) => {
      const item = items[index];
      const kind = item?.kind === "file" || item?.kind === "dir" ? item.kind : undefined;
      remember(key, { at: now, path: item?.path ?? key, kind });
    });
  }

  /** 查询未缓存的路径（同一路径并发只发一次）；失败的不缓存。 */
  async function ensure(keys: string[]) {
    const waits: Promise<void>[] = [];
    const missing: string[] = [];
    for (const key of new Set(keys)) {
      if (fresh(key)) continue;
      const pending = inflight.get(key);
      if (pending) waits.push(pending);
      else missing.push(key);
    }
    for (let from = 0; from < missing.length; from += harnessRemoteFileStatMax) {
      const chunk = missing.slice(from, from + harnessRemoteFileStatMax);
      const task = fetchChunk(chunk).finally(() => { for (const key of chunk) inflight.delete(key); });
      for (const key of chunk) inflight.set(key, task);
      waits.push(task);
    }
    await Promise.all(waits);
  }

  /** 逻辑行里的路径链接：按片段顺序取第一个存在且不与已选链接重叠的写法；查询失败时没有路径链接。 */
  async function pathLinks(text: string, joins: number[], taken: Span[]) {
    const runs = findPathRuns(text, joins);
    if (!runs.length) return [];
    const bases = options.bases();
    const tries = runs.map(run => run.variants.map(variant => ({
      variant,
      keys: variant.path.startsWith("/") || variant.path.startsWith("~") || !bases.length ? [variant.path] : bases.map(base => resolveAgainst(base, variant.path)),
    })));
    try {
      await ensure(tries.flat().flatMap(item => item.keys));
    } catch {
      return [];
    }
    const chosen: Array<Span & { target: PathTarget }> = [];
    for (const run of tries) {
      for (const { variant, keys } of run) {
        const hit = keys.map(key => cache.get(key)).find(item => item?.kind);
        if (!hit?.kind || overlaps(taken, variant)) continue;
        chosen.push({ start: variant.start, end: variant.end, target: { path: hit.path, kind: hit.kind, line: variant.line, column: variant.column } });
        taken.push(variant);
        break;
      }
    }
    return chosen;
  }

  async function linksFor(row: number): Promise<ILink[] | undefined> {
    const { text, cells, joins } = logicalLine(term, row);
    const taken: Span[] = [];
    const found: Array<Span & { target: LinkTarget }> = [];
    for (const match of findUrls(text, joins)) {
      found.push({ start: match.start, end: match.end, target: { kind: "url", url: match.url, local: Boolean(loopbackTarget(match.url)) } });
      taken.push(match);
    }
    found.push(...await pathLinks(text, joins, taken));
    const links: ILink[] = [];
    for (const item of found) {
      const first = cells[item.start];
      const last = cells[item.end - 1];
      if (!first || !last || first.y > row || last.y < row) continue;
      const target = item.target;
      links.push({
        range: { start: { x: first.x + 1, y: first.y + 1 }, end: { x: last.x + last.width, y: last.y + 1 } },
        text: text.slice(item.start, item.end),
        activate(event) {
          if (!event.ctrlKey && !event.metaKey) return;
          event.preventDefault();
          options.open(target);
        },
        hover: event => options.hover(target, event),
        leave: () => options.leave(),
      });
    }
    return links.length ? links : undefined;
  }

  return term.registerLinkProvider({
    provideLinks(bufferLineNumber, callback) {
      linksFor(bufferLineNumber - 1).then(callback, () => callback(undefined));
    },
  });
}
