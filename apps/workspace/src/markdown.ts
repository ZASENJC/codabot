// XSS 安全 Markdown 转 HTML 渲染器：所有文本先做 HTML 实体转义，链接与图片严格白名单协议校验。

export function escapeHtml(input: string): string {
  return input
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

export function sanitizeHref(rawUrl: string): string {
  const trimmed = rawUrl.trim();
  if (!trimmed || /[\u0000-\u0020\u007f]/.test(trimmed)) {
    return "#blocked";
  }
  if (trimmed.startsWith("#")) {
    return /^#[A-Za-z0-9_-]{1,80}$/.test(trimmed) ? trimmed : "#blocked";
  }
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol === "https:" || parsed.protocol === "http:" || parsed.protocol === "mailto:") {
      return parsed.href;
    }
  } catch {
    return "#blocked";
  }
  return "#blocked";
}

function sanitizeImageSrc(rawUrl: string): string | null {
  const trimmed = rawUrl.trim();
  if (!trimmed || /[\u0000-\u0020\u007f]/.test(trimmed)) {
    return null;
  }
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol === "https:" || parsed.protocol === "http:") {
      return parsed.href;
    }
  } catch {
    return null;
  }
  return null;
}

function renderInline(rawText: string): string {
  let out = "";
  let i = 0;

  while (i < rawText.length) {
    // 行内代码
    if (rawText[i] === "`") {
      const end = rawText.indexOf("`", i + 1);
      if (end > i + 1) {
        out += `<code>${escapeHtml(rawText.slice(i + 1, end))}</code>`;
        i = end + 1;
        continue;
      }
    }

    // 图片 ![alt](url)
    if (rawText[i] === "!" && rawText[i + 1] === "[") {
      const closeBracket = rawText.indexOf("]", i + 2);
      if (closeBracket > i + 1 && rawText[closeBracket + 1] === "(") {
        const closeParen = rawText.indexOf(")", closeBracket + 2);
        if (closeParen > closeBracket + 2) {
          const alt = rawText.slice(i + 2, closeBracket);
          const url = rawText.slice(closeBracket + 2, closeParen);
          const safeSrc = sanitizeImageSrc(url);
          if (safeSrc) {
            out += `<img src="${escapeHtml(safeSrc)}" alt="${escapeHtml(alt)}" loading="lazy" />`;
          } else {
            out += escapeHtml(rawText.slice(i, closeParen + 1));
          }
          i = closeParen + 1;
          continue;
        }
      }
    }

    // 链接 [label](url)
    if (rawText[i] === "[") {
      const closeBracket = rawText.indexOf("]", i + 1);
      if (closeBracket > i + 1 && rawText[closeBracket + 1] === "(") {
        const closeParen = rawText.indexOf(")", closeBracket + 2);
        if (closeParen > closeBracket + 2) {
          const label = rawText.slice(i + 1, closeBracket);
          const url = rawText.slice(closeBracket + 2, closeParen);
          const safeHref = sanitizeHref(url);
          out += `<a href="${escapeHtml(safeHref)}" rel="noopener noreferrer nofollow" target="_blank">${renderInline(label)}</a>`;
          i = closeParen + 1;
          continue;
        }
      }
    }

    // 加粗 **...**
    if (rawText.startsWith("**", i)) {
      const end = rawText.indexOf("**", i + 2);
      if (end > i + 2) {
        out += `<strong>${renderInline(rawText.slice(i + 2, end))}</strong>`;
        i = end + 2;
        continue;
      }
    }

    // 删除线 ~~...~~
    if (rawText.startsWith("~~", i)) {
      const end = rawText.indexOf("~~", i + 2);
      if (end > i + 2) {
        out += `<del>${renderInline(rawText.slice(i + 2, end))}</del>`;
        i = end + 2;
        continue;
      }
    }

    // 斜体 *...*
    if (rawText[i] === "*" && rawText[i + 1] !== "*") {
      const end = rawText.indexOf("*", i + 1);
      if (end > i + 1) {
        out += `<em>${renderInline(rawText.slice(i + 1, end))}</em>`;
        i = end + 1;
        continue;
      }
    }

    out += escapeHtml(rawText[i]!);
    i += 1;
  }

  return out;
}

function isTableSeparator(line: string): boolean {
  const trimmed = line.trim();
  if (!trimmed.includes("|")) return false;
  return /^\|?(\s*:?-{3,}:?\s*\|)+\s*:?-{3,}:?\s*\|?$/.test(trimmed);
}

function splitTableCells(line: string): string[] {
  const trimmed = line.trim().replace(/^\|/, "").replace(/\|$/, "");
  return trimmed.split("|").map(cell => cell.trim());
}

