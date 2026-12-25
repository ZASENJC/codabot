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
  atomicGroup: number[];
};

export type MatchedSuggestionAnchor = {
  id: string;
  matched: boolean;
  ambiguous?: boolean;
  from: number;
  to: number;
};

export type MatchedSourceSuggestionAnchor = {
  id: string;
  matched: boolean;
  ambiguous?: boolean;
  start: number;
  end: number;
};

export type SuggestionDiffHandlers = {
  onAccept: (suggestionId: string) => void;
  onReject: (suggestion: ManuscriptSuggestion) => void;
  onFocus?: (suggestion: ManuscriptSuggestion) => void;
  canAccept?: () => boolean;
};

function appendMapped(
  map: DocTextMap,
  text: string,
  startPos: number,
  endPos: number,
  uniformStep: boolean,
  atomicGroupId = 0,
) {
  for (let i = 0; i < text.length; i++) {
    map.text += text[i]!;
    map.atomicGroup.push(atomicGroupId);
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
  const map: DocTextMap = { text: "", posAt: [], endPosAt: [], atomicGroup: [] };
  let nextAtomicGroup = 1;

  const walkBlock = (node: PmNode, startPos: number, isTopLevel: boolean) => {
    if (node.isText) {
      appendMapped(map, node.text ?? "", startPos, startPos + node.nodeSize, true);
      return;
    }
    if (node.type.name === "hardBreak") {
      appendMapped(map, "\n", startPos, startPos + node.nodeSize, false, nextAtomicGroup++);
      return;
    }
    if (node.type.name === "scienceCitation") {
      const md = formatPandocCitation(
        String(node.attrs.citeKey ?? ""),
        String(node.attrs.locator ?? ""),
      );
      appendMapped(map, md, startPos, startPos + node.nodeSize, false, nextAtomicGroup++);
      return;
    }
    if (node.type.name === "inlineMath") {
      const latex = String(node.attrs.latex ?? "").trim();
      appendMapped(map, latex ? `$${latex}$` : "", startPos, startPos + node.nodeSize, false, nextAtomicGroup++);
      return;
    }
    if (node.type.name === "blockMath") {
      const latex = String(node.attrs.latex ?? "").trim();
      if (map.text && !map.text.endsWith("\n")) {
        appendMapped(map, "\n\n", startPos, startPos, false);
      }
      appendMapped(map, latex ? `$$\n${latex}\n$$` : "", startPos, startPos + node.nodeSize, false, nextAtomicGroup++);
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
    idx = hit + 1;
  }
  return spans;
}

function isAtomicBoundaryValid(docMap: DocTextMap, startIdx: number, endIdx: number): boolean {
  if (startIdx < 0 || endIdx <= startIdx || endIdx > docMap.atomicGroup.length) return false;
  if (
    startIdx > 0
    && docMap.atomicGroup[startIdx]! !== 0
    && docMap.atomicGroup[startIdx - 1] === docMap.atomicGroup[startIdx]
  ) {
    return false;
  }
  if (
    endIdx < docMap.atomicGroup.length
    && docMap.atomicGroup[endIdx - 1]! !== 0
    && docMap.atomicGroup[endIdx] === docMap.atomicGroup[endIdx - 1]
  ) {
    return false;
  }
  return true;
}

function scoreContextSnippet(window: string, rawCtx: string | undefined, fromEnd: boolean): number {
  const raw = rawCtx?.trim() ?? "";
  if (raw) {
    if (fromEnd ? window.endsWith(raw) : window.startsWith(raw)) return 4;
    if (window.includes(raw)) return 2;
  }
  const clean = rawCtx ? stripMarkdownSyntaxWithMap(rawCtx).plain.trim() : "";
  if (clean) {
    if (fromEnd ? window.endsWith(clean) : window.startsWith(clean)) return 4;
    if (window.includes(clean)) return 2;
  }
  return 0;
}

function scoreContextMatch(
  docText: string,
  startIdx: number,
  endIdx: number,
  ctxBefore?: string,
  ctxAfter?: string,
): number {
  let score = 0;
  const beforeLen = Math.max(ctxBefore?.trim().length ?? 0, 0);
  const afterLen = Math.max(ctxAfter?.trim().length ?? 0, 0);
  if (beforeLen > 0) {
    const window = docText.slice(Math.max(0, startIdx - beforeLen - 24), startIdx);
    score += scoreContextSnippet(window, ctxBefore, true);
  }
  if (afterLen > 0) {
    const window = docText.slice(endIdx, Math.min(docText.length, endIdx + afterLen + 24));
    score += scoreContextSnippet(window, ctxAfter, false);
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

type NormalizedMarkdown = { text: string; startAt: number[]; endAt: number[] };

// 抹平富文本重新导出 Markdown 时的写法差异（空白与空行、表格补位与分隔线长度、无序列表标记），并记录每个字符在原文中的起止位置。
function normalizeMarkdownWithMap(input: string): NormalizedMarkdown {
  let text = "";
  const startAt: number[] = [];
  const endAt: number[] = [];
  for (const match of input.matchAll(/[^\S\n]*\|[^\S\n]*|(?<bullet>(?<=^[^\S\n]*)[*+](?=[^\S\n]))|-{3,}|\s+|\S/gm)) {
    const raw = match[0];
    if (raw.includes("|")) text += "|";
    else if (match.groups?.bullet) text += "-";
    else if (raw.startsWith("---")) text += "-";
    else if (/\s/.test(raw)) text += raw.includes("\n") ? "\n" : " ";
    else text += raw;
    startAt.push(match.index);
    endAt.push(match.index + raw.length);
  }
  return { text, startAt, endAt };
}

// 同一份正文会连续匹配多条建议，只归一一次。
let lastNormalized: { input: string; value: NormalizedMarkdown } | undefined;

function normalizeSource(input: string): NormalizedMarkdown {
  if (lastNormalized?.input !== input) lastNormalized = { input, value: normalizeMarkdownWithMap(input) };
  return lastNormalized.value;
}

export function matchSuggestionInText(
  text: string,
  suggestion: ManuscriptSuggestion,
): MatchedSourceSuggestionAnchor {
  const miss: MatchedSourceSuggestionAnchor = { id: suggestion.id, matched: false, start: 0, end: 0 };
  if (!text || !suggestion.originalText) return miss;
  let spans = findSpans(text, suggestion.originalText);
  if (!spans.length) {
    // 富文本编辑后全文会重新导出，只差写法的仍视为同一处原文。
    const needle = normalizeMarkdownWithMap(suggestion.originalText.trim()).text;
    const source = normalizeSource(text);
    spans = findSpans(source.text, needle).map(([start, end]) => [source.startAt[start]!, source.endAt[end - 1]!]);
  }
  if (!spans.length) return miss;
  const picked = pickUniqueSpan(text, spans, suggestion.contextBefore, suggestion.contextAfter);
  if (!picked.span) return { ...miss, ambiguous: picked.ambiguous };
  return { id: suggestion.id, matched: true, start: picked.span[0], end: picked.span[1] };
}

export function matchSuggestionInDoc(
  docMap: DocTextMap,
  suggestion: ManuscriptSuggestion,
): MatchedSuggestionAnchor {
  const miss: MatchedSuggestionAnchor = { id: suggestion.id, matched: false, from: 0, to: 0 };
  if (!docMap.text || !suggestion.originalText) return miss;

  const toPmRange = (startIdx: number, endIdx: number): MatchedSuggestionAnchor => {
    if (startIdx < 0 || endIdx <= startIdx || endIdx - 1 >= docMap.endPosAt.length) return miss;
    if (!isAtomicBoundaryValid(docMap, startIdx, endIdx)) return miss;
    const from = docMap.posAt[startIdx]!;
    const to = docMap.endPosAt[endIdx - 1]!;
    if (to <= from) return miss;
    return { id: suggestion.id, matched: true, from, to };
  };

  // 1) 先用全部精确候选与上下文唯一确定目标，再校验是否跨越公式/引文等原子节点边界，防止过滤后误选别处文本。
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

          const allowAccept = handlers.canAccept ? handlers.canAccept() : true;
          if (allowAccept) {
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
            bar.append(badge, rationale, acceptBtn, rejectBtn);
          } else {
            bar.append(badge, rationale, rejectBtn);
          }
          card.append(ins, bar);
          card.addEventListener("click", () => handlers.onFocus?.(item));
          return card;
        },
        {
          side: 1,
          key: `diff-widget-${item.id}-${isActive ? "1" : "0"}-${handlers.canAccept ? (handlers.canAccept() ? "1" : "0") : "1"}`,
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
