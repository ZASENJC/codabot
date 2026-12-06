import type { IBufferCell, IDisposable, ILink, Terminal } from "@xterm/xterm";
import { harnessRemoteFileStatMax, type HarnessRemoteFileKind } from "@coda/contracts/harnessRemote";
import { findPathRuns, resolveAgainst } from "./terminalPaths";

// 远程终端里的文件路径链接：悬停时把像路径的片段经 `files/stat` 核实（相对路径依次接到终端的各个当前目录），
// 只给远端真实存在的文件或目录加下划线；按住 Ctrl（macOS 为 ⌘）点击才打开，单击仍是聚焦与选择。

/** 核实后的链接目标。 */
export type PathTarget = {
  /** 远端绝对路径（服务端归一后）。 */
  path: string;
  kind: "file" | "dir";
  line?: number;
  column?: number;
};

export type PathLinkOptions = {
  /** 相对路径的基准目录，按优先顺序（Agent 工作目录、窗格目录、起始目录）；为空时服务端按家目录解析。 */
  bases(): string[];
  /** 批量查询，结果与输入逐项对应；失败时抛错（本次悬停不出链接，也不写缓存）。 */
  stat(paths: string[]): Promise<Array<{ path: string; kind?: HarnessRemoteFileKind }>>;
  open(target: PathTarget): void;
  hover(target: PathTarget, event: MouseEvent): void;
  leave(): void;
};

type Cached = { at: number; path: string; kind?: "file" | "dir" };

// 存在的结果缓存久一些；不存在的很快过期，刚写出的文件能尽快变成链接。
const foundTtlMs = 60_000;
const missingTtlMs = 8_000;
const cacheMax = 2000;
// 一个逻辑行（含自动折行）最多拼接的行数。
const wrappedRowsMax = 24;

type Cell = { x: number; y: number; width: number };

/** 拼出 `row` 所在的逻辑行（向上向下合并自动折行），并记下每个 UTF-16 码元对应的格子，宽字符按两格计。 */
function logicalLine(term: Terminal, row: number) {
  const buffer = term.buffer.active;
  let top = row;
  while (top > 0 && row - top < wrappedRowsMax && buffer.getLine(top)?.isWrapped) top -= 1;
  let bottom = row;
  while (bottom - top < wrappedRowsMax && buffer.getLine(bottom + 1)?.isWrapped) bottom += 1;
  let text = "";
  const cells: Cell[] = [];
  let cell: IBufferCell | undefined;
  for (let y = top; y <= bottom; y += 1) {
    const line = buffer.getLine(y);
    if (!line) break;
    for (let x = 0; x < line.length; x += 1) {
      cell = line.getCell(x, cell);
      if (!cell) break;
      const width = cell.getWidth();
      if (width === 0) continue;
      const chars = cell.getChars() || " ";
      for (let index = 0; index < chars.length; index += 1) cells.push({ x, y, width });
      text += chars;
    }
  }
  return { text, cells };
}

export function installPathLinks(term: Terminal, options: PathLinkOptions): IDisposable {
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

  async function linksFor(row: number): Promise<ILink[] | undefined> {
    const { text, cells } = logicalLine(term, row);
    const runs = findPathRuns(text);
    if (!runs.length) return undefined;
    const bases = options.bases();
    const tries = runs.map(run => run.variants.map(variant => ({
      variant,
      keys: variant.path.startsWith("/") || variant.path.startsWith("~") || !bases.length ? [variant.path] : bases.map(base => resolveAgainst(base, variant.path)),
    })));
    await ensure(tries.flat().flatMap(item => item.keys));
    const links: ILink[] = [];
    for (const run of tries) {
      let chosen: { target: PathTarget; start: number; end: number } | undefined;
      for (const { variant, keys } of run) {
        const hit = keys.map(key => cache.get(key)).find(item => item?.kind);
        if (!hit?.kind) continue;
        chosen = { target: { path: hit.path, kind: hit.kind, line: variant.line, column: variant.column }, start: variant.start, end: variant.end };
        break;
      }
      if (!chosen) continue;
      const first = cells[chosen.start];
      const last = cells[chosen.end - 1];
      if (!first || !last || first.y > row || last.y < row) continue;
      const target = chosen.target;
      links.push({
        range: { start: { x: first.x + 1, y: first.y + 1 }, end: { x: last.x + last.width, y: last.y + 1 } },
        text: text.slice(chosen.start, chosen.end),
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
