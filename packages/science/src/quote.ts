// 划词引用：出处描述、提问拼装与用户气泡中的引用块拆分。
// 提问格式固定为「问题在前、Markdown 引用块在后」，会话标题取提问开头，因此不会被引用原文占据。

export type ScienceQuoteKind = "paper" | "knowledge" | "manuscript" | "reply";

export type ScienceQuote = {
  text: string;
  kind: ScienceQuoteKind;
  title: string;
  path?: string;
  paperSlug?: string;
  page?: number;
  pageEnd?: number;
  truncated?: boolean;
};

export type ScienceQuoteAction = "ask" | "explain" | "translate" | "saveCard";

// ACT: 单次引用上限 4000 字，覆盖段落到整节；更长的上下文请用「固定参考」或让模型调用 scienceKnowledge read 按页读取。
export const maxQuoteChars = 4000;

export const quoteActionPrompts = {
  explain: "请解释下面引用的这段内容：说明它的核心含义、关键术语，以及在原文论证中的作用。",
  translate: "请翻译下面引用的这段内容：外文译成中文，中文译成英文；保留公式、术语原文与引文标记。",
} as const;

const quoteLinePattern = /^>( |$)/;

export function normalizeQuoteText(raw: string): { text: string; truncated: boolean } {
  const text = raw
    .replace(/\u00a0/g, " ")
    .replace(/[ \t]+\n/g, "\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
  if (text.length <= maxQuoteChars) return { text, truncated: false };
  return { text: `${text.slice(0, maxQuoteChars).trimEnd()}…`, truncated: true };
}

export function quoteSourceLabel(quote: ScienceQuote): string {
  const title = quote.title.replace(/\s+/g, " ").trim();
  if (quote.kind === "paper") {
    const pages = quote.page
      ? ` 第 ${quote.page}${quote.pageEnd && quote.pageEnd !== quote.page ? `–${quote.pageEnd}` : ""} 页`
      : "";
    return `文献《${title}》${pages}`;
  }
  if (quote.kind === "knowledge") return `知识卡《${title}》`;
  if (quote.kind === "manuscript") return `文稿《${title}》`;
  return `${title} 的回复`;
}

export function quoteMarkdown(quote: ScienceQuote): string {
  const body = quote.text
    .split(/\r?\n/)
    .map(line => (line.trim() ? `> ${line}` : ">"))
    .join("\n");
  const locator = quote.paperSlug ? `paperSlug: ${quote.paperSlug}` : quote.path;
  return `${body}\n>\n> —— 引自${quoteSourceLabel(quote)}${locator ? `（${locator}）` : ""}`;
}

export function buildQuotedPrompt(text: string, quote?: ScienceQuote | null): string {
  if (!quote) return text;
  return text ? `${text}\n\n${quoteMarkdown(quote)}` : quoteMarkdown(quote);
}

// 只拆末尾连续的引用块，且它前面必须是空行或开头，避免把用户正文里的普通引用误判成划词引用。
export function splitTrailingQuote(content: string): { text: string; quote: string } | null {
  const lines = content.replace(/\s+$/, "").split("\n");
  let start = lines.length;
  while (start > 0 && quoteLinePattern.test(lines[start - 1]!)) start--;
  if (start === lines.length || (start > 0 && lines[start - 1]!.trim())) return null;
  return {
    text: lines.slice(0, start).join("\n").trim(),
    quote: lines.slice(start).map(line => line.replace(/^> ?/, "")).join("\n").trim(),
  };
}
