import { mergeAttributes, Node } from "@tiptap/core";
import type { SciencePaper } from "../../../api";

export type CitationHoverDetail = {
  citeKey: string;
  locator: string;
  pos: number;
  rect: DOMRect;
};

export type CitationExtensionOptions = {
  getPapers: () => readonly SciencePaper[];
  onHoverEnter?: (detail: CitationHoverDetail) => void;
  onHoverLeave?: () => void;
  onClick?: (detail: CitationHoverDetail) => void;
};

export function parseCitationLocatorPages(locator: string): { page?: number; pageEnd?: number } {
  const clean = locator.trim();
  if (!clean) return {};
  const rangeMatch = /(?:pp?\.?|第)\s*(\d+)\s*[-–—~到至]\s*(\d+)/i.exec(clean);
  if (rangeMatch) {
    const start = Number.parseInt(rangeMatch[1]!, 10);
    const end = Number.parseInt(rangeMatch[2]!, 10);
    if (start > 0) return { page: start, pageEnd: end >= start ? end : undefined };
  }
  const singleMatch = /(?:pp?\.?|第)\s*(\d+)/i.exec(clean);
  if (singleMatch) {
    const page = Number.parseInt(singleMatch[1]!, 10);
    if (page > 0) return { page };
  }
  return {};
}

export function formatCitationChipLabel(
  citeKey: string,
  locator: string,
  papers: readonly SciencePaper[],
): string {
  const matched = papers.find(
    p =>
      p.citeKey?.toLowerCase() === citeKey.toLowerCase()
      || p.slug.toLowerCase() === citeKey.toLowerCase(),
  );
  let head = `@${citeKey}`;
  if (matched) {
    const firstAuthor = matched.authors[0]?.trim();
    const shortAuthor = firstAuthor
      ? (firstAuthor.includes(",") ? firstAuthor.split(",")[0]!.trim() : firstAuthor.split(/\s+/).pop() || firstAuthor)
      : "";
    if (shortAuthor && matched.year) {
      head = `${shortAuthor}${matched.authors.length > 1 ? " 等" : ""}, ${matched.year}`;
    } else if (shortAuthor) {
      head = shortAuthor;
    } else if (matched.title) {
      head = matched.title.slice(0, 18);
    }
  }
  return locator.trim() ? `${head}, ${locator.trim()}` : head;
}

export function formatPandocCitation(citeKey: string, locator?: string): string {
  const cleanKey = citeKey.trim().replace(/^@/, "");
  const cleanLocator = locator?.trim() ?? "";
  return cleanLocator ? `[@${cleanKey}, ${cleanLocator}]` : `[@${cleanKey}]`;
}

export const scienceCitationExtension = Node.create<CitationExtensionOptions>({
  name: "scienceCitation",
  group: "inline",
  inline: true,
  atom: true,
  selectable: true,

  addOptions() {
    return {
      getPapers: () => [],
    };
  },

  addAttributes() {
    return {
      citeKey: {
        default: "",
        parseHTML: el => el.getAttribute("data-cite-key") || "",
        renderHTML: attrs => ({ "data-cite-key": attrs.citeKey }),
      },
      locator: {
        default: "",
        parseHTML: el => el.getAttribute("data-locator") || "",
        renderHTML: attrs => (attrs.locator ? { "data-locator": attrs.locator } : {}),
      },
    };
  },

  parseHTML() {
    return [{ tag: 'span[data-type="science-citation"]' }];
  },

  renderHTML({ HTMLAttributes }) {
    return ["span", mergeAttributes(HTMLAttributes, { "data-type": "science-citation" })];
  },

  markdownTokenName: "scienceCitation",
  markdownTokenizer: {
    name: "scienceCitation",
    level: "inline",
    start(src) {
      return src.indexOf("[@");
    },
    tokenize(src) {
      const match = /^\[@([A-Za-z0-9_.:-]+)(?:\s*,\s*([^\]\r\n]+?))?\]/.exec(src);
      if (!match) return undefined;
      return {
        type: "scienceCitation",
        raw: match[0],
        citeKey: match[1]!.trim(),
        locator: (match[2] ?? "").trim(),
      };
    },
  },
  parseMarkdown(token) {
    const rawToken = token as { citeKey?: string; locator?: string };
    return {
      type: "scienceCitation",
      attrs: {
        citeKey: String(rawToken.citeKey ?? ""),
        locator: String(rawToken.locator ?? ""),
      },
    };
  },
  renderMarkdown(node) {
    return formatPandocCitation(
      String(node.attrs?.citeKey ?? ""),
      String(node.attrs?.locator ?? ""),
    );
  },

  addNodeView() {
    return ({ node, getPos }) => {
      const dom = document.createElement("span");
      dom.className = "scienceCitationChip";
      dom.contentEditable = "false";

      let citeKey = String(node.attrs.citeKey ?? "");
      let locator = String(node.attrs.locator ?? "");

      const syncContent = () => {
        const papers = this.options.getPapers();
        dom.dataset.citeKey = citeKey;
        if (locator) dom.dataset.locator = locator;
        else delete dom.dataset.locator;
        dom.textContent = formatCitationChipLabel(citeKey, locator, papers);
        dom.title = formatPandocCitation(citeKey, locator);
      };

      const buildDetail = (): CitationHoverDetail | null => {
        const pos = getPos();
        if (typeof pos !== "number") return null;
        return {
          citeKey,
          locator,
          pos,
          rect: dom.getBoundingClientRect(),
        };
      };

      dom.addEventListener("mouseenter", () => {
        const detail = buildDetail();
        if (detail) this.options.onHoverEnter?.(detail);
      });
      dom.addEventListener("mouseleave", () => {
        this.options.onHoverLeave?.();
      });
      dom.addEventListener("click", event => {
        event.preventDefault();
        event.stopPropagation();
        const detail = buildDetail();
        if (detail) this.options.onClick?.(detail);
      });

      syncContent();

      return {
        dom,
        update(updatedNode) {
          if (updatedNode.type.name !== "scienceCitation") return false;
          citeKey = String(updatedNode.attrs.citeKey ?? "");
          locator = String(updatedNode.attrs.locator ?? "");
          syncContent();
          return true;
        },
        ignoreMutation() {
          return true;
        },
      };
    };
  },
});
