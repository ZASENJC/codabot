// Coda Bot 会话气泡切分：按 Markdown 顶层块与语义上下文（标题归属、冒号引导、代码块/列表/表格/公式完整性、引用定义共享）
// 将单条文本拆分为多句独立气泡，并保证流式追加期间已完成的前序气泡稳定不回退合并。

type BlockKind =
  | "heading"
  | "paragraph"
  | "list"
  | "code"
  | "blockquote"
  | "table"
  | "math"
  | "html"
  | "hr"
  | "def"
  | "footnoteDef";

type ScannedBlock = {
  kind: BlockKind;
  raw: string;
  blankBefore: boolean;
  incompleteDefAtEnd?: boolean;
};

type GroupedBubble = {
  blocks: ScannedBlock[];
  sealed: boolean;
};

// ACT: 单段回复最多拆为 12 个独立气泡，超出部分归入末个气泡，避免超长文档型回复创建过多 Markdown 实例。
const maxBubblesPerPart = 12;
const cacheLimit = 256;
const splitCache = new Map<string, readonly string[]>();

const voidHtmlTags = new Set([
  "area",
  "base",
  "br",
  "col",
  "embed",
  "hr",
  "img",
  "input",
  "link",
  "meta",
  "param",
  "source",
  "track",
  "wbr",
]);

const blockHtmlTags = new Set([
  "address",
  "article",
  "aside",
  "blockquote",
  "details",
  "dialog",
  "dd",
  "div",
  "dl",
  "dt",
  "fieldset",
  "figcaption",
  "figure",
  "footer",
  "form",
  "h1",
  "h2",
  "h3",
  "h4",
  "h5",
  "h6",
  "header",
  "hgroup",
  "hr",
  "li",
  "main",
  "nav",
  "ol",
  "p",
  "pre",
  "section",
  "summary",
  "svg",
  "table",
  "tbody",
  "td",
  "tfoot",
  "th",
  "thead",
  "tr",
  "ul",
  "video",
  "audio",
]);

