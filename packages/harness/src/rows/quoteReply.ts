import type { HarnessQuoteItem } from "../host";

// 中栏会话划词引用回复：单条最大字数、最多附带条数、纯文本规范化、Markdown 引用拼装与气泡前导引用块拆分。
// ACT: 单次引用上限 4000 字、单条消息最多附带 8 条引用；超长内容截断后标注，避免撑爆输入区或终端粘贴。
export const maxQuoteChars = 4000;
export const maxAttachedQuotes = 8;

const quoteLinePattern = /^>(?: |$)/;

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

export function quoteDedupKey(quote: Pick<HarnessQuoteItem, "text">): string {
  return quote.text;
}

export function createQuoteItem(text: string, source?: string, truncated?: boolean): HarnessQuoteItem {
  return {
    id: `hq-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
    text,
    ...(source ? { source } : {}),
    ...(truncated ? { truncated: true } : {}),
  };
}

export function formatQuoteBlock(text: string): string {
  return text
    .split(/\r?\n/)
    .map(line => (line.trim() ? `> ${line}` : ">"))
    .join("\n");
}

export function formatQuotedPrompt(reply: string, quotes: readonly Pick<HarnessQuoteItem, "text">[]): string {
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

// 只拆开篇连续的 Markdown 引用块（各块间以空行隔开，且块内空行带 `>`），
// 与正文之间必须有空行；默认要求正文非空，带附件时允许正文为空，避免误拆普通 `>` 文本。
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
    // 引用块结束处若不是文末，后面必须是空行，否则整段视为普通正文不拆分。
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
