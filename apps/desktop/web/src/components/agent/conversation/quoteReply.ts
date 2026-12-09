// Harness 中栏会话划词引用回复（内置 codacli 对话端）：与 @coda/harness 共用同一引用格式契约。
export type QuoteReplyItem = {
  id: string;
  text: string;
  source?: string;
  truncated?: boolean;
};

export const maxQuoteChars = 4000;
export const maxAttachedQuotes = 8;

const quoteLinePattern = /^>(?: |$)/;

export function quoteDedupKey(quote: Pick<QuoteReplyItem, "text">): string {
  return quote.text;
}

export function formatQuoteBlock(text: string): string {
  return text
    .split(/\r?\n/)
    .map(line => (line.trim() ? `> ${line}` : ">"))
    .join("\n");
}

export function formatQuotedPrompt(reply: string, quotes: readonly Pick<QuoteReplyItem, "text">[]): string {
  const body = reply.trim();
  if (!quotes.length) return reply;
  const blocks = quotes
    .map(item => item.text.trim())
    .filter(Boolean)
    .map(formatQuoteBlock);
  if (!blocks.length) return reply;
  const prefix = blocks.join("\n\n");
  return body ? `${prefix}\n\n${body}` : prefix;
}

export type SplitLeadingQuotesResult = {
  quotes: string[];
  body: string;
};

// 只拆开篇连续的 Markdown 引用块（各块间以空行隔开，块内空行带 `>`），与正文间须有空行。
export function splitLeadingQuotes(content: string, allowEmptyBody = false): SplitLeadingQuotesResult | null {
  if (!content) return null;
  const normalized = content.replace(/\r\n?/g, "\n");
  const lines = normalized.split("\n");
  let index = 0;
  while (index < lines.length && !lines[index]!.trim()) index += 1;
  if (index >= lines.length || !quoteLinePattern.test(lines[index]!)) return null;

  const quotes: string[] = [];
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
    quotes.push(excerpt);
    while (cursor < lines.length && !lines[cursor]!.trim()) cursor += 1;
  }

  if (!quotes.length) return null;
  const body = lines.slice(cursor).join("\n").trim();
  if (!body && !allowEmptyBody) return null;
  return { quotes, body };
}

export function stripLeadingQuotes(content: string): string {
  return splitLeadingQuotes(content)?.body ?? content;
}

export function isLongQuoteText(text: string): boolean {
  return text.length > 160 || text.split("\n").length > 3;
}
