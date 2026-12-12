/**
 * `DocIR ↔ ProseMirror JSON` 双向映射与最小脏块 diff 生成器（`docs/codaDocsWordDesign.md` §5）。
 *
 * 只为实际发生改动的顶层块生成 `word.replaceBlock` / `word.insertBlocks` / `word.deleteBlocks`，
 * 保护未改动块与 `PreservedOpaque` 零漂移。
 */

import type {
  DocOp,
  WordBlock,
  WordInline,
  WordRunStyle,
  WordTableCell,
  WordTableRow,
} from "../types";

export interface PmNodeJson {
  type: string;
  attrs?: Record<string, unknown>;
  content?: PmNodeJson[];
  text?: string;
  marks?: Array<{ type: string; attrs?: Record<string, unknown> }>;
}

/** 将 `WordBlock[]` 转为 TipTap / ProseMirror 文档 JSON。 */
export function blocksToPmDoc(blocks: WordBlock[]): PmNodeJson {
  const content = blocks.map(blockToPmNode);
  if (content.length === 0) {
    content.push({ type: "paragraph", attrs: { blockId: "o:0" }, content: [] });
  }
  return { type: "doc", content };
}

function blockToPmNode(block: WordBlock): PmNodeJson {
  switch (block.type) {
    case "paragraph": {
      const inlines = inlinesToPmNodes(block.inlines);
      const attrs: Record<string, unknown> = {
        blockId: block.id,
        styleId: block.styleId ?? null,
        listInfo: block.listInfo ?? null,
        sectionBreak: Boolean(block.sectionBreak),
        textAlign: block.align ?? "left",
      };
      if (block.headingLevel && block.headingLevel >= 1 && block.headingLevel <= 6) {
        return {
          type: "heading",
          attrs: { ...attrs, level: block.headingLevel },
          content: inlines,
        };
      }
      return {
        type: "paragraph",
        attrs,
        content: inlines,
      };
    }
    case "table": {
      const pmRows: PmNodeJson[] = block.rows.map((row, rIdx) => {
        const pmCells: PmNodeJson[] = [];
        let colCursor = 0;
        for (const cell of row.cells) {
          const span = Math.max(1, cell.gridSpan || 1);
          if (cell.vMerge !== "continue") {
            let rowspan = 1;
            if (cell.vMerge === "restart") {
              for (let nextR = rIdx + 1; nextR < block.rows.length; nextR += 1) {
                const below = findCellAtLogicalCol(block.rows[nextR]!, colCursor);
                if (below && below.vMerge === "continue") {
                  rowspan += 1;
                } else {
                  break;
                }
              }
            }
            pmCells.push({
              type: row.isHeader ? "tableHeader" : "tableCell",
              attrs: {
                colspan: span,
                rowspan,
              },
              content: cell.blocks.length
                ? cell.blocks.map(blockToPmNode)
                : [{ type: "paragraph", content: [] }],
            });
          }
          colCursor += span;
        }
        return {
          type: "tableRow",
          content: pmCells,
        };
      });
      return {
        type: "table",
        attrs: { blockId: block.id },
        content: pmRows.length
          ? pmRows
          : [{ type: "tableRow", content: [{ type: "tableCell", content: [{ type: "paragraph" }] }] }],
      };
    }
    case "contentControl":
      return {
        type: "contentControl",
        attrs: {
          blockId: block.id,
          tag: block.tag ?? null,
          alias: block.alias ?? null,
        },
        content: block.children.length
          ? block.children.map(blockToPmNode)
          : [{ type: "paragraph", content: [] }],
      };
    case "pageBreak":
      return { type: "wordPageBreak", attrs: { blockId: block.id } };
    case "preservedOpaque":
      return {
        type: "preservedOpaque",
        attrs: {
          blockId: block.id,
          reason: block.reason,
          fallbackText: block.fallbackText ?? "",
          revisionIds: block.revisionIds ?? [],
        },
      };
  }
}

type PmMark = { type: string; attrs?: Record<string, unknown> };

