/**
 * 检测 Markdown 正文是否包含当前所见即所得富文本编辑器无法无损往返的结构
 * （图片、脚注、链接引用定义、HTML 注释或原生 HTML 标签）。
 * 先剥离围栏代码块、行内代码与 LaTeX 数学公式后再检查，避免误报。
 */
export function hasUnsupportedRichMarkdown(markdown: string): boolean {
  if (!markdown) return false;

  const stripped = markdown
    .replace(/(^|\n)[ \t]{0,3}(`{3,}|~{3,})[^\n]*\n[\s\S]*?\n[ \t]{0,3}\2[ \t]*(?=\n|$)/g, "\n")
    .replace(/\$\$[\s\S]*?\$\$/g, " ")
    .replace(/(^|[^\\])\$[^$\n]+\$/g, "$1 ")
    .replace(/`[^`\n]+`/g, " ");

  if (/(?:^|[^\\])!\[[^\]]*\]\s*(?:\([^)]*\)|\[[^\]]*\])/.test(stripped)) {
    return true;
  }
  if (/(?:^|[^\\])\[\^[^\]\s]+\]/.test(stripped)) {
    return true;
  }
  if (/^[ \t]{0,3}\[[^\]]+\]:[ \t]+\S+/m.test(stripped)) {
    return true;
  }
  if (/<!--[\s\S]*?-->/.test(stripped)) {
    return true;
  }
  if (/<\/?[a-zA-Z][a-zA-Z0-9-]*(?:\s+[^<>]*|\/?)>/.test(stripped)) {
    return true;
  }
  return false;
}
