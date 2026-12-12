import type { HarnessQuoteItem } from "../host";

// 中栏会话划词引用回复：单条最大字数、最多附带条数、纯文本规范化、Markdown 引用拼装与气泡前导引用块拆分。
// ACT: 单次引用上限 4000 字、单条消息最多附带 8 条引用；超长内容截断后标注，避免撑爆输入区或终端粘贴。
export const maxQuoteChars = 4000;
export const maxAttachedQuotes = 8;
export const multiQuoteDirective = "请按引用编号逐条回应以下每条引用及其对应的回复：";

const quoteLinePattern = /^>(?: |$)/;
const replyLinePrefix = "对应回复：";
const structuredAnchorPattern = /(?:^|\n\n)(?:请按引用编号逐条回应以下每条引用及其对应的回复：\n\n)?\[引用 1\]\n>(?: |$)/;

export type ParsedQuoteItem = {
  text: string;
  reply?: string;
};

export function normalizeQuoteText(raw: string): { text: string; truncated: boolean } {
  const cleaned = raw
    .replace(/\r\n?/g, "\n")
    .replace(/\u00a0/g, " ")
    .replace(/[\u200b\ufeff]/g, "")
    .replace(/[ \t]+\n/g, "\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
  if (cleaned.length <= maxQuoteChars) return { text: cleaned, truncated: false };
  return { text: `${cleaned.slice(0, maxQuoteChars).trimEnd()}…`, truncated: true };
}

export function quoteDedupKey(quote: Pick<HarnessQuoteItem, "text" | "sourceMessageId">): string {
  return quote.sourceMessageId ? `${quote.sourceMessageId}\0${quote.text}` : quote.text;
}

export function createQuoteItem(
  text: string,
  source?: string,
  truncated?: boolean,
  reply?: string,
  sourceMessageId?: string,
): HarnessQuoteItem {
  const cleanReply = reply?.trim();
  return {
    id: `hq-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
    text,
    ...(cleanReply ? { reply: cleanReply } : {}),
    ...(source ? { source } : {}),
    ...(sourceMessageId ? { sourceMessageId } : {}),
    ...(truncated ? { truncated: true } : {}),
  };
}

export function formatQuoteBlock(text: string): string {
  return text
    .split(/\r?\n/)
    .map(line => (line.trim() ? `> ${line}` : ">"))
    .join("\n");
}

export function formatQuotedPrompt(
  overallReply: string,
  quotes: readonly Pick<HarnessQuoteItem, "text" | "reply">[],
  bodyFirst = false,
): string {
  const overall = overallReply.trim();
  const list = quotes
    .map(item => ({
      text: item.text.trim(),
      reply: item.reply?.trim() || undefined,
    }))
    .filter(item => Boolean(item.text));
  if (!list.length) return overallReply;
  // 单条且未单独填写回复时保持简洁 Markdown 引用块格式，兼容既有消息形态与正文 @ 提及。
  if (!bodyFirst && list.length === 1 && !list[0]!.reply) {
    const md = formatQuoteBlock(list[0]!.text);
    return overall ? `${md}\n\n${overall}` : md;
  }
  const numbered = list
    .map((item, idx) => {
      const replyLine = item.reply ? `\n${replyLinePrefix}${item.reply}` : "";
      return `[引用 ${idx + 1}]\n${formatQuoteBlock(item.text)}${replyLine}`;
    })
    .join("\n\n");
  const block = list.length > 1 ? `${multiQuoteDirective}\n\n${numbered}` : numbered;
  return overall ? `${overall}\n\n${block}` : block;
}

export type SplitLeadingQuotesResult = {
  quotes: ParsedQuoteItem[];
  body: string;
};

function parseStructuredQuotes(normalized: string, allowEmptyBody: boolean): SplitLeadingQuotesResult | null {
  const anchorMatch = structuredAnchorPattern.exec(normalized);
  if (!anchorMatch) return null;
  const body = normalized.slice(0, anchorMatch.index).trim();
  const markerOffset = anchorMatch[0].indexOf("[引用 1]\n");
  if (markerOffset < 0) return null;

  const quotes: ParsedQuoteItem[] = [];
  let cursor = anchorMatch.index + markerOffset;
  let expected = 1;

  while (cursor < normalized.length) {
    const header = `[引用 ${expected}]\n`;
    if (!normalized.startsWith(header, cursor)) return null;
    cursor += header.length;

    const quoteLines: string[] = [];
    while (cursor <= normalized.length) {
      const lineEnd = normalized.indexOf("\n", cursor);
      const rawLine = lineEnd === -1 ? normalized.slice(cursor) : normalized.slice(cursor, lineEnd);
      if (!quoteLinePattern.test(rawLine)) break;
      quoteLines.push(rawLine.replace(/^> ?/, ""));
      if (lineEnd === -1) {
        cursor = normalized.length;
        break;
      }
      cursor = lineEnd + 1;
    }

    const excerpt = quoteLines.join("\n").trim();
    if (!excerpt) return null;

    const nextPattern = new RegExp(`\\n\\n\\[引用 ${expected + 1}\\]\\n>(?: |$)`, "g");
    nextPattern.lastIndex = Math.max(0, cursor - 1);
    const nextMatch = nextPattern.exec(normalized);
    const sectionEnd = nextMatch ? nextMatch.index : normalized.length;
    const tail = sectionEnd > cursor ? normalized.slice(cursor, sectionEnd) : "";

    let reply: string | undefined;
    if (tail.trim()) {
      if (!tail.startsWith(replyLinePrefix)) return null;
      reply = tail.slice(replyLinePrefix.length).trim() || undefined;
    }

    quotes.push(reply ? { text: excerpt, reply } : { text: excerpt });

    if (nextMatch) {
      cursor = nextMatch.index + 2;
      expected += 1;
    } else {
      break;
    }
  }

  if (!quotes.length) return null;
  if (!body && !quotes.some(item => item.reply) && !allowEmptyBody) return null;
  return { quotes, body };
}

function parseLegacyLeadingQuotes(normalized: string, allowEmptyBody: boolean): SplitLeadingQuotesResult | null {
  const lines = normalized.split("\n");
  let index = 0;
  while (index < lines.length && !lines[index]!.trim()) index += 1;
  if (index >= lines.length || !quoteLinePattern.test(lines[index]!)) return null;

  const quotes: ParsedQuoteItem[] = [];
  let cursor = index;
  while (cursor < lines.length && quoteLinePattern.test(lines[cursor]!)) {
    const start = cursor;
    while (cursor < lines.length && quoteLinePattern.test(lines[cursor]!)) cursor += 1;
    // 引用块结束处若不是文末，后面必须是空行，否则整段视为普通正文不拆分。
    if (cursor < lines.length && lines[cursor]!.trim()) return null;
    const excerpt = lines
      .slice(start, cursor)
      .map(line => line.replace(/^> ?/, ""))
      .join("\n")
      .trim();
    if (!excerpt) return null;
    quotes.push({ text: excerpt });
    while (cursor < lines.length && !lines[cursor]!.trim()) cursor += 1;
  }

  if (!quotes.length) return null;
  const body = lines.slice(cursor).join("\n").trim();
  if (!body && !allowEmptyBody) return null;
  return { quotes, body };
}

// 解析结构化一一对应引用回复（新格式，对齐 Science），并向下兼容开篇连续 Markdown 引用块（旧格式）。
export function splitLeadingQuotes(content: string, allowEmptyBody = false): SplitLeadingQuotesResult | null {
  if (!content) return null;
  const normalized = content.replace(/\r\n?/g, "\n");
  return parseStructuredQuotes(normalized, allowEmptyBody) ?? parseLegacyLeadingQuotes(normalized, allowEmptyBody);
}

export function summarizeQuotedPrompt(content: string): string {
  const parsed = splitLeadingQuotes(content, true);
  if (!parsed) return content;
  if (parsed.body) return parsed.body;
  const replies = parsed.quotes
    .map((item, idx) => (item.reply ? (parsed.quotes.length > 1 ? `#${idx + 1} ${item.reply}` : item.reply) : ""))
    .filter(Boolean);
  if (replies.length) return replies.join(" · ");
  return `引用 ${parsed.quotes.length} 条片段`;
}

export function isLongQuoteText(text: string): boolean {
  return text.length > 160 || text.split("\n").length > 3;
}

export const quoteSkipContainerSelector = [
  "[data-quote-skip]",
  '[data-stream-markdown="code-block-header"]',
  '[data-stream-markdown="table-controls"]',
  ".messageActions",
  ".permissionCard",
  ".modelChoiceCard",
  ".botChoiceCard",
  ".acpQuestionCard",
].join(", ");

// 从浏览器选区提取干净文本：剔除工具栏/按钮/权限卡等界面杂项，保留换行、代码缩进、@提及名与 KaTeX 公式源码。
export function extractRangeQuoteText(range: Range): { text: string; truncated: boolean } {
  const fragment = range.cloneContents();
  for (const skipped of fragment.querySelectorAll(`${quoteSkipContainerSelector}, button:not(.mentionTag)`)) {
    skipped.remove();
  }
  for (const mention of fragment.querySelectorAll(".mentionTag")) {
    const label = mention.querySelector(".mentionLabel")?.textContent?.trim() || mention.textContent?.trim() || "";
    mention.replaceWith(label ? `@${label}` : "");
  }
  for (const katex of fragment.querySelectorAll(".katex")) {
    const tex = katex.querySelector('annotation[encoding="application/x-tex"]')?.textContent?.trim();
    const display = Boolean(katex.closest(".katex-display"));
    const fallback = katex.querySelector(".katex-html")?.textContent ?? "";
    katex.replaceWith(tex ? (display ? `\n$$${tex}$$\n` : `$${tex}$`) : fallback);
  }
  for (const hidden of fragment.querySelectorAll(".katex-mathml")) hidden.remove();

  const box = document.createElement("div");
  box.style.cssText = "position:fixed;left:-10000px;top:0;width:640px;white-space:pre-wrap;opacity:0;pointer-events:none;";
  box.append(fragment);
  document.body.append(box);
  const raw = box.innerText;
  box.remove();
  return normalizeQuoteText(raw);
}