function mergePmMarks(baseMarks: PmMark[], addedMarks: PmMark[]): PmMark[] {
  const out: PmMark[] = [];
  let metaIdx = -1;
  for (const mark of [...baseMarks, ...addedMarks]) {
    if (mark.type === "wordRunMeta") {
      if (metaIdx === -1) {
        metaIdx = out.length;
        out.push({
          type: "wordRunMeta",
          attrs: {
            fontFamily: null,
            fontSizeHalfPt: null,
            color: null,
            charStyleId: null,
            linkRelId: null,
            ...(mark.attrs ?? {}),
          },
        });
      } else {
        const prev = out[metaIdx]!.attrs ?? {};
        const next = mark.attrs ?? {};
        const merged: Record<string, unknown> = { ...prev };
        for (const [k, v] of Object.entries(next)) {
          if (v !== null && v !== undefined) merged[k] = v;
        }
        out[metaIdx] = { type: "wordRunMeta", attrs: merged };
      }
    } else {
      out.push(mark);
    }
  }
  return out;
}

function inlinesToPmNodes(
  inlines: WordInline[],
  extraMarks: PmMark[] = [],
): PmNodeJson[] {
  const out: PmNodeJson[] = [];
  for (const item of inlines) {
    switch (item.type) {
      case "run": {
        if (!item.text) break;
        const marks = mergePmMarks(extraMarks, runStyleToPmMarks(item.style));
        out.push({
          type: "text",
          text: item.text,
          ...(marks.length ? { marks } : {}),
        });
        break;
      }
      case "image":
        out.push({
          type: "wordImage",
          attrs: {
            assetId: item.assetId,
            relId: item.relId ?? null,
            target: item.target ?? null,
            widthEmu: item.widthEmu,
            heightEmu: item.heightEmu,
            alt: item.alt ?? "",
          },
        });
        break;
      case "hyperlink": {
        const added: PmMark[] = [{ type: "link", attrs: { href: item.href } }];
        if (item.relId) {
          added.push({ type: "wordRunMeta", attrs: { linkRelId: item.relId } });
        }
        const linkMarks = mergePmMarks(extraMarks, added);
        out.push(...inlinesToPmNodes(item.children, linkMarks));
        break;
      }
      case "revisionIns":
        out.push(
          ...inlinesToPmNodes(item.children, [
            ...extraMarks,
            {
              type: "trackChange",
              attrs: {
                changeKind: "ins",
                revId: item.revId,
                author: item.author,
                dateIso: item.dateIso,
              },
            },
          ]),
        );
        break;
      case "revisionDel":
        out.push(
          ...inlinesToPmNodes(item.children, [
            ...extraMarks,
            {
              type: "trackChange",
              attrs: {
                changeKind: "del",
                revId: item.revId,
                author: item.author,
                dateIso: item.dateIso,
              },
            },
          ]),
        );
        break;
      case "anchor":
        out.push({
          type: "wordAnchor",
          attrs: {
            kind: item.kind,
            anchorId: item.anchorId,
            edge: item.edge,
            name: item.name ?? null,
          },
        });
        break;
      case "lineBreak":
        out.push({ type: "hardBreak" });
        break;
      case "tab":
        out.push({ type: "wordTab" });
        break;
      case "footnoteRef":
        out.push({
          type: "wordFootnoteRef",
          attrs: { footnoteId: item.id },
        });
        break;
    }
  }
  return out;
}

function findCellAtLogicalCol(row: WordTableRow, targetCol: number): WordTableCell | undefined {
  let cursor = 0;
  for (const cell of row.cells) {
    const span = Math.max(1, cell.gridSpan || 1);
    if (cursor === targetCol) return cell;
    if (cursor > targetCol) return undefined;
    cursor += span;
  }
  return undefined;
}

function runStyleToPmMarks(style?: WordRunStyle): Array<{ type: string; attrs?: Record<string, unknown> }> {
  if (!style) return [];
  const marks: Array<{ type: string; attrs?: Record<string, unknown> }> = [];
  if (style.bold) marks.push({ type: "bold" });
  if (style.italic) marks.push({ type: "italic" });
  if (style.underline) marks.push({ type: "underline" });
  if (style.strike) marks.push({ type: "strike" });
  if (style.code) marks.push({ type: "code" });
  if (style.superscript) marks.push({ type: "superscript" });
  if (style.subscript) marks.push({ type: "subscript" });
  if (style.highlight) marks.push({ type: "highlight", attrs: { color: style.highlight } });
  if (style.fontFamily || style.fontSizeHalfPt || style.color || style.charStyleId) {
    marks.push({
      type: "wordRunMeta",
      attrs: {
        fontFamily: style.fontFamily ?? null,
        fontSizeHalfPt: style.fontSizeHalfPt ?? null,
        color: style.color ?? null,
        charStyleId: style.charStyleId ?? null,
        linkRelId: null,
      },
    });
  }
  return marks;
}

