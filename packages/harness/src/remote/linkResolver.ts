import { harnessRemoteFileStatMax, type HarnessRemoteFileKind } from "@coda/contracts/harnessRemote";
import { findPathRuns, resolveAgainst } from "./terminalPaths";
import { findUrls, loopbackTarget } from "./terminalUrls";

// 一行文字里的链接：http(s) 网址直接算；像路径的片段经 `stat` 核实（相对路径依次接到各基准目录），只认真实存在的文件与目录。
// 远程终端（`terminalLinks.ts`）与中栏会话（`rows/textLinks.ts`）共用。

/** 核实后的路径目标。 */
export type PathTarget = {
  /** 绝对路径（服务端归一后）；本机会话为相对工程目录的路径。 */
  path: string;
  kind: "file" | "dir";
  line?: number;
  column?: number;
};

/** 网址目标；`local` 表示指向会话所在的机器，远程会话打开前要先转发端口。 */
export type UrlTarget = { kind: "url"; url: string; local: boolean };

export type LinkTarget = PathTarget | UrlTarget;

/** 一处链接；下标按 UTF-16，`end` 不含。 */
export type FoundLink = { start: number; end: number; target: LinkTarget };

export type LinkResolverOptions = {
  /** 相对路径的基准目录，按优先顺序（Agent 工作目录、窗格目录、起始目录）；为空时路径原样交给 `stat`。 */
  bases(): string[];
  /** 批量查询，结果与输入逐项对应；失败时抛错（不写缓存）。 */
  stat(paths: string[]): Promise<Array<{ path: string; kind?: HarnessRemoteFileKind }>>;
};

type Cached = { at: number; path: string; kind?: "file" | "dir" };

// 存在的结果缓存久一些；不存在的很快过期，刚写出的文件能尽快变成链接。
const foundTtlMs = 60_000;
const missingTtlMs = 8_000;
const cacheMax = 2000;

export const urlTarget = (url: string): UrlTarget => ({ kind: "url", url, local: Boolean(loopbackTarget(url)) });

export function createLinkResolver(options: LinkResolverOptions) {
  const cache = new Map<string, Cached>();
  const inflight = new Map<string, Promise<void>>();

  function fresh(key: string, missingMs = missingTtlMs) {
    const hit = cache.get(key);
    return hit && Date.now() - hit.at <= (hit.kind ? foundTtlMs : missingMs) ? hit : undefined;
  }

  function remember(key: string, value: Cached) {
    cache.delete(key);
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
  async function ensure(keys: string[], missingMs?: number) {
    const waits: Promise<void>[] = [];
    const missing: string[] = [];
    for (const key of new Set(keys)) {
      if (fresh(key, missingMs)) continue;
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

  const keysOf = (path: string, bases: string[]) =>
    path.startsWith("/") || path.startsWith("~") || !bases.length ? [path] : bases.map(base => resolveAgainst(base, path));

  function pathTries(text: string, joins: readonly number[]) {
    const bases = options.bases();
    return findPathRuns(text, joins).map(run => run.variants.map(variant => ({ variant, keys: keysOf(variant.path, bases) })));
  }

  const known = (keys: string[]) => keys.map(key => fresh(key)).find(item => item?.kind);

  /** 按已有的核实结果选出一行里的链接：网址优先；路径按片段顺序取第一个存在、且不与已选链接重叠的写法。 */
  function pick(text: string, joins: readonly number[] = []): FoundLink[] {
    const found: FoundLink[] = findUrls(text, joins).map(({ start, end, url }) => ({ start, end, target: urlTarget(url) }));
    for (const run of pathTries(text, joins)) {
      for (const { variant, keys } of run) {
        const hit = known(keys);
        if (!hit?.kind || found.some(item => variant.start < item.end && variant.end > item.start)) continue;
        found.push({ start: variant.start, end: variant.end, target: { path: hit.path, kind: hit.kind, line: variant.line, column: variant.column } });
        break;
      }
    }
    return found;
  }

  /** 核实这一行文字里的路径，之后 `pick` 即可同步取用。 */
  function load(text: string, joins: readonly number[] = []) {
    return ensure(pathTries(text, joins).flat().flatMap(item => item.keys));
  }

  /** 一次核实多处（屏幕上可见的行内代码与文件链接）：`missingMs` 内查过、不存在的不再查。 */
  function preload(texts: readonly string[], paths: readonly string[], missingMs: number) {
    const bases = options.bases();
    return ensure([
      ...texts.flatMap(text => pathTries(text, []).flat().flatMap(item => item.keys)),
      ...paths.flatMap(path => keysOf(path, bases)),
    ], missingMs);
  }

  /** 已知是路径的一处（涉及位置、附件、文件链接）：按已有结果给出目标。 */
  function peek(path: string, line?: number, column?: number): PathTarget | undefined {
    const hit = known(keysOf(path, options.bases()));
    return hit?.kind ? { path: hit.path, kind: hit.kind, line, column } : undefined;
  }

  /** 同上，没有结果时先去核实；不存在返回 `undefined`，查询失败抛错。 */
  async function resolve(path: string, line?: number, column?: number) {
    await ensure(keysOf(path, options.bases()));
    return peek(path, line, column);
  }

  return { pick, load, preload, peek, resolve };
}

export type LinkResolver = ReturnType<typeof createLinkResolver>;
