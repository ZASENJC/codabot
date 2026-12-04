function stripFencedCodeBlocks(markdown: string): string {
  const lines = markdown.split(/\r?\n/);
  const kept: string[] = [];
  let fenceChar: "`" | "~" | "" = "";
  let fenceLen = 0;

  for (const line of lines) {
    let indent = 0;
    while (indent < 3 && indent < line.length && line[indent] === " ") indent++;
    const body = line.slice(indent);

    if (!fenceChar) {
      if (body.startsWith("```")) {
        let len = 0;
        while (len < body.length && body[len] === "`") len++;
        if (len >= 3 && !body.slice(len).includes("`")) {
          fenceChar = "`";
          fenceLen = len;
          continue;
        }
      } else if (body.startsWith("~~~")) {
        let len = 0;
        while (len < body.length && body[len] === "~") len++;
        if (len >= 3) {
          fenceChar = "~";
          fenceLen = len;
          continue;
        }
      }
      kept.push(line);
      continue;
    }

    let closeLen = 0;
    while (closeLen < body.length && body[closeLen] === fenceChar) closeLen++;
    if (closeLen >= fenceLen && body.slice(closeLen).trim().length === 0) {
      fenceChar = "";
      fenceLen = 0;
    }
  }

  return kept.join("\n");
}

function stripDelimitedSpans(input: string, delim: string, singleCharRunOnly: boolean): string {
  let out = "";
  let i = 0;
  while (i < input.length) {
    if (delim === "`" && input[i] === "`") {
      let run = 0;
      while (i + run < input.length && input[i + run] === "`") run++;
      let search = i + run;
      let closeIdx = -1;
      while (search < input.length) {
        if (input[search] === "\n") break;
        if (input[search] === "`") {
          let closeRun = 0;
          while (search + closeRun < input.length && input[search + closeRun] === "`") closeRun++;
          if (closeRun === run) {
            closeIdx = search + closeRun;
            break;
          }
          search += closeRun;
        } else {
          search++;
        }
      }
      if (closeIdx > 0) {
        out += " ";
        i = closeIdx;
        continue;
      }
      out += input.slice(i, i + run);
      i += run;
      continue;
    }
    if (delim === "$$" && input.startsWith("$$", i)) {
      const closeIdx = input.indexOf("$$", i + 2);
      if (closeIdx >= 0) {
        out += " ";
        i = closeIdx + 2;
        continue;
      }
    }
    void singleCharRunOnly;
    out += input[i]!;
    i++;
  }
  return out;
}

/**
 * 检测 Markdown 正文是否包含当前所见即所得富文本编辑器无法无损往返的结构
 * （图片、脚注、链接引用定义、HTML 注释或原生 HTML 标签）。
 * 先以线性扫描剥离围栏代码块、行内代码与 LaTeX 数学公式后再检查，避免误报与正则回溯。
 */
export function hasUnsupportedRichMarkdown(markdown: string): boolean {
  if (!markdown) return false;

  const noFence = stripFencedCodeBlocks(markdown);
  const noCode = stripDelimitedSpans(noFence, "`", true);
  const noBlockMath = stripDelimitedSpans(noCode, "$$", false);
  const stripped = noBlockMath.replace(/(^|[^\\])\$[^$\n]+\$/g, "$1 ");

  if (/(?:^|[^\\])(?:\\\\)*!\[/.test(stripped)) {
    return true;
  }
  if (/(?:^|[^\\])(?:\\\\)*\[\^[^\]\s]+\]/.test(stripped)) {
    return true;
  }
  if (/^[ \t]{0,3}\[(?:\\[^\n]|[^\\\]\n])+\]:[ \t]+\S+/m.test(stripped)) {
    return true;
  }
  const commentOpen = stripped.indexOf("<!--");
  if (commentOpen >= 0 && stripped.indexOf("-->", commentOpen + 4) >= 0) {
    return true;
  }
  if (/<\/?[a-zA-Z][a-zA-Z0-9-]*(?:\s[^<>]*|\/?)>/.test(stripped)) {
    return true;
  }
  return false;
}