/** 将 TipTap / ProseMirror 文档 JSON 还原为 `WordBlock[]`（尽量保留既有块基线属性并防御重复 blockId）。 */
export function pmDocToBlocks(doc: PmNodeJson, baselineMap: Map<string, WordBlock>): WordBlock[] {
  const nodes = doc.content ?? [];
  const result: WordBlock[] = [];
  const seenIds = new Set<string>();
  let newCounter = 1;

  const allocTempId = () => `tmp:${newCounter++}`;
  for (const node of nodes) {
    const converted = pmNodeToBlocks(node, baselineMap, allocTempId, seenIds);
    result.push(...converted);
  }
  return result;
}

function pmNodeToBlocks(
  node: PmNodeJson,
  baselineMap: Map<string, WordBlock>,
  allocTempId: () => string,
  seenIds: Set<string>,
): WordBlock[] {
  const rawExistingId = typeof node.attrs?.blockId === "string" && node.attrs.blockId
    ? node.attrs.blockId
    : "";
  // 防止回车拆段或粘贴复制出重复 blockId 覆盖前段内容
  const existingId = rawExistingId && !seenIds.has(rawExistingId) ? rawExistingId : "";
  if (existingId) seenIds.add(existingId);
  const id = existingId || allocTempId();
  const base = existingId ? baselineMap.get(existingId) : undefined;

  if (node.type === "preservedOpaque") {
    if (base && base.type === "preservedOpaque") return [base];
    return [
      {
        type: "preservedOpaque",
        id,
        reason: String(node.attrs?.reason || "OleObject"),
        fallbackText: typeof node.attrs?.fallbackText === "string" ? node.attrs.fallbackText : null,
        revisionIds: Array.isArray(node.attrs?.revisionIds) ? (node.attrs.revisionIds as number[]) : [],
      },
    ];
  }

  if (node.type === "wordPageBreak" || node.type === "horizontalRule") {
    return [{ type: "pageBreak", id }];
  }

  if (node.type === "contentControl") {
    const children = (node.content ?? []).flatMap(child => pmNodeToBlocks(child, baselineMap, allocTempId, seenIds));
    return [
      {
        type: "contentControl",
        id,
        tag: typeof node.attrs?.tag === "string" ? node.attrs.tag : null,
        alias: typeof node.attrs?.alias === "string" ? node.attrs.alias : null,
        children,
      },
    ];
  }

  if (node.type === "bulletList" || node.type === "orderedList") {
    const ordered = node.type === "orderedList";
    const items: WordBlock[] = [];
    for (const li of node.content ?? []) {
      for (const child of li.content ?? []) {
        const subBlocks = pmNodeToBlocks(child, baselineMap, allocTempId, seenIds);
        for (const blk of subBlocks) {
          if (blk.type === "paragraph") {
            blk.listInfo = blk.listInfo ?? {
              numId: ordered ? 2 : 1,
              ilvl: 0,
              ordered,
              format: ordered ? "decimal" : "bullet",
            };
          }
          items.push(blk);
        }
      }
    }
    return items;
  }

  if (node.type === "table") {
    const baseTable = base?.type === "table" ? base : undefined;
    const rawRows = node.content ?? [];
    // 记录正在向下跨行的纵向合并占位（列索引 -> { remaining, gridSpan }）
    const activeVMerges = new Map<number, { remaining: number; gridSpan: number }>();
    const rows: WordTableRow[] = rawRows.map((rowNode, rIdx) => {
      const cells: WordTableCell[] = [];
      let colCursor = 0;

      const emitPendingContinuations = () => {
        while (activeVMerges.has(colCursor)) {
          const entry = activeVMerges.get(colCursor)!;
          const baseCell = baseTable?.rows[rIdx] ? findCellAtLogicalCol(baseTable.rows[rIdx]!, colCursor) : undefined;
          cells.push({
            blocks: [],
            gridSpan: entry.gridSpan,
            vMerge: "continue",
            widthTwips: baseCell?.widthTwips ?? null,
            shading: baseCell?.shading ?? null,
          });
          if (entry.remaining <= 1) {
            activeVMerges.delete(colCursor);
          } else {
            activeVMerges.set(colCursor, { remaining: entry.remaining - 1, gridSpan: entry.gridSpan });
          }
          colCursor += entry.gridSpan;
        }
      };

      for (const cellNode of rowNode.content ?? []) {
        emitPendingContinuations();
        const gridSpan = Math.max(1, Number(cellNode.attrs?.colspan ?? 1));
        const rowspan = Math.max(1, Number(cellNode.attrs?.rowspan ?? 1));
        const baseCell = baseTable?.rows[rIdx] ? findCellAtLogicalCol(baseTable.rows[rIdx]!, colCursor) : undefined;
        const cellBlocks = (cellNode.content ?? []).flatMap(ch => pmNodeToBlocks(ch, baselineMap, allocTempId, seenIds));
        cells.push({
          blocks: cellBlocks,
          gridSpan,
          vMerge: rowspan > 1 ? "restart" : "none",
          widthTwips: baseCell?.widthTwips ?? null,
          shading: baseCell?.shading ?? null,
        });
        if (rowspan > 1) {
          activeVMerges.set(colCursor, { remaining: rowspan - 1, gridSpan });
        }
        colCursor += gridSpan;
      }
      emitPendingContinuations();

      const isHeader = (rowNode.content ?? []).some(c => c.type === "tableHeader");
      return { cells, isHeader };
    });
    return [
      {
        type: "table",
        id,
        colWidthsTwips: baseTable?.colWidthsTwips ?? [],
        rows,
        borders: baseTable?.borders ?? {},
      },
    ];
  }

  if (node.type === "heading" || node.type === "paragraph" || node.type === "blockquote" || node.type === "codeBlock") {
    if (node.type === "blockquote") {
      return (node.content ?? []).flatMap(child => pmNodeToBlocks(child, baselineMap, allocTempId, seenIds));
    }
    const basePara = base?.type === "paragraph" ? base : undefined;
    const headingLevel = node.type === "heading" ? Number(node.attrs?.level ?? 1) : null;
    const rawAlign = String(node.attrs?.textAlign ?? basePara?.align ?? "left");
    const align = rawAlign === "center" || rawAlign === "right" || rawAlign === "justify" ? rawAlign : "left";
    const inlines = node.type === "codeBlock"
      ? [{ type: "run" as const, text: extractPmText(node), style: { code: true } }]
      : pmNodesToInlines(node.content ?? []);

    return [
      {
        type: "paragraph",
        id,
        styleId: headingLevel
          ? `Heading${headingLevel}`
          : (typeof node.attrs?.styleId === "string" ? node.attrs.styleId : basePara?.styleId ?? null),
        headingLevel,
        listInfo: (node.attrs?.listInfo as typeof basePara extends undefined ? never : any) ?? basePara?.listInfo ?? null,
        align,
        indent: basePara?.indent ?? { leftTwips: 0, rightTwips: 0, firstLineTwips: 0, hangingTwips: 0 },
        spacing: basePara?.spacing ?? {},
        sectionBreak: Boolean(node.attrs?.sectionBreak ?? basePara?.sectionBreak ?? false),
        inlines,
      },
    ];
  }

  return [];
}

