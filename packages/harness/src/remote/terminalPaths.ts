import { schemeSpans } from "./terminalUrls";

// 远程终端输出里的文件路径识别（纯文本层，不访问远端）：找出像路径的片段及其行列号后缀，
// 是否真实存在、相对哪个目录由 `terminalLinks.ts` 经 `files/stat` 核实后才做成链接。

/** 一个候选写法；下标按 UTF-16，`end` 不含，含行列号后缀（链接下划线覆盖到这里）。 */
export type PathVariant = {
  start: number;
  end: number;
  /** 路径原文（不含行列号后缀）。 */
  path: string;
  line?: number;
  column?: number;
};

/** 同一处文字的几种写法，按优先顺序排列，核实时取第一个存在的。 */
export type PathRun = { variants: PathVariant[] };

/** 单行最多识别的片段数，避免超长输出一次查询过多路径。 */
export const pathRunsMax = 16;

// 路径字符：字母（含中文等）、数字与常见文件名符号；空白、引号、括号、冒号与中文标点都会截断。
const runPattern = /[\p{L}\p{N}_\-.~/@+%]+/gu;
const extName = /^[\p{L}\p{N}_\-.@+%~]*[\p{L}\p{N}_]\.[A-Za-z][A-Za-z0-9_]{0,15}$/u;
// 没有扩展名的文件名不能见词就查（`test`、`src` 这类普通词会误链，查询量也大），只认约定俗成的几类：
// 构建、容器与包管理的约定文件，仓库根目录的说明文件，`Xxxfile` 写法（Procfile、Jenkinsfile 等），以及点文件（`.gitignore`、`.env`）。
const bareNames = new Set([
  "makefile", "justfile", "SConstruct", "SConscript", "BUILD", "WORKSPACE", "configure", "gradlew", "mvnw",
  "README", "LICENSE", "LICENCE", "COPYING", "NOTICE", "PATENTS", "AUTHORS", "CONTRIBUTORS", "CONTRIBUTING", "MAINTAINERS",
  "CODEOWNERS", "OWNERS", "CHANGELOG", "CHANGES", "HISTORY", "NEWS", "INSTALL", "VERSION", "TODO", "SECURITY",
]);
const xxxFile = /^[A-Z][A-Za-z]*file$/u;
const dotFile = /^\.[\p{L}\p{N}_][\p{L}\p{N}_\-.]*$/u;
const nonAscii = /[^\x00-\x7f]/u;
const leadingForeign = /^[^\x00-\x7f]+(?=[\x00-\x7f])/u;
const trailingForeign = /(?<=[\x00-\x7f])[^\x00-\x7f]+$/u;
// 行列号后缀：`a.ts:12:5`、`a.ts(12,5)`（tsc）、`File "a.py", line 12`（Python）。
const suffixPatterns = [/^:(\d+)(?::(\d+))?/u, /^\((\d+)(?:,\s?(\d+))?\)/u, /^", line (\d+)/u];

/** 像不像文件路径：含 `/` 且不只是斜杠与点，或是 `名称.扩展名`，或是约定的无扩展名文件名与点文件；都要求至少一个字母。 */
export function looksLikePath(text: string) {
  if (!/\p{L}/u.test(text)) return false;
  if (text.includes("/")) return /[^/.~]/u.test(text) && !text.includes("//");
  return extName.test(text) || bareNames.has(text) || xxxFile.test(text) || dotFile.test(text);
}

function suffixAt(text: string, from: number) {
  const rest = text.slice(from, from + 24);
  for (const pattern of suffixPatterns) {
    const found = pattern.exec(rest);
    if (!found) continue;
    const line = Number(found[1]);
    const column = found[2] ? Number(found[2]) : undefined;
    if (line > 0) return { length: found[0].length, line, column };
  }
  return undefined;
}

// 句末的点、连字符等不属于路径；只由点组成的（`..`）保持原样。
function trimTail(text: string) {
  const trimmed = text.replace(/[.\-+@%~]+$/u, "");
  return trimmed && !/^\.+$/u.test(text) ? trimmed : text;
}

function variantOf(text: string, start: number, path: string, atRunEnd: boolean): PathVariant | undefined {
  if (!looksLikePath(path)) return undefined;
  const end = start + path.length;
  const suffix = atRunEnd ? suffixAt(text, end) : undefined;
  return suffix ? { start, end: end + suffix.length, path, line: suffix.line, column: suffix.column } : { start, end, path };
}

/** 一段连续路径字符的各种写法：原样；去掉粘连的中文前后缀（`修改了src/a.ts中`）；去掉 `@` 提及前缀与 git 差异的 `a/`、`b/` 前缀。 */
function variantsOf(text: string, start: number, raw: string): PathVariant[] {
  const body = trimTail(raw);
  const shapes: Array<{ offset: number; path: string; atEnd: boolean }> = [{ offset: 0, path: body, atEnd: true }];
  if (nonAscii.test(body)) {
    const lead = leadingForeign.exec(body)?.[0].length ?? 0;
    const tail = trailingForeign.exec(body)?.[0].length ?? 0;
    if (lead) shapes.push({ offset: lead, path: body.slice(lead), atEnd: true });
    if (tail) shapes.push({ offset: 0, path: body.slice(0, body.length - tail), atEnd: false });
    if (lead && tail && lead < body.length - tail) shapes.push({ offset: lead, path: body.slice(lead, body.length - tail), atEnd: false });
  }
  for (const shape of [...shapes]) {
    const prefix = /^(?:@|[ab]\/)/u.exec(shape.path)?.[0];
    if (prefix) shapes.push({ offset: shape.offset + prefix.length, path: shape.path.slice(prefix.length), atEnd: shape.atEnd });
  }
  const seen = new Set<string>();
  const variants: PathVariant[] = [];
  for (const shape of shapes) {
    const cleaned = shape.atEnd ? shape.path : trimTail(shape.path);
    const key = `${shape.offset}:${cleaned}`;
    if (!cleaned || seen.has(key)) continue;
    seen.add(key);
    const variant = variantOf(text, start + shape.offset, cleaned, shape.atEnd && cleaned.length === body.length - shape.offset);
    if (variant) variants.push(variant);
  }
  return variants;
}

/**
 * 找出一行文字里所有像路径的片段（跳过网址），最多 [`pathRunsMax`] 处。`joins` 为拼接 CLI 折断行的位置：
 * 跨过拼接点的片段先给出拼接后的整体，再给出各段单独的写法（核实时与已选中链接重叠的跳过）。
 */
export function findPathRuns(text: string, joins: readonly number[] = []): PathRun[] {
  const urls = schemeSpans(text);
  const inUrl = (from: number, to: number) => urls.some(([start, end]) => from < end && to > start);
  const runs: PathRun[] = [];
  const add = (start: number, raw: string) => {
    const variants = runs.length < pathRunsMax ? variantsOf(text, start, raw) : [];
    if (variants.length) runs.push({ variants });
  };
  for (const found of text.matchAll(runPattern)) {
    if (runs.length >= pathRunsMax) break;
    const start = found.index;
    const end = start + found[0].length;
    if (inUrl(start, end)) continue;
    add(start, found[0]);
    let from = start;
    for (const cut of joins.filter(join => join > start && join < end)) {
      add(from, text.slice(from, cut));
      from = cut;
    }
    if (from > start) add(from, text.slice(from, end));
  }
  return runs;
}

/** 远端绝对路径拼接：相对路径接到 `base` 后，`/` 与 `~/` 开头的原样返回（`.`、`..` 由服务端折叠）。 */
export function resolveAgainst(base: string, path: string) {
  if (path.startsWith("/") || path === "~" || path.startsWith("~/")) return path;
  return `${base.replace(/\/+$/u, "")}/${path}`;
}