export function renderMarkdownToSafeHtml(markdown: string): string {
  const lines = markdown.replace(/\r\n/g, "\n").split("\n");
  const blocks: string[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i] ?? "";
    const trimmed = line.trim();

    if (!trimmed) {
      i += 1;
      continue;
    }

    // 围栏代码块
    const fenceMatch = /^```([A-Za-z0-9_-]*)\s*$/.exec(trimmed);
    if (fenceMatch) {
      const lang = fenceMatch[1] ?? "";
      const codeLines: string[] = [];
      i += 1;
      while (i < lines.length && !(lines[i] ?? "").trim().startsWith("```")) {
        codeLines.push(lines[i] ?? "");
        i += 1;
      }
      if (i < lines.length) i += 1;
      const cls = lang ? ` class="lang-${escapeHtml(lang)}"` : "";
      blocks.push(`<pre><code${cls}>${escapeHtml(codeLines.join("\n"))}</code></pre>`);
      continue;
    }

    // 标题
    const headingMatch = /^(#{1,6})\s+(.+)$/.exec(trimmed);
    if (headingMatch) {
      const level = headingMatch[1]!.length;
      blocks.push(`<h${level}>${renderInline(headingMatch[2]!)}</h${level}>`);
      i += 1;
      continue;
    }

    // 分割线
    if (/^(?:-{3,}|\*{3,}|_{3,})$/.test(trimmed)) {
      blocks.push("<hr />");
      i += 1;
      continue;
    }

    // 表格
    if (trimmed.includes("|") && i + 1 < lines.length && isTableSeparator(lines[i + 1] ?? "")) {
      const headers = splitTableCells(trimmed);
      i += 2;
      const bodyRows: string[][] = [];
      while (i < lines.length) {
        const rowLine = (lines[i] ?? "").trim();
        if (!rowLine || !rowLine.includes("|")) break;
        bodyRows.push(splitTableCells(rowLine));
        i += 1;
      }
      const headHtml = headers.map(h => `<th>${renderInline(h)}</th>`).join("");
      const bodyHtml = bodyRows
        .map(row => `<tr>${headers.map((_, idx) => `<td>${renderInline(row[idx] ?? "")}</td>`).join("")}</tr>`)
        .join("");
      blocks.push(`<div class="tableWrap"><table><thead><tr>${headHtml}</tr></thead><tbody>${bodyHtml}</tbody></table></div>`);
      continue;
    }

    // 引用块
    if (trimmed.startsWith(">")) {
      const quoteLines: string[] = [];
      while (i < lines.length && (lines[i] ?? "").trim().startsWith(">")) {
        quoteLines.push((lines[i] ?? "").trim().replace(/^>\s?/, ""));
        i += 1;
      }
      blocks.push(`<blockquote><p>${quoteLines.map(renderInline).join("<br />")}</p></blockquote>`);
      continue;
    }

    // 无序列表 / 任务列表
    if (/^[-*+]\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^[-*+]\s+/.test((lines[i] ?? "").trim())) {
        const itemText = (lines[i] ?? "").trim().replace(/^[-*+]\s+/, "");
        const taskMatch = /^\[([ xX])\]\s+(.*)$/.exec(itemText);
        if (taskMatch) {
          const checked = taskMatch[1]!.toLowerCase() === "x" ? " checked disabled" : " disabled";
          items.push(
            `<li class="taskItem"><input type="checkbox"${checked} /> <span>${renderInline(taskMatch[2]!)}</span></li>`,
          );
        } else {
          items.push(`<li>${renderInline(itemText)}</li>`);
        }
        i += 1;
      }
      blocks.push(`<ul>${items.join("")}</ul>`);
      continue;
    }

    // 有序列表
    if (/^\d+\.\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^\d+\.\s+/.test((lines[i] ?? "").trim())) {
        const itemText = (lines[i] ?? "").trim().replace(/^\d+\.\s+/, "");
        items.push(`<li>${renderInline(itemText)}</li>`);
        i += 1;
      }
      blocks.push(`<ol>${items.join("")}</ol>`);
      continue;
    }

    // 段落
    const paraLines: string[] = [];
    while (i < lines.length) {
      const current = (lines[i] ?? "").trim();
      if (
        !current ||
        current.startsWith("```") ||
        /^#{1,6}\s+/.test(current) ||
        current.startsWith(">") ||
        /^[-*+]\s+/.test(current) ||
        /^\d+\.\s+/.test(current) ||
        /^(?:-{3,}|\*{3,}|_{3,})$/.test(current)
      ) {
        break;
      }
      paraLines.push(current);
      i += 1;
    }
    blocks.push(`<p>${paraLines.map(renderInline).join("<br />")}</p>`);
  }

  return blocks.join("\n");
}
