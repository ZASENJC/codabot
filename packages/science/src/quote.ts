// 划词引用：出处描述、提问拼装与用户气泡中的引用块拆分。
// 提问格式固定为「问题在前、Markdown 引用块在后」，会话标题取提问开头，因此不会被引用原文占据。

export type ScienceQuoteKind = "paper" | "knowledge" | "manuscript" | "reply";

export type ScienceQuote = {
  id?: string;
  text: string;
  comment?: string;
  kind: ScienceQuoteKind;
  title: string;
  path?: string;
  paperSlug?: string;
  sourceMessageId?: string;
  page?: number;
  pageEnd?: number;
  truncated?: boolean;
};

export type ScienceQuoteAction = "ask" | "explain" | "translate" | "saveCard" | "insertManuscript";

export const maxAttachedQuotes = 8;

export const multiQuoteDirective = "请按引用编号逐条回应以下每条引用及其绑定的对应评论：";

export function quoteDedupKey(quote: ScienceQuote): string {
  const loc = quote.paperSlug || quote.path || quote.sourceMessageId || quote.title;
  return `${quote.kind}|${loc}|${quote.page ?? ""}|${quote.pageEnd ?? ""}|${quote.text.slice(0, 120)}`;
}

export function quoteShortBadge(quote: ScienceQuote): string {
  const shortTitle = quote.title.replace(/\s+/g, " ").trim().slice(0, 20);
  if (quote.kind === "paper") {
    const pages = quote.page
      ? ` p.${quote.page}${quote.pageEnd && quote.pageEnd !== quote.page ? `-${quote.pageEnd}` : ""}`
      : "";
    return `文献《${shortTitle}》${pages}`;
  }
  if (quote.kind === "knowledge") return `知识卡《${shortTitle}》`;
  if (quote.kind === "manuscript") return `文稿《${shortTitle}》`;
  return `回复·${shortTitle}`;
}

export type RewritePresetId = "polish" | "condense" | "expand" | "translateEn" | "custom";

export const rewritePresetInstructions: Record<Exclude<RewritePresetId, "custom">, string> = {
  polish: "润色学术表达：保留原意、论证逻辑、数学公式与 Pandoc 引文标记 `[@...]`，提升术语准确性、句式衔接与学术规范性。",
  condense: "精简凝练：在不丢失核心论点、实证数据与 `[@...]` 引文标记的前提下，删去冗余修饰，使行文更紧凑有力。",
  expand: "深化论证：补足推理过渡、机制阐释与方法边界说明，保留已有公式与 `[@...]` 引文标记，不要凭空捏造数据或文献。",
  translateEn: "译为规范学术英文（若原文为英文则译为严谨学术中文）：严格保留数学公式与 `[@...]` 引文标记。",
};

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

export function formatQuoteTooltip(quote: ScienceQuote): string {
  const parts = [quoteSourceLabel(quote), quote.text.slice(0, 140)];
  if (quote.comment?.trim()) {
    parts.push(`评论：${quote.comment.trim()}`);
  }
  return parts.join("\n");
}

export function buildQuotedPrompt(
  text: string,
  quote?: ScienceQuote | readonly ScienceQuote[] | null,
): string {
  const overall = text.trim();
  if (!quote) return overall;
  const list = (Array.isArray(quote) ? quote : [quote]).map(item => ({
    ...item,
    comment: item.comment?.trim() || undefined,
  }));
  if (!list.length) return overall;
  if (list.length === 1 && !list[0]!.comment) {
    const md = quoteMarkdown(list[0]!);
    return overall ? `${overall}\n\n${md}` : md;
  }
  const numbered = list
    .map((item, idx) => {
      const commentLine = item.comment ? `\n对应评论：${item.comment}` : "";
      return `[引用 ${idx + 1}]\n${quoteMarkdown(item)}${commentLine}`;
    })
    .join("\n\n");
  const block = list.length > 1 ? `${multiQuoteDirective}\n\n${numbered}` : numbered;
  return overall ? `${overall}\n\n${block}` : block;
}

const quotedBlockAnchorPattern = /(?:^|\n\n)(?:请按引用编号逐条回应以下每条引用及其绑定的对应评论：\n\n)?\[引用 1\]\n>/;

export function stripQuotedPromptTail(content: string, quoteCount?: number): string {
  if (!content) return "";
  if (quoteCount && quoteCount >= 1) {
    const markerIdx = content.search(quotedBlockAnchorPattern);
    if (markerIdx >= 0) {
      return content.slice(0, markerIdx).trim();
    }
  }
  if (quoteCount === 1) {
    const single = splitTrailingQuote(content);
    if (single) return single.text;
  }
  return content.trim();
}