function extractPmText(node: PmNodeJson): string {
  if (node.text) return node.text;
  return (node.content ?? []).map(extractPmText).join("\n");
}

function pmNodesToInlines(nodes: PmNodeJson[]): WordInline[] {
  const out: WordInline[] = [];
  for (const node of nodes) {
    if (node.type === "hardBreak") {
      out.push({ type: "lineBreak" });
      continue;
    }
    if (node.type === "wordTab") {
      out.push({ type: "tab" });
      continue;
    }
    if (node.type === "wordFootnoteRef") {
      out.push({ type: "footnoteRef", id: Number(node.attrs?.footnoteId ?? 1) });
      continue;
    }
    if (node.type === "wordAnchor") {
      out.push({
        type: "anchor",
        kind: String(node.attrs?.kind || "bookmark"),
        anchorId: Number(node.attrs?.anchorId ?? 0),
        edge: (node.attrs?.edge as "start" | "end" | "point") || "point",
        name: typeof node.attrs?.name === "string" ? node.attrs.name : null,
      });
      continue;
    }
    if (node.type === "wordImage") {
      out.push({
        type: "image",
        assetId: String(node.attrs?.assetId || ""),
        relId: typeof node.attrs?.relId === "string" ? node.attrs.relId : null,
        target: typeof node.attrs?.target === "string" ? node.attrs.target : null,
        widthEmu: Number(node.attrs?.widthEmu ?? 3657600),
        heightEmu: Number(node.attrs?.heightEmu ?? 2743200),
        alt: String(node.attrs?.alt || ""),
      });
      continue;
    }
    if (node.type === "text" && typeof node.text === "string") {
      const style: WordRunStyle = {};
      let linkHref: string | null = null;
      let linkRelId: string | null = null;
      let trackMark: { kind: "ins" | "del"; revId: number; author: string; dateIso: string } | null = null;

      for (const mark of node.marks ?? []) {
        if (mark.type === "bold") style.bold = true;
        else if (mark.type === "italic") style.italic = true;
        else if (mark.type === "underline") style.underline = true;
        else if (mark.type === "strike") style.strike = true;
        else if (mark.type === "code") style.code = true;
        else if (mark.type === "superscript") style.superscript = true;
        else if (mark.type === "subscript") style.subscript = true;
        else if (mark.type === "highlight" && typeof mark.attrs?.color === "string") {
          style.highlight = mark.attrs.color;
        } else if (mark.type === "wordRunMeta") {
          if (typeof mark.attrs?.fontFamily === "string" && mark.attrs.fontFamily) style.fontFamily = mark.attrs.fontFamily;
          if (typeof mark.attrs?.fontSizeHalfPt === "number" && mark.attrs.fontSizeHalfPt > 0) {
            style.fontSizeHalfPt = mark.attrs.fontSizeHalfPt;
          }
          if (typeof mark.attrs?.color === "string" && mark.attrs.color) style.color = mark.attrs.color;
          if (typeof mark.attrs?.charStyleId === "string" && mark.attrs.charStyleId) {
            style.charStyleId = mark.attrs.charStyleId;
          }
          if (typeof mark.attrs?.linkRelId === "string" && mark.attrs.linkRelId) {
            linkRelId = mark.attrs.linkRelId;
          }
        } else if (mark.type === "link" && typeof mark.attrs?.href === "string") {
          linkHref = mark.attrs.href;
        } else if (mark.type === "trackChange") {
          trackMark = {
            kind: mark.attrs?.changeKind === "del" ? "del" : "ins",
            revId: Number(mark.attrs?.revId ?? 0),
            author: String(mark.attrs?.author || ""),
            dateIso: String(mark.attrs?.dateIso || ""),
          };
        }
      }

      let inline: WordInline = { type: "run", text: node.text, style };
      if (linkHref) {
        inline = { type: "hyperlink", href: linkHref, ...(linkRelId ? { relId: linkRelId } : {}), children: [inline] };
      }
      if (trackMark) {
        inline = trackMark.kind === "del"
          ? {
              type: "revisionDel",
              revId: trackMark.revId,
              author: trackMark.author,
              dateIso: trackMark.dateIso,
              children: [inline],
            }
          : {
              type: "revisionIns",
              revId: trackMark.revId,
              author: trackMark.author,
              dateIso: trackMark.dateIso,
              children: [inline],
            };
      }
      out.push(inline);
    }
  }
  return coalesceAdjacentInlines(out);
}

