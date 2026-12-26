// 远程终端输出里的网址与 OSC 8 链接（纯文本层）：找出 http(s) 网址、判断是否指向远端本机（需要先转发端口），
// 以及把 `file://`、`vscode://file/…` 一类编辑器链接解析成远端文件路径。

/** 一处网址；下标按 UTF-16，`end` 不含。 */
export type UrlMatch = { start: number; end: number; url: string };

// RFC 3986 允许的字符加 `%`；不含引号、反引号、尖括号与非 ASCII 字符（中文标点与正文会截断网址）。
const urlPattern = /\bhttps?:\/\/[A-Za-z0-9\-._~:/?#[\]@!$&()*+,;=%]+/gu;
// 只用来排除路径识别的任意协议网址（`ssh://`、`file://` 等）。
const anySchemePattern = /[a-z][a-z0-9+.-]*:\/\/[^\s"'<>`\u{80}-\u{10ffff}]+/giu;
// 跨过 CLI 自己折断的行时，续行开头的片段要像网址的后半段（有 `/`、`?`、`=`、`&`、`%`、`#` 或数字），
// 否则视为网址正好写到行尾、下一行是正文。
const urlTailLike = /[/?=&%#\d]/u;

function count(text: string, char: string) {
  let total = 0;
  for (const item of text) if (item === char) total += 1;
  return total;
}

/** 去掉网址末尾的句读与不成对的右括号。 */
export function trimUrl(url: string) {
  let end = url.length;
  while (end > 0) {
    const last = url[end - 1]!;
    const head = url.slice(0, end);
    if (".,;:!?*'".includes(last)) end -= 1;
    else if (last === ")" && count(head, ")") > count(head, "(")) end -= 1;
    else if (last === "]" && count(head, "]") > count(head, "[")) end -= 1;
    else break;
  }
  return url.slice(0, end);
}

/** 找出一行文字里的 http(s) 网址；`joins` 为拼接 CLI 折断行的位置，网址跨过它时按续行是否像网址决定截断。 */
export function findUrls(text: string, joins: readonly number[] = []): UrlMatch[] {
  const found: UrlMatch[] = [];
  for (const match of text.matchAll(urlPattern)) {
    const start = match.index;
    let raw = match[0];
    for (const join of joins) {
      if (join <= start || join >= start + raw.length) continue;
      const tail = raw.slice(join - start).split(/\s/u)[0] ?? "";
      if (!urlTailLike.test(tail)) {
        raw = raw.slice(0, join - start);
        break;
      }
    }
    const url = trimUrl(raw);
    if (/^https?:\/\/[A-Za-z0-9[]/u.test(url)) found.push({ start, end: start + url.length, url });
  }
  return found;
}

/** 任意协议网址所占的范围（路径识别据此跳过）。 */
export function schemeSpans(text: string) {
  return [...text.matchAll(anySchemePattern)].map(match => [match.index, match.index + match[0].length] as const);
}

const loopbackNames = new Set(["localhost", "0.0.0.0", "[::1]", "[::]"]);

/** 指向远端本机（回环或任意地址）的网址：返回要转发的远端端口与地址；其他网址返回 `null`。 */
export function loopbackTarget(url: string): { remotePort: number; remoteHost?: string } | null {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return null;
  }
  const host = parsed.hostname.toLowerCase();
  if (!loopbackNames.has(host) && !/^127\.\d+\.\d+\.\d+$/u.test(host) && !host.endsWith(".localhost")) return null;
  const remotePort = Number(parsed.port || (parsed.protocol === "https:" ? 443 : 80));
  return host === "[::1]" ? { remotePort, remoteHost: "::1" } : { remotePort };
}

/** 把指向远端本机的网址改写到本机转发端口上，保留路径、查询与锚点。 */
export function forwardedUrl(url: string, localPort: number) {
  const parsed = new URL(url);
  parsed.hostname = "127.0.0.1";
  parsed.port = String(localPort);
  return parsed.href;
}

/** 编辑器 / 文件链接（OSC 8）里的远端路径：`file:///abs`、`file://host/abs`、`vscode://file/abs:12:3`（Codex 的 `file_opener`）等。 */
export function parseFileUri(uri: string): { path: string; line?: number; column?: number } | null {
  let parsed: URL;
  try {
    parsed = new URL(uri);
  } catch {
    return null;
  }
  const isFile = parsed.protocol === "file:";
  const isEditor = /^[a-z][a-z0-9+.-]*:$/u.test(parsed.protocol) && parsed.hostname === "file" && !/^https?:$/u.test(parsed.protocol);
  if (!isFile && !isEditor) return null;
  let path: string;
  try {
    path = decodeURIComponent(parsed.pathname);
  } catch {
    return null;
  }
  if (!path.startsWith("/")) return null;
  let line: number | undefined;
  let column: number | undefined;
  const suffix = /:(\d+)(?::(\d+))?$/u.exec(path);
  if (suffix) {
    path = path.slice(0, suffix.index);
    line = Number(suffix[1]);
    column = suffix[2] ? Number(suffix[2]) : undefined;
  }
  const fragment = /^#L?(\d+)(?:[:,C](\d+))?/iu.exec(parsed.hash);
  if (!line && fragment) {
    line = Number(fragment[1]);
    column = fragment[2] ? Number(fragment[2]) : undefined;
  }
  return path === "/" || !path ? null : { path, line: line || undefined, column: column || undefined };
}

/** 正文里链接指向的文件：编辑器 / 文件链接同上，相对或绝对路径可带 `#L12`、`:12:3`；其他协议返回 `null`。 */
export function parseFileHref(href: string): { path: string; line?: number; column?: number } | null {
  const uri = parseFileUri(href);
  if (uri) return uri;
  // 单个字母加冒号是 Windows 盘符，不是协议
  if (!href || href.startsWith("#") || href.startsWith("//") || /^[a-z][a-z0-9+.-]+:(?!\d)/iu.test(href)) return null;
  const [, bare = "", fragment = ""] = /^([^?#]*)(?:\?[^#]*)?(?:#(.*))?$/su.exec(href) ?? [];
  let path = bare;
  try {
    path = decodeURIComponent(bare);
  } catch {
    // 不是合法的转义就按原文
  }
  const suffix = /:(\d+)(?::(\d+))?$/u.exec(path);
  if (suffix) path = path.slice(0, suffix.index);
  const line = Number(suffix?.[1] ?? /^L?(\d+)/iu.exec(fragment)?.[1]) || undefined;
  return path ? { path, line, column: Number(suffix?.[2]) || undefined } : null;
}