export function hydrateQuotesFromContent(
  content: string,
  quotes?: readonly ScienceQuote[],
): ScienceQuote[] | undefined {
  if (!quotes?.length) return undefined;
  return quotes.map((q, idx) => {
    const existing = q.comment?.trim();
    if (existing) return existing === q.comment ? q : { ...q, comment: existing };
    if (!content) return q;
    const sectionPattern = new RegExp(
      `\\[引用 ${idx + 1}\\]\\n[\\s\\S]*?\\n对应评论：([\\s\\S]+?)(?=\\n\\n\\[引用 \\d+\\]\\n>|$)`,
    );
    const match = sectionPattern.exec(content);
    const parsed = match?.[1]?.trim();
    return parsed ? { ...q, comment: parsed } : q;
  });
}

export function formatCiteSyntax(citeKey: string, page?: number, pageEnd?: number): string {
  const cleanKey = citeKey.trim().replace(/^@/, "");
  if (!cleanKey) return "";
  if (page && page > 0) {
    if (pageEnd && pageEnd > page) {
      return `[@${cleanKey}, pp. ${page}-${pageEnd}]`;
    }
    return `[@${cleanKey}, p. ${page}]`;
  }
  return `[@${cleanKey}]`;
}

export function formatManuscriptQuoteBlock(quote: ScienceQuote, citeKey?: string): string {
  const lines = quote.text.split(/\r?\n/).map(line => (line.trim() ? `> ${line}` : ">"));
  const citation = citeKey ? formatCiteSyntax(citeKey, quote.page, quote.pageEnd) : "";
  if (citation) {
    return `${lines.join("\n")} ${citation}\n`;
  }
  const sourceTail = quote.path ? `（引自${quoteSourceLabel(quote)}：${quote.path}）` : `（引自${quoteSourceLabel(quote)}）`;
  return `${lines.join("\n")}\n>\n> —— ${sourceTail}\n`;
}

export function buildManuscriptRewritePrompt(params: {
  path: string;
  selectedText: string;
  instruction: string;
  contextBefore?: string;
  contextAfter?: string;
}): string {
  const ctxLines: string[] = [];
  if (params.contextBefore?.trim()) ctxLines.push(`前文上下文：${params.contextBefore.trim()}`);
  if (params.contextAfter?.trim()) ctxLines.push(`后文上下文：${params.contextAfter.trim()}`);
  return [
    `请针对文稿 \`${params.path}\` 中的选中段落给出修改建议。`,
    `改写要求：${params.instruction.trim()}`,
    "执行约束：先如需要可调用 `scienceManuscript(action: \"read\")` 核对上下文，然后**必须**调用 `scienceManuscript(action: \"proposeEdit\", path, edits: [{ originalText, replacement, rationale, contextBefore, contextAfter }], source: \"chat\")` 提交内联修改建议，严禁自行编造文献引文或忽略原有的 `[@citeKey]` 标记。",
    ...ctxLines,
    "",
    "待改写原文片段：",
    "```markdown",
    params.selectedText,
    "```",
  ].join("\n");
}

export function buildManuscriptRoundtablePrompt(params: {
  path: string;
  selectedText: string;
  focus?: string;
}): string {
  return [
    `请对文稿 \`${params.path}\` 的以下段落开展异构多模型圆桌挑刺与论证审查：`,
    params.focus?.trim() ? `重点关注：${params.focus.trim()}` : "重点关注：论证逻辑跳跃、实证证据链、隐含前提漏洞、术语严谨性及可检验的改写方向。",
    "请在输出中给出具体可落地的文字修订建议（后续将由作者手动一键转为文稿内联修改建议）。",
    "",
    "待挑刺段落：",
    "```markdown",
    params.selectedText,
    "```",
  ].join("\n");
}

export function buildRoundtableToSuggestionPrompt(params: {
  path: string;
  synthesisContent: string;
}): string {
  return [
    `请基于以下圆桌主持收束结论，为文稿 \`${params.path}\` 生成可直接逐条审阅的内联修改建议。`,
    "步骤：1) 先调用 `scienceManuscript(action: \"read\", path)` 查看当前文稿原文；2) 挑出最需要修订的段落，调用 `scienceManuscript(action: \"proposeEdit\", path, edits, source: \"roundtable\")` 提交带精确 `originalText` 与 `rationale`（概括圆桌分歧与修改依据）的建议列表；3) 不要捏造原文中不存在的文本。",
    "",
    "圆桌主持收束结论：",
    params.synthesisContent,
  ].join("\n");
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
