// Harness 中栏会话划词引用回复（内置 codacli 对话端）：与 @coda/harness 共用同一引用格式契约。
export type QuoteReplyItem = {
  id: string;
  text: string;
  /** 针对该条引用的一一对应回复（与 Science `comment` 语义对齐）。 */
  reply?: string;
  source?: string;
  sourceMessageId?: string;
  truncated?: boolean;
};

export type ParsedQuoteItem = {
  text: string;
  reply?: string;
};

export const maxQuoteChars = 4000;
export const maxAttachedQuotes = 8;
export const multiQuoteDirective = "请按引用编号逐条回应以下每条引用及其对应的回复：";

const quoteLinePattern = /^>(?: |$)/;
const replyLinePrefix = "对应回复：";
const structuredAnchorPattern = /(?:^|\n\n)(?:请按引用编号逐条回应以下每条引用及其对应的回复：\n\n)?\[引用 1\]\n>(?: |$)/;

export function quoteDedupKey(quote: Pick<QuoteReplyItem, "text" | "sourceMessageId">): string {
  return quote.sourceMessageId ? `${quote.sourceMessageId}\0${quote.text}` : quote.text;
}

export function formatQuoteBlock(text: string): string {
  return text
    .split(/\r?\n/)
    .map(line => (line.trim() ? `> ${line}` : ">"))
    .join("\n");
}

export function formatQuotedPrompt(
  overallReply: string,
  quotes: readonly Pick<QuoteReplyItem, "text" | "reply">[],
): string {
  const overall = overallReply.trim();
  const list = quotes
    .map(item => ({
      text: item.text.trim(),
      reply: item.reply?.trim() || undefined,
    }))
    .filter(item => Boolean(item.text));
  if (!list.length) return overallReply;
  if (list.length === 1 && !list[0]!.reply) {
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

export function stripLeadingQuotes(content: string): string {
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
