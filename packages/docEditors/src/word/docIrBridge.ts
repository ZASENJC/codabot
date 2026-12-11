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
      const pmRows: PmNodeJson[] = block.rows.map(row => ({
        type: "tableRow",
        content: row.cells
          .filter(c => c.vMerge !== "continue")
          .map(cell => ({
            type: row.isHeader ? "tableHeader" : "tableCell",
            attrs: {
              colspan: Math.max(1, cell.gridSpan || 1),
              rowspan: 1,
            },
            content: cell.blocks.length
              ? cell.blocks.map(blockToPmNode)
              : [{ type: "paragraph", content: [] }],
          })),
      }));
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

function inlinesToPmNodes(
  inlines: WordInline[],
  extraMarks: Array<{ type: string; attrs?: Record<string, unknown> }> = [],
): PmNodeJson[] {
  const out: PmNodeJson[] = [];
  for (const item of inlines) {
    switch (item.type) {
      case "run": {
        if (!item.text) break;
        const marks = [...extraMarks, ...runStyleToPmMarks(item.style)];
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
      case "hyperlink":
        out.push(
          ...inlinesToPmNodes(item.children, [
            ...extraMarks,
            { type: "link", attrs: { href: item.href } },
          ]),
        );
        break;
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
        out.push({ type: "text", text: "\t", ...(extraMarks.length ? { marks: extraMarks } : {}) });
        break;
      case "footnoteRef":
        out.push({
          type: "text",
          text: `[${item.id}]`,
          marks: [...extraMarks, { type: "superscript" }],
        });
        break;
    }
  }
  return out;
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
  return marks;
}

/** 将 TipTap / ProseMirror 文档 JSON 还原为 `WordBlock[]`（尽量保留既有块基线属性）。 */
export function pmDocToBlocks(doc: PmNodeJson, baselineMap: Map<string, WordBlock>): WordBlock[] {
  const nodes = doc.content ?? [];
  const result: WordBlock[] = [];
  let newCounter = 1;

  const allocTempId = () => `tmp:${newCounter++}`;
  for (const node of nodes) {
    const converted = pmNodeToBlocks(node, baselineMap, allocTempId);
    result.push(...converted);
  }
  return result;
}

function pmNodeToBlocks(
  node: PmNodeJson,
  baselineMap: Map<string, WordBlock>,
  allocTempId: () => string,
): WordBlock[] {
  const existingId = typeof node.attrs?.blockId === "string" && node.attrs.blockId
    ? node.attrs.blockId
    : "";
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
    const children = (node.content ?? []).flatMap(child => pmNodeToBlocks(child, baselineMap, allocTempId));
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
        const subBlocks = pmNodeToBlocks(child, baselineMap, allocTempId);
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
    const rows: WordTableRow[] = (node.content ?? []).map((rowNode, rIdx) => {
      const cells: WordTableCell[] = (rowNode.content ?? []).map((cellNode, cIdx) => {
        const cellBlocks = (cellNode.content ?? []).flatMap(ch => pmNodeToBlocks(ch, baselineMap, allocTempId));
        return {
          blocks: cellBlocks,
          gridSpan: Math.max(1, Number(cellNode.attrs?.colspan ?? 1)),
          vMerge: "none",
          widthTwips: baseTable?.rows[rIdx]?.cells[cIdx]?.widthTwips ?? null,
          shading: baseTable?.rows[rIdx]?.cells[cIdx]?.shading ?? null,
        };
      });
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
      return (node.content ?? []).flatMap(child => pmNodeToBlocks(child, baselineMap, allocTempId));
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
        inline = { type: "hyperlink", href: linkHref, children: [inline] };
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
  return out;
}

/** 比较前后顶层块数组，仅对发生实际变化的块生成最小 `WordOp[]`。 */
export function computeWordOpsDiff(prevBlocks: WordBlock[], nextBlocks: WordBlock[]): DocOp[] {
  const ops: DocOp[] = [];
  const prevById = new Map(prevBlocks.map(b => [b.id, b]));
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
    if (prev.type !== "preservedOpaque" && JSON.stringify(prev) !== JSON.stringify(next)) {
      ops.push({ op: "word.replaceBlock", blockId: next.id, block: next });
    }
    lastKnownId = next.id;
  }
  flushInserts();

  return ops;
}