function coalesceAdjacentInlines(inlines: WordInline[]): WordInline[] {
  const out: WordInline[] = [];
  for (const raw of inlines) {
    let item: WordInline = raw;
    if (item.type === "hyperlink") {
      item = { ...item, children: coalesceAdjacentInlines(item.children) };
    } else if (item.type === "revisionIns") {
      item = { ...item, children: coalesceAdjacentInlines(item.children) };
    } else if (item.type === "revisionDel") {
      item = { ...item, children: coalesceAdjacentInlines(item.children) };
    }
    const prev = out[out.length - 1];
    if (
      prev
      && prev.type === "run"
      && item.type === "run"
      && JSON.stringify(canonicalizeValue(prev.style)) === JSON.stringify(canonicalizeValue(item.style))
    ) {
      out[out.length - 1] = { ...prev, text: prev.text + item.text };
    } else if (
      prev
      && prev.type === "hyperlink"
      && item.type === "hyperlink"
      && prev.href === item.href
      && (prev.relId ?? null) === (item.relId ?? null)
    ) {
      out[out.length - 1] = {
        ...prev,
        children: coalesceAdjacentInlines([...prev.children, ...item.children]),
      };
    } else if (
      prev
      && prev.type === "revisionIns"
      && item.type === "revisionIns"
      && prev.revId === item.revId
      && prev.author === item.author
      && prev.dateIso === item.dateIso
    ) {
      out[out.length - 1] = {
        ...prev,
        children: coalesceAdjacentInlines([...prev.children, ...item.children]),
      };
    } else if (
      prev
      && prev.type === "revisionDel"
      && item.type === "revisionDel"
      && prev.revId === item.revId
      && prev.author === item.author
      && prev.dateIso === item.dateIso
    ) {
      out[out.length - 1] = {
        ...prev,
        children: coalesceAdjacentInlines([...prev.children, ...item.children]),
      };
    } else {
      out.push(item);
    }
  }
  return out;
}