const backtickFenceOpenPattern = /^ {0,3}(`{3,})([^`]*)$/;
const tildeFenceOpenPattern = /^ {0,3}(~{3,})(.*)$/;
const atxHeadingPattern = /^ {0,3}#{1,6}(?:[ \t]+.*|[ \t]*)$/;
const thematicBreakPattern = /^ {0,3}(?:(?:-[ \t]*){3,}|(?:\*[ \t]*){3,}|(?:_[ \t]*){3,})$/;
const blockquoteLinePattern = /^ {0,3}>/;
const bulletItemPattern = /^ {0,3}[-+*](?:[ \t]+.*|[ \t]*)$/;
const orderedItemPattern = /^ {0,3}\d{1,9}[.)](?:[ \t]+.*|[ \t]*)$/;
const footnoteDefPattern = /^ {0,3}\[\^([^\]\n]+)\]:[ \t]*(.*)$/;
const linkDefOpenPattern = /^ {0,3}\[(?![\^\s])([^\]\n]{1,999})\]:[ \t]*(.*)$/;
const linkDefTitleTailPattern = /^(?:[ \t]+(?:"[^"\n]*"|'[^'\n]*'|\([^)\n]*\)))?[ \t]*$/;
const gfmTableDelimiterPattern = /^ {0,3}\|?[ \t]*:?-+:?[ \t]*(?:\|[ \t]*:?-+:?[ \t]*)+\|?[ \t]*$/;
const setextUnderlinePattern = /^ {0,3}(?:=+|-+)[ \t]*$/;

function looksLikeLinkDestination(dest: string): boolean {
  if (!dest) return false;
  if (/^(?:[A-Za-z][A-Za-z0-9+.-]*:|\/\/|[.~]?[\\/]|#|\?)/.test(dest)) return true;
  if (/[\\/]/.test(dest)) return true;
  return /\.[A-Za-z0-9]{1,12}(?:$|[?#])/.test(dest);
}

function matchLinkDefDestination(raw: string): boolean {
  const trimmed = raw.trim();
  if (!trimmed) return false;
  if (trimmed.startsWith("<")) {
    const closeIdx = trimmed.indexOf(">");
    if (closeIdx <= 1) return false;
    const inner = trimmed.slice(1, closeIdx);
    if (/[\r\n<>]/.test(inner) || !inner.trim()) return false;
    return linkDefTitleTailPattern.test(trimmed.slice(closeIdx + 1));
  }
  const tokenMatch = /^([^\s<>]+)(.*)$/.exec(trimmed);
  if (!tokenMatch?.[1]) return false;
  return looksLikeLinkDestination(tokenMatch[1]) && linkDefTitleTailPattern.test(tokenMatch[2] ?? "");
}

function matchLinkDefinition(
  lines: readonly string[],
  index: number,
  streaming: boolean,
  endsWithNewline: boolean,
): { endIndex: number; incompleteDefAtEnd: boolean } | undefined {
  const open = linkDefOpenPattern.exec(lines[index]!);
  if (!open) return undefined;
  const rest = open[2] ?? "";
  const atUnfinishedTail = streaming && index === lines.length - 1 && !endsWithNewline;

  if (rest.trim()) {
    if (matchLinkDefDestination(rest)) {
      return { endIndex: index + 1, incompleteDefAtEnd: atUnfinishedTail };
    }
    // 流式末尾正在输入 `<url` 或路径前缀（如 `[img1]: assets` 尚未输入 `/`）时暂按未完成定义挂起，避免闪出临时气泡。
    if (atUnfinishedTail && (/^<[^>\n]*$/.test(rest.trimStart()) || /^[A-Za-z0-9_~.-]+$/.test(rest.trim()))) {
      return { endIndex: index + 1, incompleteDefAtEnd: true };
    }
    return undefined;
  }

  if (atUnfinishedTail) {
    return { endIndex: index + 1, incompleteDefAtEnd: true };
  }
  if (index + 1 < lines.length && matchLinkDefDestination(lines[index + 1]!)) {
    const nextAtTail = streaming && index + 1 === lines.length - 1 && !endsWithNewline;
    return { endIndex: index + 2, incompleteDefAtEnd: nextAtTail };
  }
  return undefined;
}

function matchFenceOpen(line: string, allowIndent = false): { char: "`" | "~"; len: number } | undefined {
  if (allowIndent) {
    const bt = /^[ \t]*(`{3,})([^`]*)$/.exec(line);
    if (bt?.[1]) return { char: "`", len: bt[1].length };
    const tl = /^[ \t]*(~{3,})(.*)$/.exec(line);
    if (tl?.[1]) return { char: "~", len: tl[1].length };
    return undefined;
  }
  const bt = backtickFenceOpenPattern.exec(line);
  if (bt?.[1]) return { char: "`", len: bt[1].length };
  const tl = tildeFenceOpenPattern.exec(line);
  if (tl?.[1]) return { char: "~", len: tl[1].length };
  return undefined;
}

function isFenceClose(line: string, fence: { char: "`" | "~"; len: number }, allowIndent = false): boolean {
  const match = allowIndent
    ? /^[ \t]*(`+|~+)[ \t]*$/.exec(line)
    : /^ {0,3}(`+|~+)[ \t]*$/.exec(line);
  if (!match?.[1]) return false;
  return match[1][0] === fence.char && match[1].length >= fence.len;
}

function isThematicBreak(line: string): boolean {
  return thematicBreakPattern.test(line);
}

function isBulletListItem(line: string): boolean {
  return !isThematicBreak(line) && bulletItemPattern.test(line);
}

function isOrderedListItem(line: string): boolean {
  return orderedItemPattern.test(line);
}

function isTableStart(lines: readonly string[], index: number): boolean {
  if (index + 1 >= lines.length) return false;
  const header = lines[index]!;
  const delimiter = lines[index + 1]!;
  return header.includes("|") && gfmTableDelimiterPattern.test(delimiter);
}

function matchBlockHtmlOpen(line: string): string | undefined {
  const match = /^ {0,3}<([A-Za-z][\w:-]*)(?=[\s>/])[^>]*>/.exec(line);
  if (!match?.[1]) return undefined;
  const tag = match[1].toLowerCase();
  if (voidHtmlTags.has(tag)) return undefined;
  if (!blockHtmlTags.has(tag) && !/^ {0,3}<[A-Za-z][\w:-]*[^>]*>[ \t]*$/.test(line)) return undefined;
  return tag;
}

function countHtmlTagDelta(line: string, tag: string): number {
  const openRe = new RegExp(`<${tag}(?=[\\s>/])[^>]*>`, "gi");
  const closeRe = new RegExp(`</${tag}(?=[\\s>])[^>]*>`, "gi");
  let delta = 0;
  for (const match of line.matchAll(openRe)) {
    if (!match[0].trimEnd().endsWith("/>")) delta += 1;
  }
  for (const _ of line.matchAll(closeRe)) {
    delta -= 1;
  }
  return delta;
}

function countUnescapedDoubleDollars(line: string): number {
  let count = 0;
  for (let i = 0; i < line.length - 1; i += 1) {
    if (line[i] === "\\" && (line[i + 1] === "$" || line[i + 1] === "\\")) {
      i += 1;
      continue;
    }
    if (line[i] === "$" && line[i + 1] === "$") {
      count += 1;
      i += 1;
    }
  }
  return count;
}

function interruptsParagraph(lines: readonly string[], index: number): boolean {
  const line = lines[index]!;
  if (matchFenceOpen(line)) return true;
  if (/^ {0,3}(?:\$\$|\\\[)/.test(line)) return true;
  if (atxHeadingPattern.test(line)) return true;
  if (isThematicBreak(line)) return true;
  if (blockquoteLinePattern.test(line)) return true;
  if (/^ {0,3}(?:<!--|<\?|<!\[CDATA\[|<!DOCTYPE\b)/i.test(line) || Boolean(matchBlockHtmlOpen(line))) return true;
  if (isTableStart(lines, index)) return true;
  if (!isThematicBreak(line) && /^ {0,3}[-+*][ \t]+\S/.test(line)) return true;
  if (/^ {0,3}1[.)][ \t]+\S/.test(line)) return true;
  return false;
}

function scanMarkdownBlocks(normalized: string, streaming: boolean): ScannedBlock[] {
  const lines = normalized.split("\n");
  const endsWithNewline = normalized.endsWith("\n");
  const blocks: ScannedBlock[] = [];
  let i = 0;

  while (i < lines.length) {
    let blankCount = 0;
    while (i < lines.length && lines[i]!.trim() === "") {
      blankCount += 1;
      i += 1;
    }
    if (i >= lines.length) break;

    const blankBefore = blocks.length > 0 && blankCount > 0;
    const line = lines[i]!;

    // 1. 围栏代码块（``` / ~~~）
    const fence = matchFenceOpen(line);
    if (fence) {
      const start = i;
      i += 1;
      while (i < lines.length) {
        const cur = lines[i]!;
        i += 1;
        if (isFenceClose(cur, fence)) break;
      }
      blocks.push({ kind: "code", raw: lines.slice(start, i).join("\n"), blankBefore });
      continue;
    }

    // 2. 缩进代码块（顶层 4 空格或 Tab，跨空行延续）
    if (/^(?: {4}|\t)/.test(line)) {
      const codeLines = [line];
      i += 1;
      while (i < lines.length) {
        if (/^(?: {4}|\t)/.test(lines[i]!)) {
          codeLines.push(lines[i]!);
          i += 1;
          continue;
        }
        if (lines[i]!.trim() === "") {
          let j = i;
          while (j < lines.length && lines[j]!.trim() === "") j += 1;
          if (j < lines.length && /^(?: {4}|\t)/.test(lines[j]!)) {
            codeLines.push(...lines.slice(i, j + 1));
            i = j + 1;
            continue;
          }
        }
        break;
      }
      blocks.push({ kind: "code", raw: codeLines.join("\n"), blankBefore });
      continue;
    }

    // 3. 块级数学公式（$$ ... $$ 或 \[ ... \]）
    if (/^ {0,3}\$\$/.test(line)) {
      const start = i;
      const dollarsOnFirst = countUnescapedDoubleDollars(line);
      i += 1;
      if (dollarsOnFirst < 2) {
        while (i < lines.length) {
          const cur = lines[i]!;
          i += 1;
          if (countUnescapedDoubleDollars(cur) > 0) break;
        }
      }
      blocks.push({ kind: "math", raw: lines.slice(start, i).join("\n"), blankBefore });
      continue;
    }
    if (/^ {0,3}\\\[/.test(line)) {
      const start = i;
      const closedSameLine = /\\\][ \t]*$/.test(line) && line.indexOf("\\]") > line.indexOf("\\[");
      i += 1;
      if (!closedSameLine) {
        while (i < lines.length) {
          const cur = lines[i]!;
          i += 1;
          if (cur.includes("\\]")) break;
        }
      }
      blocks.push({ kind: "math", raw: lines.slice(start, i).join("\n"), blankBefore });
      continue;
    }

    // 4. HTML 注释、声明与块级标签
    if (/^ {0,3}<!--/.test(line)) {
      const start = i;
      i += 1;
      if (!line.includes("-->")) {
        while (i < lines.length) {
          const cur = lines[i]!;
          i += 1;
          if (cur.includes("-->")) break;
        }
      }
      blocks.push({ kind: "html", raw: lines.slice(start, i).join("\n"), blankBefore });
      continue;
    }
    if (/^ {0,3}(?:<\?|<!\[CDATA\[|<!DOCTYPE\b)/i.test(line)) {
      const closeToken = /^ {0,3}<\?/.test(line) ? "?>" : /^ {0,3}<!\[CDATA\[/.test(line) ? "]]>" : ">";
      const start = i;
      i += 1;
      if (!line.includes(closeToken)) {
        while (i < lines.length) {
          const cur = lines[i]!;
          i += 1;
          if (cur.includes(closeToken)) break;
        }
      }
      blocks.push({ kind: "html", raw: lines.slice(start, i).join("\n"), blankBefore });
      continue;
    }
    const htmlTag = matchBlockHtmlOpen(line);
    if (htmlTag) {
      const start = i;
      let depth = countHtmlTagDelta(line, htmlTag);
      i += 1;
      while (depth > 0 && i < lines.length) {
        depth += countHtmlTagDelta(lines[i]!, htmlTag);
        i += 1;
      }
      blocks.push({ kind: "html", raw: lines.slice(start, i).join("\n"), blankBefore });
      continue;
    }

    // 5. ATX 标题
    if (atxHeadingPattern.test(line)) {
      blocks.push({ kind: "heading", raw: line, blankBefore });
      i += 1;
      continue;
    }

    // 6. 分隔线
    if (isThematicBreak(line)) {
      blocks.push({ kind: "hr", raw: line, blankBefore });
      i += 1;
      continue;
    }

    // 7. 引用块
    if (blockquoteLinePattern.test(line)) {
      const start = i;
      i += 1;
      while (i < lines.length && lines[i]!.trim() !== "") {
        const cur = lines[i]!;
        if (!blockquoteLinePattern.test(cur) && (matchFenceOpen(cur) || atxHeadingPattern.test(cur) || isThematicBreak(cur))) {
          break;
        }
        i += 1;
      }
      blocks.push({ kind: "blockquote", raw: lines.slice(start, i).join("\n"), blankBefore });
      continue;
    }

    // 8. 脚注定义与引用式链接/图片定义
    if (footnoteDefPattern.test(line)) {
      const fnLines = [line];
      i += 1;
      while (i < lines.length) {
        if (/^(?: {2,}|\t)/.test(lines[i]!)) {
          fnLines.push(lines[i]!);
          i += 1;
          continue;
        }
        if (lines[i]!.trim() === "") {
          let j = i;
          while (j < lines.length && lines[j]!.trim() === "") j += 1;
          if (j < lines.length && /^(?: {2,}|\t)/.test(lines[j]!)) {
            fnLines.push(...lines.slice(i, j + 1));
            i = j + 1;
            continue;
          }
        }
        break;
      }
      const incompleteDefAtEnd = streaming && i === lines.length && !endsWithNewline;
      blocks.push({ kind: "footnoteDef", raw: fnLines.join("\n"), blankBefore, incompleteDefAtEnd });
      continue;
    }
    const defResult = matchLinkDefinition(lines, i, streaming, endsWithNewline);
    if (defResult) {
      const start = i;
      i = defResult.endIndex;
      blocks.push({
        kind: "def",
        raw: lines.slice(start, i).join("\n"),
        blankBefore,
        incompleteDefAtEnd: defResult.incompleteDefAtEnd,
      });
      continue;
    }

    // 9. 有序/无序列表（兼容松散列表、缩进续段与嵌套围栏代码块）
    const bullet = isBulletListItem(line);
    const ordered = !bullet && isOrderedListItem(line);
    if (bullet || ordered) {
      const listLines = [line];
      let innerFence: { char: "`" | "~"; len: number } | undefined;
      i += 1;
      while (i < lines.length) {
        const cur = lines[i]!;
        if (innerFence) {
          listLines.push(cur);
          if (isFenceClose(cur, innerFence, true)) innerFence = undefined;
          i += 1;
          continue;
        }
        const nestedFence = matchFenceOpen(cur, true);
        if (nestedFence) {
          innerFence = nestedFence;
          listLines.push(cur);
          i += 1;
          continue;
        }
        if (cur.trim() === "") {
          let j = i;
          while (j < lines.length && lines[j]!.trim() === "") j += 1;
          if (j >= lines.length) break;
          const nextLine = lines[j]!;
          const sameKindItem = bullet ? isBulletListItem(nextLine) : isOrderedListItem(nextLine);
          if (/^(?: {2,}|\t)/.test(nextLine) || sameKindItem) {
            listLines.push(...lines.slice(i, j + 1));
            const nextNestedFence = matchFenceOpen(nextLine, true);
            if (nextNestedFence) innerFence = nextNestedFence;
            i = j + 1;
            continue;
          }
          // 流式末尾刚输出有序列表下一项的纯数字前缀（如 `\n\n2` 尚未输出 `. `）时暂缓拆段，避免下一帧成列表后气泡回退合并。
          if (streaming && ordered && j === lines.length - 1 && /^ {0,3}\d{1,9}[ \t]*$/.test(nextLine)) {
            i = lines.length;
            break;
          }
          break;
        }
        if (
          atxHeadingPattern.test(cur)
          || isThematicBreak(cur)
          || blockquoteLinePattern.test(cur)
          || (bullet ? isOrderedListItem(cur) : isBulletListItem(cur))
        ) {
          break;
        }
        listLines.push(cur);
        i += 1;
      }
      blocks.push({ kind: "list", raw: listLines.join("\n"), blankBefore });
      continue;
    }

    // 10. GFM 表格
    if (isTableStart(lines, i)) {
      const start = i;
      i += 2;
      while (i < lines.length && lines[i]!.trim() !== "" && lines[i]!.includes("|")) {
        i += 1;
      }
      blocks.push({ kind: "table", raw: lines.slice(start, i).join("\n"), blankBefore });
      continue;
    }

    // 11. 普通段落（含 Setext 标题识别）
    const paraLines = [escapeProseBracketColonLine(line)];
    let kind: BlockKind = "paragraph";
    i += 1;
    while (i < lines.length) {
      const cur = lines[i]!;
      if (cur.trim() === "") break;
      if (setextUnderlinePattern.test(cur)) {
        paraLines.push(cur);
        kind = "heading";
        i += 1;
        break;
      }
      if (interruptsParagraph(lines, i)) break;
      paraLines.push(escapeProseBracketColonLine(cur));
      i += 1;
    }
    blocks.push({ kind, raw: paraLines.join("\n"), blankBefore });
  }

  return blocks;
}

function endsWithLeadInColon(raw: string): boolean {
  const stripped = raw.trimEnd().replace(/[*_~]+$/g, "").trimEnd();
  if (!stripped || /https?:$/i.test(stripped)) return false;
  const last = stripped[stripped.length - 1];
  return last === "：" || last === ":";
}

function shouldMergeIntoPrevious(current: GroupedBubble, next: ScannedBlock, isFirstGroup: boolean): boolean {
  if (current.sealed || !current.blocks.length) return false;
  const last = current.blocks[current.blocks.length - 1]!;
  // 标题不单独成泡，始终与紧随其后的正文/列表/代码合为同一气泡。
  if (last.kind === "heading") return true;
  // 以冒号收尾的引导段（如“主要修改如下：”）与后续列表、代码、表格或说明合在同一气泡。
  if (last.kind === "paragraph" && endsWithLeadInColon(last.raw)) return true;
  // 开篇单条引用块（`> 原文`）与紧随其后的首段回复合并为同一条引用回复气泡（不随流式后续块类型切换拆合）。
  if (isFirstGroup && current.blocks.length === 1 && last.kind === "blockquote") return true;
  // 无空行紧接的非标题块（如句内行间公式或紧贴段落的列表）属于同一自然段。
  if (!next.blankBefore && next.kind !== "heading") return true;
  return false;
}

// 流式末尾刚开始新一段、仅收到裸语法前缀（尚未产生可见文字）时暂不弹出空气泡。
function isIncompleteStreamingSegment(segment: string): boolean {
  const trimmed = segment.trim();
  if (!trimmed) return true;
  if (/^ {0,3}#{1,6}[ \t]*$/.test(trimmed)) return true;
  if (/^ {0,3}(?:[-+*]|\d{1,9}[.)]?)(?:[ \t]+\[[ xX]?\])?[ \t]*$/.test(trimmed)) return true;
  if (/^ {0,3}(?:`{1,}|~{1,})[ \t]*\n?[ \t]*$/.test(trimmed)) return true;
  if (/^ {0,3}(?:\${1,2}|\\\[|\\\()[ \t]*$/.test(trimmed)) return true;
  if (/^[ \t*_~`|!-]+$/.test(trimmed) || trimmed === "\\") return true;
  if (trimmed.split("\n").every(line => /^ {0,3}>[ \t]*$/.test(line))) return true;
  // 单行以 `[` 或 `![` 开头且尚未闭合或刚到 `]` / `]:`，可能演变为链接、图片或引用定义，待下一字符明朗后再决定。
  if (!trimmed.includes("\n") && (/^ {0,3}!?\[[^\]]*$/.test(trimmed) || /^ {0,3}!?\[[^\]]+\]:?$/.test(trimmed))) {
    return true;
  }
  return false;
}

function escapeProseBracketColonLine(line: string): string {
  // 非真实 URL/路径的 `[标签]: 正文`（如无空格中文 `[结论]: 全部通过。`）在 CommonMark 中会被误解析为不可见的链接定义节点；
  // 转义行首 `[` 以原样渲染为可见正文，避免底层 Markdown 吞字并留下空气泡。
  return linkDefOpenPattern.test(line) ? line.replace(/^( {0,3})\[/, "$1\\[") : line;
}

function joinGroupBlocks(blocks: readonly ScannedBlock[]): string {
  let out = "";
  for (const [index, item] of blocks.entries()) {
    if (index > 0) out += item.blankBefore ? "\n\n" : "\n";
    out += item.raw;
  }
  return out.trim();
}

export function splitBotReplyBubbles(content: string, streaming = false): readonly string[] {
  if (!content) return [];
  const cacheKey = `${streaming ? "1:" : "0:"}${content}`;
  const cached = splitCache.get(cacheKey);
  if (cached) return cached;

  const normalized = content.replace(/\r\n?/g, "\n");
  if (!normalized.trim()) return [];

  const blocks = scanMarkdownBlocks(normalized, streaming);
  const linkDefs: string[] = [];
  const footnoteDefs = new Map<string, string>();
  const groups: GroupedBubble[] = [];

  let separatedBySkipped = false;

  for (const rawBlock of blocks) {
    if (rawBlock.kind === "def") {
      if (!rawBlock.incompleteDefAtEnd) linkDefs.push(rawBlock.raw.trim());
      separatedBySkipped = true;
      continue;
    }
    if (rawBlock.kind === "footnoteDef") {
      if (!rawBlock.incompleteDefAtEnd) {
        const match = footnoteDefPattern.exec(rawBlock.raw);
        if (match?.[1]) footnoteDefs.set(match[1].toLowerCase(), rawBlock.raw.trim());
      }
      separatedBySkipped = true;
      continue;
    }
    if (rawBlock.kind === "hr") {
      const current = groups.at(-1);
      if (current && current.blocks.length > 0) {
        const last = current.blocks[current.blocks.length - 1]!;
        if (last.kind !== "heading" && !(last.kind === "paragraph" && endsWithLeadInColon(last.raw))) {
          current.sealed = true;
        }
      }
      separatedBySkipped = true;
      continue;
    }

    const block: ScannedBlock = separatedBySkipped && !rawBlock.blankBefore
      ? { ...rawBlock, blankBefore: true }
      : rawBlock;
    separatedBySkipped = false;

    const current = groups.at(-1);
    if (current && (groups.length >= maxBubblesPerPart || shouldMergeIntoPrevious(current, block, groups.length === 1))) {
      current.sealed = false;
      current.blocks.push(block);
    } else {
      groups.push({ blocks: [block], sealed: false });
    }
  }

  let segments = groups
    .map(group => joinGroupBlocks(group.blocks))
    .filter(Boolean);

  if (streaming && segments.length > 0 && isIncompleteStreamingSegment(segments[segments.length - 1]!)) {
    segments = segments.slice(0, -1);
  }
  if (!streaming && segments.length === 0 && linkDefs.length === 0 && footnoteDefs.size === 0) {
    segments = [normalized.trim()];
  }

  if (linkDefs.length > 0 || footnoteDefs.size > 0) {
    const linkDefFooter = linkDefs.join("\n\n");
    segments = segments.map(segment => {
      const extras: string[] = [];
      if (linkDefFooter && segment.includes("[")) {
        extras.push(linkDefFooter);
      }
      if (footnoteDefs.size > 0 && segment.includes("[^")) {
        const added = new Set<string>();
        for (const match of segment.matchAll(/\[\^([^\]\n]+)\](?!:)/g)) {
          const id = match[1]?.toLowerCase();
          if (!id || added.has(id)) continue;
          const defRaw = footnoteDefs.get(id);
          if (defRaw) {
            added.add(id);
            extras.push(defRaw);
          }
        }
      }
      return extras.length ? `${segment}\n\n${extras.join("\n\n")}` : segment;
    });
  }

  if (splitCache.size >= cacheLimit) {
    const oldest = splitCache.keys().next().value;
    if (oldest !== undefined) splitCache.delete(oldest);
  }
  splitCache.set(cacheKey, segments);
  return segments;
}
