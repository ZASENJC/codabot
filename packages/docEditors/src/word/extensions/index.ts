/**
 * Word 编辑器自定义 TipTap 3 节点与标记工厂（`docs/codaDocsWordDesign.md` §5）。
 *
 * 所有 TipTap 构造器（`Node`、`Mark`、`StarterKit`、`Table` 等）均从 `DocHost.loadTiptap()` 动态取得，
 * 不在 `@coda/doc-editors` 内直接静态导入 `@tiptap/*`，且关闭 TipTap 内置历史以由 Rust 会话权威掌控撤销重做。
 */

import type { DocTiptapModules } from "../../types";

type AnyRecord = Record<string, any>;

export function buildWordTiptapExtensions(
  tiptap: DocTiptapModules,
  resolveAssetUrl: (assetId: string) => string,
): unknown[] {
  const core = tiptap.core as AnyRecord;
  const NodeCtor = core.Node;
  const MarkCtor = core.Mark;
  const starterKitMod = tiptap.starterKit as AnyRecord;
  const StarterKit = starterKitMod.StarterKit ?? starterKitMod.default;

  // 段落与标题扩展附加稳定 blockId 属性，确保 DocIR ↔ ProseMirror 双向精确追踪脏块
  const blockIdExtension = core.Extension.create({
    name: "wordBlockId",
    addGlobalAttributes() {
      return [
        {
          types: ["paragraph", "heading", "table"],
          attributes: {
            blockId: {
              default: null,
              keepOnSplit: false,
              parseHTML: (el: HTMLElement) => el.getAttribute("data-block-id"),
              renderHTML: (attrs: AnyRecord) =>
                attrs.blockId ? { "data-block-id": attrs.blockId } : {},
            },
            styleId: { default: null },
            listInfo: { default: null },
            sectionBreak: { default: false, keepOnSplit: false },
          },
        },
      ];
    },
  });

  // 1. preservedOpaqueNode：SmartArt / OMML / OLE / Chart / 格式修订 / 表格修订 / 跨段域的不可编辑占位卡
  const preservedOpaqueNode = NodeCtor.create({
    name: "preservedOpaque",
    group: "block",
    atom: true,
    selectable: true,
    draggable: false,
    addAttributes() {
      return {
        blockId: { default: "" },
        reason: { default: "OleObject" },
        fallbackText: { default: "" },
        revisionIds: { default: [] },
      };
    },
    parseHTML() {
      return [{ tag: "div[data-word-opaque]" }];
    },
    renderHTML({ HTMLAttributes }: { HTMLAttributes: AnyRecord }) {
      const reason = String(HTMLAttributes.reason || "受保护块");
      const fallback = String(HTMLAttributes.fallbackText || "");
      return [
        "div",
        {
          "data-word-opaque": "1",
          "data-block-id": HTMLAttributes.blockId || "",
          class: "wordOpaqueNode",
          contenteditable: "false",
        },
        ["span", { class: "wordOpaqueBadge" }, `只读保留块 · ${reason}`],
        ...(fallback ? [["p", { class: "wordOpaquePreview" }, fallback]] : []),
      ];
    },
  });

  // 2. anchorNode：跨块结构（书签 / 批注范围 / 权限）的零宽行内原子标记，随所在位置保留
  const anchorNode = NodeCtor.create({
    name: "wordAnchor",
    group: "inline",
    inline: true,
    atom: true,
    selectable: false,
    addAttributes() {
      return {
        kind: { default: "bookmark" },
        anchorId: { default: 0 },
        edge: { default: "point" },
        name: { default: null },
      };
    },
    parseHTML() {
      return [{ tag: "span[data-word-anchor]" }];
    },
    renderHTML({ HTMLAttributes }: { HTMLAttributes: AnyRecord }) {
      return [
        "span",
        {
          "data-word-anchor": String(HTMLAttributes.kind || "bookmark"),
          "data-anchor-id": String(HTMLAttributes.anchorId ?? 0),
          "data-anchor-edge": String(HTMLAttributes.edge || "point"),
          class: "wordAnchorAtom",
        },
      ];
    },
  });

  // 3. contentControlNode：块级 w:sdt 内容控件容器（内部段落可改文字，不可拆出）
  const contentControlNode = NodeCtor.create({
    name: "contentControl",
    group: "block",
    content: "block+",
    defining: true,
    addAttributes() {
      return {
        blockId: { default: "" },
        tag: { default: null },
        alias: { default: null },
      };
    },
    parseHTML() {
      return [{ tag: "div[data-word-sdt]" }];
    },
    renderHTML({ HTMLAttributes }: { HTMLAttributes: AnyRecord }) {
      return [
        "div",
        {
          "data-word-sdt": HTMLAttributes.tag || "1",
          "data-block-id": HTMLAttributes.blockId || "",
          class: "wordContentControl",
        },
        0,
      ];
    },
  });

  // 4. pageBreakNode：显式分页符
  const pageBreakNode = NodeCtor.create({
    name: "wordPageBreak",
    group: "block",
    atom: true,
    addAttributes() {
      return {
        blockId: { default: "" },
      };
    },
    parseHTML() {
      return [{ tag: "hr[data-word-page-break]" }];
    },
    renderHTML({ HTMLAttributes }: { HTMLAttributes: AnyRecord }) {
      return [
        "hr",
        {
          "data-word-page-break": "1",
          "data-block-id": HTMLAttributes.blockId || "",
          class: "wordPageBreak",
        },
      ];
    },
  });

  // 5. wordImageNode：内嵌资产图片（保存 assetId 与 EMU 尺寸）
  const wordImageNode = NodeCtor.create({
    name: "wordImage",
    group: "inline",
    inline: true,
    atom: true,
    addAttributes() {
      return {
        assetId: { default: "" },
        relId: { default: null },
        target: { default: null },
        widthEmu: { default: 3657600 },
        heightEmu: { default: 2743200 },
        alt: { default: "" },
      };
    },
    parseHTML() {
      return [{ tag: "img[data-word-asset]" }];
    },
    renderHTML({ HTMLAttributes }: { HTMLAttributes: AnyRecord }) {
      const assetId = String(HTMLAttributes.assetId || "");
      const wPx = Math.max(24, Math.min(720, Math.round(Number(HTMLAttributes.widthEmu || 3657600) / 9525)));
      return [
        "img",
        {
          "data-word-asset": assetId,
          src: resolveAssetUrl(assetId),
          alt: String(HTMLAttributes.alt || "图片"),
          style: `max-width:100%;width:${wPx}px;height:auto;`,
          class: "wordEmbeddedImg",
        },
      ];
    },
  });

  // 6. trackChangeMark：原生 Word 插入/删除修订标色标记
  const trackChangeMark = MarkCtor.create({
    name: "trackChange",
    addAttributes() {
      return {
        changeKind: { default: "ins" },
        revId: { default: 0 },
        author: { default: "" },
        dateIso: { default: "" },
      };
    },
    parseHTML() {
      return [{ tag: "span[data-track-change]" }];
    },
    renderHTML({ HTMLAttributes }: { HTMLAttributes: AnyRecord }) {
      const kind = HTMLAttributes.changeKind === "del" ? "del" : "ins";
      return [
        "span",
        {
          "data-track-change": kind,
          "data-rev-id": String(HTMLAttributes.revId ?? 0),
          title: `${HTMLAttributes.author || "修订"} (${kind === "del" ? "删除" : "插入"})`,
          class: kind === "del" ? "wordTrackDel" : "wordTrackIns",
        },
        0,
      ];
    },
  });

  // 7. commentAnchorMark：批注高亮联动标记
  const commentAnchorMark = MarkCtor.create({
    name: "commentAnchor",
    addAttributes() {
      return {
        commentId: { default: 0 },
      };
    },
    parseHTML() {
      return [{ tag: "span[data-comment-id]" }];
    },
    renderHTML({ HTMLAttributes }: { HTMLAttributes: AnyRecord }) {
      return [
        "span",
        {
          "data-comment-id": String(HTMLAttributes.commentId ?? 0),
          class: "wordCommentHighlight",
        },
        0,
      ];
    },
  });

  // 7b. wordTabNode & wordFootnoteRefNode & wordRunMetaMark：完整保留制表符、脚注引用与字体/颜色/字符样式元数据
  const wordTabNode = NodeCtor.create({
    name: "wordTab",
    group: "inline",
    inline: true,
    atom: true,
    selectable: false,
    parseHTML() {
      return [{ tag: "span[data-word-tab]" }];
    },
    renderHTML() {
      return ["span", { "data-word-tab": "1", class: "wordTabAtom" }, "\u2003"];
    },
  });

  const wordFootnoteRefNode = NodeCtor.create({
    name: "wordFootnoteRef",
    group: "inline",
    inline: true,
    atom: true,
    addAttributes() {
      return { footnoteId: { default: 1 } };
    },
    parseHTML() {
      return [{ tag: "sup[data-word-footnote]" }];
    },
    renderHTML({ HTMLAttributes }: { HTMLAttributes: AnyRecord }) {
      const fid = Number(HTMLAttributes.footnoteId ?? 1);
      return ["sup", { "data-word-footnote": String(fid), class: "wordFootnoteRef" }, `[${fid}]`];
    },
  });

  const wordRunMetaMark = MarkCtor.create({
    name: "wordRunMeta",
    addAttributes() {
      return {
        fontFamily: { default: null },
        fontSizeHalfPt: { default: null },
        color: { default: null },
        charStyleId: { default: null },
        linkRelId: { default: null },
      };
    },
    parseHTML() {
      return [{ tag: "span[data-word-run-meta]" }];
    },
    renderHTML({ HTMLAttributes }: { HTMLAttributes: AnyRecord }) {
      const styles: string[] = [];
      if (typeof HTMLAttributes.fontFamily === "string" && HTMLAttributes.fontFamily) {
        styles.push(`font-family:${HTMLAttributes.fontFamily}`);
      }
      if (typeof HTMLAttributes.fontSizeHalfPt === "number" && HTMLAttributes.fontSizeHalfPt > 0) {
        styles.push(`font-size:${(HTMLAttributes.fontSizeHalfPt / 2).toFixed(1)}pt`);
      }
      if (typeof HTMLAttributes.color === "string" && /^[0-9a-fA-F]{6}$/.test(HTMLAttributes.color)) {
        styles.push(`color:#${HTMLAttributes.color}`);
      }
      return [
        "span",
        {
          "data-word-run-meta": "1",
          ...(styles.length ? { style: styles.join(";") } : {}),
        },
        0,
      ];
    },
  });

  // 关闭 TipTap 3 自带撤销历史（TipTap 3 StarterKit 为 undoRedo: false）
  const extensions: unknown[] = [
    StarterKit.configure({
      undoRedo: false,
      dropcursor: false,
    }),
    blockIdExtension,
    preservedOpaqueNode,
    anchorNode,
    contentControlNode,
    pageBreakNode,
    wordImageNode,
    wordTabNode,
    wordFootnoteRefNode,
    wordRunMetaMark,
    trackChangeMark,
    commentAnchorMark,
  ];

  // 8. enhancedTable（合并单元格与可调列宽）
  const tableMod = tiptap.table as AnyRecord | undefined;
  if (tableMod) {
    const TableExt = tableMod.Table ?? tableMod.default;
    const TableRowExt = tableMod.TableRow;
    const TableHeaderExt = tableMod.TableHeader;
    const TableCellExt = tableMod.TableCell;
    if (TableExt) extensions.push(TableExt.configure({ resizable: true }));
    if (TableRowExt) extensions.push(TableRowExt);
    if (TableHeaderExt) extensions.push(TableHeaderExt);
    if (TableCellExt) extensions.push(TableCellExt);
  }

  const textAlignMod = tiptap.textAlign as AnyRecord | undefined;
  const TextAlignExt = textAlignMod?.TextAlign ?? textAlignMod?.default;
  if (TextAlignExt) {
    extensions.push(TextAlignExt.configure({ types: ["heading", "paragraph"] }));
  }

  const highlightMod = tiptap.highlight as AnyRecord | undefined;
  const HighlightExt = highlightMod?.Highlight ?? highlightMod?.default;
  if (HighlightExt) {
    extensions.push(HighlightExt.configure({ multicolor: true }));
  }

  const subMod = tiptap.subscript as AnyRecord | undefined;
  const SubExt = subMod?.Subscript ?? subMod?.default;
  if (SubExt) extensions.push(SubExt);

  const supMod = tiptap.superscript as AnyRecord | undefined;
  const SupExt = supMod?.Superscript ?? supMod?.default;
  if (SupExt) extensions.push(SupExt);

  return extensions;
}