function canonicalizeValue(val: unknown): unknown {
  if (val === null || val === undefined) return null;
  if (Array.isArray(val)) return val.map(canonicalizeValue);
  if (typeof val === "object") {
    const rec = val as Record<string, unknown>;
    const out: Record<string, unknown> = {};
    for (const k of Object.keys(rec).sort()) {
      const v = rec[k];
      if (v === undefined || v === null || v === false) continue;
      if (typeof v === "object" && !Array.isArray(v) && Object.keys(v as object).length === 0) continue;
      out[k] = canonicalizeValue(v);
    }
    return out;
  }
  return val;
}

export function canonicalBlockSignature(block: WordBlock): string {
  return JSON.stringify(canonicalizeValue(block));
}

export function buildCanonicalBlockSignatures(blocks: WordBlock[]): Map<string, string> {
  return new Map(blocks.map(b => [b.id, canonicalBlockSignature(b)]));
}

/** 比较前后顶层块数组，仅对发生实际变化的块生成最小 `WordOp[]`（经过相同 PM 投影消除往返键序/缺省值差异）。 */
export function computeWordOpsDiff(
  prevBlocks: WordBlock[],
  nextBlocks: WordBlock[],
  overrideBaselineSigs?: Map<string, string>,
): DocOp[] {
  const ops: DocOp[] = [];
  const prevById = new Map(prevBlocks.map(b => [b.id, b]));
  // 将 prevBlocks 经由相同的 blocksToPmDoc → pmDocToBlocks 投影作为等价基线，确保未编辑块 100% 幂等零误报
  const projectedPrev = pmDocToBlocks(blocksToPmDoc(prevBlocks), prevById);
  const projectedPrevSig = buildCanonicalBlockSignatures(projectedPrev);
  const nextKnownIds = new Set(nextBlocks.filter(b => prevById.has(b.id)).map(b => b.id));

  // 1. 删除被移除的既有块（跳过只读 PreservedOpaque，除非用户显式确认）
  const deletedIds: string[] = [];
  for (const prev of prevBlocks) {
    if (!nextKnownIds.has(prev.id) && prev.type !== "preservedOpaque") {
      deletedIds.push(prev.id);
    }
  }
  if (deletedIds.length > 0) {
    ops.push({ op: "word.deleteBlocks", blockIds: deletedIds });
  }

  // 2. 替换内容变更的既有块 + 收集紧跟在某个锚点后的新增块
  let lastKnownId: string | null = null;
  let pendingInserts: WordBlock[] = [];

  const flushInserts = () => {
    if (pendingInserts.length === 0) return;
    ops.push({
      op: "word.insertBlocks",
      afterBlockId: lastKnownId,
      blocks: pendingInserts,
    });
    pendingInserts = [];
  };

  for (const next of nextBlocks) {
    const prev = prevById.get(next.id);
    if (!prev) {
      pendingInserts.push(next);
      continue;
    }
    flushInserts();
    const baseSig = overrideBaselineSigs?.get(next.id) ?? projectedPrevSig.get(next.id) ?? canonicalBlockSignature(prev);
    if (prev.type !== "preservedOpaque" && baseSig !== canonicalBlockSignature(next)) {
      ops.push({ op: "word.replaceBlock", blockId: next.id, block: next });
    }
    lastKnownId = next.id;
  }
  flushInserts();

  return ops;
}
