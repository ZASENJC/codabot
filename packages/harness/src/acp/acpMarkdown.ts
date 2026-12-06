// 轻量安全的 Markdown 渲染：先转义 HTML，再仅输出受控标签，用于 ACP 文本回复展示。

function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function renderInline(line: string): string {
  const escaped = escapeHtml(line);
  return escaped
    .replace(/`([^`]+)`/g, '<code class="acpInlineCode">$1</code>')
    .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
    .replace(/\*([^*]+)\*/g, "<em>$1</em>")
    .replace(
      /\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/g,
      '<a href="$2" target="_blank" rel="noopener noreferrer">$1</a>',
    );
}

export function renderAcpMarkdown(source: string): string {
  if (!source) return "";
  const blocks: string[] = [];
  const fencePattern = /```([^\n`]*)\n([\s\S]*?)```/g;
  let cursor = 0;

  const pushProse = (segment: string) => {
    const lines = segment.split(/\r?\n/);
    let inList = false;
    const out: string[] = [];
    const closeList = () => {
      if (inList) {
        out.push("</ul>");
        inList = false;
      }
    };
    for (const rawLine of lines) {
      const trimmed = rawLine.trim();
      if (!trimmed) {
        closeList();
        continue;
      }
      const heading = trimmed.match(/^(#{1,4})\s+(.+)$/);
      if (heading) {
        closeList();
        const level = heading[1]!.length + 1;
        out.push(`<h${Math.min(level, 5)} class="acpHeading">${renderInline(heading[2]!)}</h${Math.min(level, 5)}>`);
        continue;
      }
      const bullet = trimmed.match(/^[-*]\s+(.+)$/);
      if (bullet) {
        if (!inList) {
          out.push('<ul class="acpList">');
          inList = true;
        }
        out.push(`<li>${renderInline(bullet[1]!)}</li>`);
        continue;
      }
      closeList();
      out.push(`<p class="acpParagraph">${renderInline(rawLine)}</p>`);
    }
    closeList();
    if (out.length) blocks.push(out.join(""));
  };

  for (const match of source.matchAll(fencePattern)) {
    const idx = match.index ?? 0;
    if (idx > cursor) pushProse(source.slice(cursor, idx));
    const lang = escapeHtml((match[1] ?? "").trim());
    const code = escapeHtml((match[2] ?? "").replace(/\n$/, ""));
    blocks.push(
      `<pre class="acpCodeBlock">${lang ? `<span class="acpCodeLang">${lang}</span>` : ""}<code>${code}</code></pre>`,
    );
    cursor = idx + match[0].length;
  }
  if (cursor < source.length) pushProse(source.slice(cursor));
  return blocks.join("");
}
