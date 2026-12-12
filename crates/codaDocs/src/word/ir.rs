//! 原生 Word 文档结构化中间表示（DocIR）与编辑操作（`docs/codaDocsWordDesign.md` §3.2、§4）。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 顶层块稳定 ID：优先为段落自带的 `p:<8位hex w14:paraId>`；文档中存在重复 `paraId` 或无 `paraId` 时
/// 使用文档顺序号 `o:<index>`；会话内新建块使用 `n:<seq>`。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BlockId(pub String);

impl BlockId {
    pub fn asStr(&self) -> &str {
        &self.0
    }
}

/// 页面设置（twips，1 pt = 20 twips，1 inch = 1440 twips）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSetup {
    pub widthTwips: u32,
    pub heightTwips: u32,
    pub marginTopTwips: u32,
    pub marginBottomTwips: u32,
    pub marginLeftTwips: u32,
    pub marginRightTwips: u32,
    pub landscape: bool,
}

impl Default for PageSetup {
    fn default() -> Self {
        // 标准 A4（210mm × 297mm）与 Word 默认 1 英寸 / 1.25 英寸页边距
        Self {
            widthTwips: 11_906,
            heightTwips: 16_838,
            marginTopTwips: 1_440,
            marginBottomTwips: 1_440,
            marginLeftTwips: 1_800,
            marginRightTwips: 1_800,
            landscape: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParagraphIndent {
    pub leftTwips: i32,
    pub rightTwips: i32,
    pub firstLineTwips: i32,
    pub hangingTwips: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParagraphSpacing {
    pub beforeTwips: Option<u32>,
    pub afterTwips: Option<u32>,
    pub lineTwips: Option<u32>,
    pub lineRule: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListBinding {
    pub numId: u32,
    pub ilvl: u8,
    pub ordered: bool,
    pub format: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunStyle {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fontFamily: Option<String>,
    /// 半磅值（与 OOXML `w:sz` 一致，例如 24 = 12pt）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fontSizeHalfPt: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strike: Option<bool>,
    /// 6 位十六进制 RGB（不含 `#`，如 `"C00000"`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Word 高亮色名或 6 位 RGB（如 `"yellow"`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superscript: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscript: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub charStyleId: Option<String>,
}

impl RunStyle {
    pub fn isEmpty(&self) -> bool {
        self.fontFamily.is_none()
            && self.fontSizeHalfPt.is_none()
            && self.bold.is_none()
            && self.italic.is_none()
            && self.underline.is_none()
            && self.strike.is_none()
            && self.color.is_none()
            && self.highlight.is_none()
            && self.superscript.is_none()
            && self.subscript.is_none()
            && self.code.is_none()
            && self.charStyleId.is_none()
    }

    /// 用 `overlay` 中明确给出的字段覆盖 `self`（用于样式级联）。
    pub fn mergeOver(&self, base: &RunStyle) -> RunStyle {
        RunStyle {
            fontFamily: self.fontFamily.clone().or_else(|| base.fontFamily.clone()),
            fontSizeHalfPt: self.fontSizeHalfPt.or(base.fontSizeHalfPt),
            bold: self.bold.or(base.bold),
            italic: self.italic.or(base.italic),
            underline: self.underline.or(base.underline),
            strike: self.strike.or(base.strike),
            color: self.color.clone().or_else(|| base.color.clone()),
            highlight: self.highlight.clone().or_else(|| base.highlight.clone()),
            superscript: self.superscript.or(base.superscript),
            subscript: self.subscript.or(base.subscript),
            code: self.code.or(base.code),
            charStyleId: self.charStyleId.clone().or_else(|| base.charStyleId.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParagraphStyleProps {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<TextAlign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent: Option<ParagraphIndent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spacing: Option<ParagraphSpacing>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outlineLevel: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StyleKind {
    Paragraph,
    Character,
    Table,
    Numbering,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleDef {
    pub styleId: String,
    pub name: String,
    pub kind: StyleKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub basedOn: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nextStyle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headingLevel: Option<u8>,
    #[serde(default)]
    pub runStyle: RunStyle,
    #[serde(default)]
    pub paragraphStyle: ParagraphStyleProps,
    #[serde(default)]
    pub isDefault: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NumberingLevel {
    pub ilvl: u8,
    pub numFmt: String,
    pub levelText: String,
    pub start: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NumberingDef {
    pub numId: u32,
    pub abstractNumId: u32,
    pub levels: Vec<NumberingLevel>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnchorKind {
    Bookmark,
    CommentRange,
    CommentRef,
    Permission,
    MoveFromRange,
    MoveToRange,
    FieldBegin,
    FieldSeparate,
    FieldEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnchorEdge {
    Start,
    End,
    Point,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum WordInline {
    Run {
        text: String,
        #[serde(default)]
        style: RunStyle,
    },
    Image {
        assetId: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        relId: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        widthEmu: u64,
        heightEmu: u64,
        #[serde(default)]
        alt: String,
    },
    Hyperlink {
        href: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        relId: Option<String>,
        children: Vec<WordInline>,
    },
    RevisionIns {
        revId: u64,
        author: String,
        dateIso: String,
        children: Vec<WordInline>,
    },
    RevisionDel {
        revId: u64,
        author: String,
        dateIso: String,
        children: Vec<WordInline>,
    },
    /// 跨块结构的零宽锚点标记（书签、批注范围、权限范围、移动修订、域边界）。
    Anchor {
        kind: AnchorKind,
        anchorId: u64,
        edge: AnchorEdge,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    FootnoteRef {
        id: u64,
    },
    Tab,
    LineBreak,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VMergeState {
    #[default]
    None,
    Restart,
    Continue,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableBorders {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sizeEighthPt: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordTableCell {
    pub blocks: Vec<WordBlock>,
    #[serde(default = "defaultOne")]
    pub gridSpan: u32,
    #[serde(default)]
    pub vMerge: VMergeState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widthTwips: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shading: Option<String>,
}

fn defaultOne() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordTableRow {
    pub cells: Vec<WordTableCell>,
    #[serde(default)]
    pub isHeader: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PreservedReason {
    SmartArt,
    Omml,
    OleObject,
    Chart,
    FormattingRevision,
    TableRevision,
    MoveRevision,
    FieldSpan,
    CrossBlockConflict,
}

impl PreservedReason {
    pub fn labelZh(self) -> &'static str {
        match self {
            Self::SmartArt => "SmartArt 图形",
            Self::Omml => "原生 Word 数学公式",
            Self::OleObject => "嵌入式 OLE 对象",
            Self::Chart => "嵌入式图表",
            Self::FormattingRevision => "格式修订记录",
            Self::TableRevision => "表格结构修订记录",
            Self::MoveRevision => "移动修订记录",
            Self::FieldSpan => "跨段复杂域（如目录）",
            Self::CrossBlockConflict => "跨块结构边界保护",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum WordBlock {
    Paragraph {
        id: BlockId,
        #[serde(skip_serializing_if = "Option::is_none")]
        styleId: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        headingLevel: Option<u8>,
        #[serde(skip_serializing_if = "Option::is_none")]
        listInfo: Option<ListBinding>,
        #[serde(default)]
        align: TextAlign,
        #[serde(default)]
        indent: ParagraphIndent,
        #[serde(default)]
        spacing: ParagraphSpacing,
        /// 本段 `w:pPr` 内含 `w:sectPr`（分节边界段落）。
        #[serde(default)]
        sectionBreak: bool,
        inlines: Vec<WordInline>,
    },
    Table {
        id: BlockId,
        #[serde(default)]
        colWidthsTwips: Vec<u32>,
        rows: Vec<WordTableRow>,
        #[serde(default)]
        borders: TableBorders,
    },
    ContentControl {
        id: BlockId,
        #[serde(skip_serializing_if = "Option::is_none")]
        tag: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        alias: Option<String>,
        children: Vec<WordBlock>,
    },
    PageBreak {
        id: BlockId,
    },
    /// 暂不直编或只读保护块：前端显示只读占位卡片与文字摘要，保存时原样保留字节。
    PreservedOpaque {
        id: BlockId,
        reason: PreservedReason,
        #[serde(skip_serializing_if = "Option::is_none")]
        fallbackText: Option<String>,
        #[serde(default)]
        revisionIds: Vec<u64>,
    },
}

impl WordBlock {
    pub fn id(&self) -> &BlockId {
        match self {
            Self::Paragraph { id, .. }
            | Self::Table { id, .. }
            | Self::ContentControl { id, .. }
            | Self::PageBreak { id }
            | Self::PreservedOpaque { id, .. } => id,
        }
    }

    pub fn isOpaque(&self) -> bool {
        matches!(self, Self::PreservedOpaque { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HeaderFooterKind {
    Default,
    First,
    Even,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeaderFooterPart {
    pub partPath: String,
    pub kind: HeaderFooterKind,
    pub blocks: Vec<WordBlock>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FootnoteItem {
    pub id: u64,
    pub text: String,
    pub isEndnote: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordCommentEntry {
    pub id: u64,
    pub author: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initials: Option<String>,
    pub dateIso: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paraId: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub durableId: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordCommentThread {
    pub id: u64,
    pub root: WordCommentEntry,
    #[serde(default)]
    pub replies: Vec<WordCommentEntry>,
    #[serde(default)]
    pub resolved: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchorBlockId: Option<BlockId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RevisionKind {
    Insert,
    Delete,
    Format,
    Table,
    Move,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordRevisionMeta {
    pub revId: u64,
    pub kind: RevisionKind,
    pub author: String,
    pub dateIso: String,
    pub blockId: BlockId,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordAssetMeta {
    pub assetId: String,
    pub partPath: String,
    pub mimeType: String,
    pub byteSize: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordDocumentIr {
    pub pageSetup: PageSetup,
    #[serde(default)]
    pub styles: Vec<StyleDef>,
    #[serde(default)]
    pub numbering: Vec<NumberingDef>,
    #[serde(default)]
    pub headers: Vec<HeaderFooterPart>,
    #[serde(default)]
    pub footers: Vec<HeaderFooterPart>,
    #[serde(default)]
    pub footnotes: Vec<FootnoteItem>,
    pub blocks: Vec<WordBlock>,
    #[serde(default)]
    pub comments: Vec<WordCommentThread>,
    #[serde(default)]
    pub revisions: Vec<WordRevisionMeta>,
    #[serde(default)]
    pub assets: Vec<WordAssetMeta>,
    #[serde(default)]
    pub trackChangesEnabled: bool,
    #[serde(default)]
    pub roundtripBlockers: Vec<String>,
    #[serde(default)]
    pub docDefaultsRun: RunStyle,
    #[serde(default)]
    pub docDefaultsPara: ParagraphStyleProps,
}

/// 表格单元格合并动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TableMergeAction {
    MergeRight,
    MergeDown,
    Split,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RevisionAction {
    Accept,
    Reject,
}

/// Word 会话结构化编辑操作（与 `POST /api/docs/patch` 同构，`docs/codaDocsWordDesign.md` §4）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum WordOp {
    #[serde(rename = "word.replaceBlock")]
    ReplaceBlock {
        #[serde(rename = "blockId")]
        blockId: BlockId,
        block: WordBlock,
    },
    #[serde(rename = "word.insertBlocks")]
    InsertBlocks {
        #[serde(rename = "afterBlockId", default)]
        afterBlockId: Option<BlockId>,
        blocks: Vec<WordBlock>,
    },
    #[serde(rename = "word.deleteBlocks")]
    DeleteBlocks {
        #[serde(rename = "blockIds")]
        blockIds: Vec<BlockId>,
        #[serde(rename = "allowOpaque", default)]
        allowOpaque: bool,
        #[serde(rename = "allowSectionBreakDelete", default)]
        allowSectionBreakDelete: bool,
    },
    #[serde(rename = "word.updateTableCell")]
    UpdateTableCell {
        #[serde(rename = "blockId")]
        blockId: BlockId,
        row: usize,
        col: usize,
        inlines: Vec<WordInline>,
        #[serde(rename = "mergeAction", default)]
        mergeAction: Option<TableMergeAction>,
    },
    #[serde(rename = "word.insertImage")]
    InsertImage {
        #[serde(rename = "blockId")]
        blockId: BlockId,
        #[serde(default)]
        offset: usize,
        #[serde(rename = "assetBytesBase64", default)]
        assetBytesBase64: Option<String>,
        #[serde(rename = "widthEmu", default)]
        widthEmu: Option<u64>,
        #[serde(rename = "heightEmu", default)]
        heightEmu: Option<u64>,
        #[serde(default)]
        alt: String,
    },
    #[serde(rename = "word.addComment")]
    AddComment {
        #[serde(rename = "startBlockId")]
        startBlockId: BlockId,
        #[serde(rename = "startOffset", default)]
        startOffset: usize,
        #[serde(rename = "endBlockId", default)]
        endBlockId: Option<BlockId>,
        #[serde(rename = "endOffset", default)]
        endOffset: Option<usize>,
        text: String,
        #[serde(default)]
        author: String,
    },
    #[serde(rename = "word.replyComment")]
    ReplyComment {
        #[serde(rename = "commentId")]
        commentId: u64,
        text: String,
        #[serde(default)]
        author: String,
    },
    #[serde(rename = "word.resolveComment")]
    ResolveComment {
        #[serde(rename = "commentId")]
        commentId: u64,
        resolved: bool,
    },
    #[serde(rename = "word.resolveRevision")]
    ResolveRevision {
        #[serde(rename = "revId", default)]
        revId: Option<u64>,
        #[serde(default)]
        all: bool,
        action: RevisionAction,
    },
    #[serde(rename = "word.updatePageSetup")]
    UpdatePageSetup {
        #[serde(rename = "pageSetup")]
        pageSetup: PageSetup,
    },
    #[serde(rename = "word.setTrackChanges")]
    SetTrackChanges {
        enabled: bool,
        #[serde(default)]
        author: Option<String>,
    },
    #[serde(rename = "word.proposeChange")]
    ProposeChange {
        #[serde(rename = "blockId")]
        blockId: BlockId,
        #[serde(rename = "originalText")]
        originalText: String,
        replacement: String,
        #[serde(default)]
        rationale: String,
        #[serde(default)]
        author: String,
    },
}

/// 抽取行内元素纯文本（忽略已删除修订文本以获得当前审阅后视图；`includeDeleted` 为真时一并拼出）。
pub fn inlinesPlainText(inlines: &[WordInline], includeDeleted: bool) -> String {
    let mut out = String::new();
    for item in inlines {
        match item {
            WordInline::Run { text, .. } => out.push_str(text),
            WordInline::Image { alt, .. } => {
                if !alt.is_empty() {
                    out.push('[');
                    out.push_str(alt);
                    out.push(']');
                }
            }
            WordInline::Hyperlink { children, .. } | WordInline::RevisionIns { children, .. } => {
                out.push_str(&inlinesPlainText(children, includeDeleted));
            }
            WordInline::RevisionDel { children, .. } => {
                if includeDeleted {
                    out.push_str(&inlinesPlainText(children, includeDeleted));
                }
            }
            WordInline::Tab => out.push('\t'),
            WordInline::LineBreak => out.push('\n'),
            WordInline::Anchor { .. } | WordInline::FootnoteRef { .. } => {}
        }
    }
    out
}

/// 抽取单个顶层块的纯文本摘要。
pub fn blockPlainText(block: &WordBlock) -> String {
    match block {
        WordBlock::Paragraph { inlines, .. } => inlinesPlainText(inlines, false),
        WordBlock::Table { rows, .. } => {
            let mut lines = Vec::with_capacity(rows.len());
            for row in rows {
                let cells: Vec<String> = row
                    .cells
                    .iter()
                    .map(|cell| {
                        cell.blocks
                            .iter()
                            .map(blockPlainText)
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .collect();
                lines.push(cells.join(" | "));
            }
            lines.join("\n")
        }
        WordBlock::ContentControl { children, .. } => children
            .iter()
            .map(blockPlainText)
            .collect::<Vec<_>>()
            .join("\n"),
        WordBlock::PageBreak { .. } => String::new(),
        WordBlock::PreservedOpaque { fallbackText, .. } => {
            fallbackText.clone().unwrap_or_default()
        }
    }
}

/// 将行内元素渲染为 Markdown（用于协作空间导入、搜索摘要与纯文本导出）。
pub fn inlinesToMarkdown(inlines: &[WordInline], imageUrlMap: &BTreeMap<String, String>) -> String {
    let mut out = String::new();
    for item in inlines {
        match item {
            WordInline::Run { text, style } => {
                if text.is_empty() {
                    continue;
                }
                let mut seg = text.clone();
                if style.code == Some(true) {
                    seg = format!("`{seg}`");
                } else {
                    if style.bold == Some(true) && style.italic == Some(true) {
                        seg = format!("***{seg}***");
                    } else if style.bold == Some(true) {
                        seg = format!("**{seg}**");
                    } else if style.italic == Some(true) {
                        seg = format!("*{seg}*");
                    }
                    if style.strike == Some(true) {
                        seg = format!("~~{seg}~~");
                    }
                }
                out.push_str(&seg);
            }
            WordInline::Image { assetId, alt, .. } => {
                if let Some(url) = imageUrlMap.get(assetId) {
                    let safeAlt = if alt.is_empty() { "image" } else { alt.as_str() };
                    out.push_str(&format!("![{safeAlt}]({url})"));
                } else if !alt.is_empty() {
                    out.push_str(&format!("[图片：{alt}]"));
                }
            }
            WordInline::Hyperlink { href, children, .. } => {
                let label = inlinesToMarkdown(children, imageUrlMap);
                if href.is_empty() {
                    out.push_str(&label);
                } else {
                    out.push_str(&format!("[{label}]({href})"));
                }
            }
            WordInline::RevisionIns { children, .. } => {
                out.push_str(&inlinesToMarkdown(children, imageUrlMap));
            }
            WordInline::RevisionDel { .. } => {}
            WordInline::Tab => out.push_str("    "),
            WordInline::LineBreak => out.push_str("  \n"),
            WordInline::Anchor { .. } | WordInline::FootnoteRef { .. } => {}
        }
    }
    out
}

/// 将 `WordDocumentIr` 转为规范 Markdown（支持可选图片 URL 映射供协作空间附件同步）。
pub fn docIrToMarkdown(ir: &WordDocumentIr, imageUrlMap: &BTreeMap<String, String>) -> String {
    let mut sections: Vec<String> = Vec::new();
    for block in &ir.blocks {
        blockToMarkdown(block, imageUrlMap, &mut sections);
    }
    sections.join("\n\n")
}

fn blockToMarkdown(
    block: &WordBlock,
    imageUrlMap: &BTreeMap<String, String>,
    out: &mut Vec<String>,
) {
    match block {
        WordBlock::Paragraph {
            headingLevel,
            listInfo,
            inlines,
            ..
        } => {
            let text = inlinesToMarkdown(inlines, imageUrlMap);
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return;
            }
            if let Some(level) = headingLevel {
                let hashes = "#".repeat((*level).clamp(1, 6) as usize);
                out.push(format!("{hashes} {trimmed}"));
            } else if let Some(list) = listInfo {
                let indent = "  ".repeat(list.ilvl.min(6) as usize);
                let marker = if list.ordered { "1." } else { "-" };
                out.push(format!("{indent}{marker} {trimmed}"));
            } else {
                out.push(trimmed.to_owned());
            }
        }
        WordBlock::Table { rows, .. } => {
            if rows.is_empty() {
                return;
            }
            let maxCols = rows
                .iter()
                .map(|r| r.cells.len())
                .max()
                .unwrap_or(0)
                .max(1);
            let mut lines = Vec::with_capacity(rows.len() + 1);
            for (rowIdx, row) in rows.iter().enumerate() {
                let mut cols = Vec::with_capacity(maxCols);
                for c in 0..maxCols {
                    let cellText = row
                        .cells
                        .get(c)
                        .map(|cell| {
                            cell.blocks
                                .iter()
                                .map(|b| {
                                    let mut parts = Vec::new();
                                    blockToMarkdown(b, imageUrlMap, &mut parts);
                                    parts.join(" ")
                                })
                                .collect::<Vec<_>>()
                                .join(" ")
                                .replace('|', "\\|")
                                .replace('\n', " ")
                        })
                        .unwrap_or_default();
                    cols.push(cellText);
                }
                lines.push(format!("| {} |", cols.join(" | ")));
                if rowIdx == 0 {
                    lines.push(format!(
                        "| {} |",
                        (0..maxCols).map(|_| "---").collect::<Vec<_>>().join(" | ")
                    ));
                }
            }
            out.push(lines.join("\n"));
        }
        WordBlock::ContentControl { children, .. } => {
            for child in children {
                blockToMarkdown(child, imageUrlMap, out);
            }
        }
        WordBlock::PageBreak { .. } => {
            out.push("---".to_owned());
        }
        WordBlock::PreservedOpaque {
            reason,
            fallbackText,
            ..
        } => {
            if let Some(txt) = fallbackText
                && !txt.trim().is_empty()
            {
                out.push(txt.trim().to_owned());
            } else {
                out.push(format!("> [{}]", reason.labelZh()));
            }
        }
    }
}
