import { Extension } from "@tiptap/core";
import type { Node as PmNode } from "@tiptap/pm/model";
import { Plugin, PluginKey } from "@tiptap/pm/state";
import { Decoration, DecorationSet } from "@tiptap/pm/view";
import type { ManuscriptSuggestion } from "../../../api";
import { formatPandocCitation } from "./citationExtension";

export const suggestionDiffPluginKey = new PluginKey<SuggestionDiffPluginState>("scienceSuggestionDiff");

export type SuggestionDiffPluginState = {
  suggestions: ManuscriptSuggestion[];
  activeId: string | null;
  decorations: DecorationSet;
};

export type DocTextMap = {
  text: string;
  posAt: number[];
  endPosAt: number[];
};

export type MatchedSuggestionAnchor = {
  id: string;
  matched: boolean;
  ambiguous?: boolean;
  from: number;
  to: number;
};

export type SuggestionDiffHandlers = {
  onAccept: (suggestionId: string) => void;
  onReject: (suggestion: ManuscriptSuggestion) => void;
  onFocus?: (suggestion: ManuscriptSuggestion) => void;
};

function appendMapped(map: DocTextMap, text: string, startPos: number, endPos: number, uniformStep: boolean) {
  for (let i = 0; i < text.length; i++) {
    map.text += text[i]!;
    if (uniformStep) {
      map.posAt.push(startPos + i);
      map.endPosAt.push(startPos + i + 1);
    } else {
      map.posAt.push(startPos);
      map.endPosAt.push(endPos);
    }
  }
}

export function buildDocTextMap(doc: PmNode): DocTextMap {
  const map: DocTextMap = { text: "", posAt: [], endPosAt: [] };

  const walkBlock = (node: PmNode, startPos: number, isTopLevel: boolean) => {
    if (node.isText) {
      appendMapped(map, node.text ?? "", startPos, startPos + node.nodeSize, true);
      return;
    }
    if (node.type.name === "hardBreak") {
      appendMapped(map, "\n", startPos, startPos + node.nodeSize, false);
      return;
    }
    if (node.type.name === "scienceCitation") {
      const md = formatPandocCitation(
        String(node.attrs.citeKey ?? ""),
        String(node.attrs.locator ?? ""),
      );
      appendMapped(map, md, startPos, startPos + node.nodeSize, false);
      return;
    }
    if (node.type.name === "inlineMath") {
      const latex = String(node.attrs.latex ?? "").trim();
      appendMapped(map, latex ? `$${latex}$` : "", startPos, startPos + node.nodeSize, false);
      return;
    }
    if (node.type.name === "blockMath") {
      const latex = String(node.attrs.latex ?? "").trim();
      if (map.text && !map.text.endsWith("\n")) {
        appendMapped(map, "\n\n", startPos, startPos, false);
      }
      appendMapped(map, latex ? `$$\n${latex}\n$$` : "", startPos, startPos + node.nodeSize, false);
      return;
    }

    if (node.isBlock && !isTopLevel && map.text && !map.text.endsWith("\n")) {
      appendMapped(map, "\n", startPos, startPos, false);
    }

    let offset = 0;
    node.forEach((child, childOffset) => {
      const childAbsStart = node.type.name === "doc" ? childOffset : startPos + 1 + childOffset;
      walkBlock(child, childAbsStart, false);
      offset = childOffset + child.nodeSize;
    });
    void offset;

    if (node.isBlock && node.type.name !== "doc" && map.text && !map.text.endsWith("\n")) {
      const endPos = startPos + node.nodeSize;
      appendMapped(map, "\n", endPos, endPos, false);
    }
  };

  walkBlock(doc, 0, true);
  return map;
}

