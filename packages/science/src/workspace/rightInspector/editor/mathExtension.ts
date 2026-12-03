import { mergeAttributes, Node } from "@tiptap/core";
import katex from "katex";

function renderKatexHtml(latex: string, displayMode: boolean): string {
  const source = latex.trim();
  if (!source) {
    return displayMode ? "<span class=\"mathEmpty\">$$ 公式 $$</span>" : "<span class=\"mathEmpty\">$公式$</span>";
  }
  try {
    return katex.renderToString(source, {
      displayMode,
      throwOnError: false,
      strict: "ignore",
    });
  } catch {
    return source;
  }
}

function createMathNodeView(displayMode: boolean) {
  return ({
    node,
    editor,
    getPos,
  }: {
    node: { attrs: Record<string, unknown> };
    editor: { isEditable: boolean; chain: () => any; commands: any };
    getPos: () => number | undefined;
  }) => {
    const dom = document.createElement(displayMode ? "div" : "span");
    dom.className = displayMode ? "scienceBlockMath" : "scienceInlineMath";
    dom.contentEditable = "false";

    const previewEl = document.createElement(displayMode ? "div" : "span");
    previewEl.className = "mathRender";

    let currentLatex = String(node.attrs.latex ?? "");
    let editing = false;

    const renderPreview = () => {
      previewEl.innerHTML = renderKatexHtml(currentLatex, displayMode);
      dom.replaceChildren(previewEl);
      editing = false;
    };

    const commitLatex = (nextRaw: string) => {
      const next = nextRaw.trim();
      const pos = getPos();
      if (typeof pos === "number" && next !== currentLatex) {
        if (!next) {
          editor.chain().focus().deleteRange({ from: pos, to: pos + 1 }).run();
          return;
        }
        editor.chain().focus().setNodeSelection(pos).updateAttributes(
          displayMode ? "blockMath" : "inlineMath",
          { latex: next },
        ).run();
        currentLatex = next;
      }
      renderPreview();
    };

    const openEditor = (event: Event) => {
      event.preventDefault();
      event.stopPropagation();
      if (!editor.isEditable || editing) return;
      editing = true;

      const wrap = document.createElement(displayMode ? "div" : "span");
      wrap.className = "mathEditBox";
      const input = document.createElement(displayMode ? "textarea" : "input");
      input.className = "mathSourceInput";
      if (!displayMode && input instanceof HTMLInputElement) {
        input.type = "text";
      }
      input.value = currentLatex;
      input.placeholder = displayMode ? "输入块级 LaTeX 公式…" : "输入行内公式…";

      let done = false;
      const finish = (save: boolean) => {
        if (done) return;
        done = true;
        if (save) commitLatex(input.value);
        else renderPreview();
      };

      input.addEventListener("keydown", (e: Event) => {
        const ke = e as KeyboardEvent;
        if (ke.key === "Escape") {
          ke.preventDefault();
          finish(false);
        } else if (ke.key === "Enter" && (!displayMode || ke.metaKey || ke.ctrlKey)) {
          ke.preventDefault();
          finish(true);
        }
      });
      input.addEventListener("blur", () => finish(true));

      wrap.append(input);
      dom.replaceChildren(wrap);
      requestAnimationFrame(() => {
        input.focus();
        input.select();
      });
    };

    dom.addEventListener("click", openEditor);
    renderPreview();

    return {
      dom,
      update(updatedNode: { type: { name: string }; attrs: Record<string, unknown> }) {
        const expectedType = displayMode ? "blockMath" : "inlineMath";
        if (updatedNode.type.name !== expectedType) return false;
        currentLatex = String(updatedNode.attrs.latex ?? "");
        if (!editing) renderPreview();
        return true;
      },
      stopEvent(event: Event) {
        return editing || event.type === "click";
      },
      ignoreMutation() {
        return true;
      },
    };
  };
}

export const inlineMathExtension = Node.create({
  name: "inlineMath",
  group: "inline",
  inline: true,
  atom: true,
  selectable: true,

  addAttributes() {
    return {
      latex: {
        default: "",
        parseHTML: el => el.getAttribute("data-latex") || el.textContent || "",
        renderHTML: attrs => ({ "data-latex": attrs.latex }),
      },
    };
  },

  parseHTML() {
    return [{ tag: 'span[data-type="inline-math"]' }];
  },

  renderHTML({ HTMLAttributes }) {
    return ["span", mergeAttributes(HTMLAttributes, { "data-type": "inline-math" })];
  },

  markdownTokenName: "inlineMath",
  markdownTokenizer: {
    name: "inlineMath",
    level: "inline",
    start(src) {
      return src.indexOf("$");
    },
    tokenize(src) {
      if (src.startsWith("$$")) return undefined;
      const match = /^\$(?!\s)([^$\n]+?)(?<!\s)\$/.exec(src);
      if (!match) return undefined;
      return {
        type: "inlineMath",
        raw: match[0],
        text: match[1]!.trim(),
      };
    },
  },
  parseMarkdown(token) {
    return {
      type: "inlineMath",
      attrs: { latex: String(token.text ?? "") },
    };
  },
  renderMarkdown(node) {
    const latex = String(node.attrs?.latex ?? "").trim();
    return latex ? `$${latex}$` : "";
  },

  addNodeView() {
    return createMathNodeView(false);
  },
});

export const blockMathExtension = Node.create({
  name: "blockMath",
  group: "block",
  atom: true,
  selectable: true,

  addAttributes() {
    return {
      latex: {
        default: "",
        parseHTML: el => el.getAttribute("data-latex") || el.textContent || "",
        renderHTML: attrs => ({ "data-latex": attrs.latex }),
      },
    };
  },

  parseHTML() {
    return [{ tag: 'div[data-type="block-math"]' }];
  },

  renderHTML({ HTMLAttributes }) {
    return ["div", mergeAttributes(HTMLAttributes, { "data-type": "block-math" })];
  },

  markdownTokenName: "blockMath",
  markdownTokenizer: {
    name: "blockMath",
    level: "block",
    start(src) {
      return src.indexOf("$$");
    },
    tokenize(src) {
      const match = /^\$\$\s*\r?\n?([\s\S]+?)\r?\n?\s*\$\$(?=\s*(?:\r?\n|$))/.exec(src);
      if (!match) return undefined;
      return {
        type: "blockMath",
        raw: match[0],
        text: match[1]!.trim(),
      };
    },
  },
  parseMarkdown(token) {
    return {
      type: "blockMath",
      attrs: { latex: String(token.text ?? "") },
    };
  },
  renderMarkdown(node) {
    const latex = String(node.attrs?.latex ?? "").trim();
    return latex ? `$$\n${latex}\n$$` : "";
  },

  addNodeView() {
    return createMathNodeView(true);
  },
});