function stripMarkdownSyntaxWithMap(input: string): { plain: string; indexMap: number[] } {
  let plain = "";
  const indexMap: number[] = [];
  let i = 0;
  let atLineStart = true;

  while (i < input.length) {
    const ch = input[i]!;
    if (ch === "\r") {
      i++;
      continue;
    }
    if (atLineStart) {
      const linePrefixMatch = /^(?:#{1,6}\s+|>\s+|[-*+]\s+|\d+\.\s+)/.exec(input.slice(i));
      if (linePrefixMatch) {
        i += linePrefixMatch[0].length;
        atLineStart = false;
        continue;
      }
    }
    if ((input.startsWith("**", i) || input.startsWith("__", i) || input.startsWith("~~", i) || input.startsWith("==", i))) {
      i += 2;
      atLineStart = false;
      continue;
    }
    if (ch === "*" || ch === "_" || ch === "`") {
      i += 1;
      atLineStart = false;
      continue;
    }
    plain += ch;
    indexMap.push(i);
    atLineStart = ch === "\n";
    i++;
  }
  return { plain, indexMap };
}

function findSpans(haystack: string, needle: string): Array<[number, number]> {
  if (!needle) return [];
  const spans: Array<[number, number]> = [];
  let idx = 0;
  while (idx <= haystack.length) {
    const hit = haystack.indexOf(needle, idx);
    if (hit < 0) break;
    spans.push([hit, hit + needle.length]);
    idx = hit + needle.length;
  }
  return spans;
}

function scoreContextMatch(
  docText: string,
  startIdx: number,
  endIdx: number,
  ctxBefore?: string,
  ctxAfter?: string,
): number {
  let score = 0;
  const beforeClean = ctxBefore ? stripMarkdownSyntaxWithMap(ctxBefore).plain.trim() : "";
  const afterClean = ctxAfter ? stripMarkdownSyntaxWithMap(ctxAfter).plain.trim() : "";
  if (beforeClean) {
    const window = docText.slice(Math.max(0, startIdx - beforeClean.length - 24), startIdx);
    if (window.endsWith(beforeClean)) score += 4;
    else if (window.includes(beforeClean)) score += 2;
  }
  if (afterClean) {
    const window = docText.slice(endIdx, Math.min(docText.length, endIdx + afterClean.length + 24));
    if (window.startsWith(afterClean)) score += 4;
    else if (window.includes(afterClean)) score += 2;
  }
  return score;
}

function pickUniqueSpan(
  docText: string,
  spans: Array<[number, number]>,
  ctxBefore?: string,
  ctxAfter?: string,
): { span: [number, number] | null; ambiguous: boolean } {
  if (!spans.length) return { span: null, ambiguous: false };
  if (spans.length === 1) return { span: spans[0]!, ambiguous: false };
  const scored = spans
    .map(span => ({
      span,
      score: scoreContextMatch(docText, span[0], span[1], ctxBefore, ctxAfter),
    }))
    .sort((a, b) => b.score - a.score);
  if (scored[0]!.score > 0 && scored[0]!.score > scored[1]!.score) {
    return { span: scored[0]!.span, ambiguous: false };
  }
  return { span: null, ambiguous: true };
}

export function matchSuggestionInDoc(
  docMap: DocTextMap,
  suggestion: ManuscriptSuggestion,
): MatchedSuggestionAnchor {
  const miss: MatchedSuggestionAnchor = { id: suggestion.id, matched: false, from: 0, to: 0 };
  if (!docMap.text || !suggestion.originalText) return miss;

  const toPmRange = (startIdx: number, endIdx: number): MatchedSuggestionAnchor => {
    if (startIdx < 0 || endIdx <= startIdx || endIdx - 1 >= docMap.endPosAt.length) return miss;
    const from = docMap.posAt[startIdx]!;
    const to = docMap.endPosAt[endIdx - 1]!;
    if (to <= from) return miss;
    return { id: suggestion.id, matched: true, from, to };
  };

  // 1) 直接在映射文本中查找精确原串（无格式差异时最精准）。
  const exactSpans = findSpans(docMap.text, suggestion.originalText);
  if (exactSpans.length > 0) {
    const picked = pickUniqueSpan(docMap.text, exactSpans, suggestion.contextBefore, suggestion.contextAfter);
    return picked.span ? toPmRange(picked.span[0], picked.span[1]) : { ...miss, ambiguous: picked.ambiguous };
  }

  // 2) 去 Markdown 格式标记匹配（处理 **加粗** / # 标题 / 引用前缀等）。
  const needleStripped = stripMarkdownSyntaxWithMap(suggestion.originalText).plain.trim();
  if (!needleStripped) return miss;
  const plainSpans = findSpans(docMap.text, needleStripped);
  if (!plainSpans.length) return miss;

  const picked = pickUniqueSpan(docMap.text, plainSpans, suggestion.contextBefore, suggestion.contextAfter);
  return picked.span ? toPmRange(picked.span[0], picked.span[1]) : { ...miss, ambiguous: picked.ambiguous };
}

function sourceBadgeLabel(source?: string): string {
  if (source === "roundtable") return "圆桌审校";
  if (source === "mcp") return "MCP 建议";
  if (source === "bot") return "Coda 建议";
  return "AI 修改建议";
}

function buildDiffDecorations(
  doc: PmNode,
  suggestions: readonly ManuscriptSuggestion[],
  activeId: string | null,
  handlers: SuggestionDiffHandlers,
): DecorationSet {
  const pending = suggestions.filter(s => s.status === "pending");
  if (!pending.length) return DecorationSet.empty;

  const docMap = buildDocTextMap(doc);
  const decorations: Decoration[] = [];

  for (const item of pending) {
    const anchor = matchSuggestionInDoc(docMap, item);
    if (!anchor.matched) continue;

    const isActive = item.id === activeId;
    decorations.push(
      Decoration.inline(anchor.from, anchor.to, {
        class: isActive ? "scienceDiffDel active" : "scienceDiffDel",
        "data-suggestion-id": item.id,
      }),
    );

    decorations.push(
      Decoration.widget(
        anchor.to,
        () => {
          const card = document.createElement("span");
          card.className = isActive ? "scienceDiffWidget active" : "scienceDiffWidget";
          card.contentEditable = "false";
          card.dataset.suggestionId = item.id;

          const ins = document.createElement("span");
          ins.className = "diffInsText";
          ins.textContent = item.replacement.trim() ? item.replacement : "（建议删除此段）";

          const bar = document.createElement("span");
          bar.className = "diffMetaRow";

          const badge = document.createElement("span");
          badge.className = "diffSourceBadge";
          badge.textContent = sourceBadgeLabel(item.source);

          const rationale = document.createElement("span");
          rationale.className = "diffRationale";
          rationale.textContent = item.rationale;
          rationale.title = item.rationale;

          const acceptBtn = document.createElement("button");
          acceptBtn.type = "button";
          acceptBtn.className = "diffActionBtn accept";
          acceptBtn.textContent = "接受";
          acceptBtn.title = "接受此条修改建议并写入文稿";
          acceptBtn.addEventListener("mousedown", e => {
            e.preventDefault();
            e.stopPropagation();
          });
          acceptBtn.addEventListener("click", e => {
            e.preventDefault();
            e.stopPropagation();
            handlers.onAccept(item.id);
          });

          const rejectBtn = document.createElement("button");
          rejectBtn.type = "button";
          rejectBtn.className = "diffActionBtn reject";
          rejectBtn.textContent = "拒绝";
          rejectBtn.title = "拒绝此条修改建议";
          rejectBtn.addEventListener("mousedown", e => {
            e.preventDefault();
            e.stopPropagation();
          });
          rejectBtn.addEventListener("click", e => {
            e.preventDefault();
            e.stopPropagation();
            handlers.onReject(item);
          });

          bar.append(badge, rationale, acceptBtn, rejectBtn);
          card.append(ins, bar);
          card.addEventListener("click", () => handlers.onFocus?.(item));
          return card;
        },
        {
          side: 1,
          key: `diff-widget-${item.id}-${isActive ? "1" : "0"}`,
          stopEvent: () => true,
          ignoreSelection: true,
        },
      ),
    );
  }

  return DecorationSet.create(doc, decorations);
}

export const suggestionDiffExtension = Extension.create<SuggestionDiffHandlers>({
  name: "scienceSuggestionDiff",

  addOptions() {
    return {
      onAccept: () => {},
      onReject: () => {},
    };
  },

  addProseMirrorPlugins() {
    const handlers = this.options;
    return [
      new Plugin<SuggestionDiffPluginState>({
        key: suggestionDiffPluginKey,
        state: {
          init: () => ({
            suggestions: [],
            activeId: null,
            decorations: DecorationSet.empty,
          }),
          apply(tr, prev) {
            const meta = tr.getMeta(suggestionDiffPluginKey) as
              | { suggestions?: ManuscriptSuggestion[]; activeId?: string | null }
              | undefined;
            if (meta) {
              const nextSuggestions = meta.suggestions ?? prev.suggestions;
              const nextActiveId = meta.activeId !== undefined ? meta.activeId : prev.activeId;
              return {
                suggestions: nextSuggestions,
                activeId: nextActiveId,
                decorations: buildDiffDecorations(tr.doc, nextSuggestions, nextActiveId, handlers),
              };
            }
            if (tr.docChanged && prev.suggestions.length) {
              return {
                ...prev,
                decorations: buildDiffDecorations(tr.doc, prev.suggestions, prev.activeId, handlers),
              };
            }
            return prev;
          },
        },
        props: {
          decorations(state) {
            return suggestionDiffPluginKey.getState(state)?.decorations ?? DecorationSet.empty;
          },
        },
      }),
    ];
  },
});
