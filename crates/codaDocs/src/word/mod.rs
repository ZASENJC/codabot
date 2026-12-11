//! 原生 Word 文档引擎（`docs/codaDocsWordDesign.md`，`word` feature）。
//!
//! - `ir`：结构化 `WordDocumentIr`、顶层块、行内元素、批注线程、修订元数据与 `WordOp`；
//! - `ids`：稳定块 ID 分配（`w14:paraId` 优先，存在重复时整篇回退顺序号 `o:<n>`）；
//! - `styles`：`styles.xml` / `numbering.xml` 解析与 ECMA-376 样式级联；
//! - `docxReader`：`.docx`/`.docm`/`.dotx` 安全解析、字节区间绑定、`PreservedOpaque` 与批注线程重建；
//! - `crossBlock`：跨块结构（书签、批注范围、权限、移动修订、分节符）索引与安全范围收缩；
//! - `docxPatcher`：字节区间局部写回、属性三方合并与 SHA-256 图片去重嵌入；
//! - `trackChanges`：原生 `w:ins`/`w:del`、格式/表格/移动修订接受拒绝与完整批注线程序列化；
//! - `docxWriter`：从 DocIR 或 Markdown 从零生成标准 `.docx`；
//! - `compat`：编码检测、`.doc` 变体嗅探、`.rtf`/`.odt`/HTML-Word/OLE2 `.doc` 读取与 `.docm` 宏剥离。

pub mod compat;
pub mod crossBlock;
pub mod docxPatcher;
pub mod docxReader;
pub mod docxWriter;
pub mod ids;
pub mod ir;
pub mod styles;
pub mod trackChanges;

use crate::{
    container::{PatchPlan, ZipPackage},
    error::DocError,
    word::{
        compat::{
            DocVariant, buildRtfFromIr, decodeTextWithGbFallback, detectDocVariant,
            parseHtmlToIr, parseOdtToIr, parseOle2DocToIr, parseRtfToIrTracked, stripDocmMacros,
        },
        crossBlock::{CrossBlockIndex, applyDeletionAdjustmentsToBlocks},
        docxPatcher::{
            WorkingBlock, buildDocxPatchPlan, extractParaSectPrXml, findWorkingBlockIndex,
            prepareEmbeddedImage,
        },
        docxReader::{ParsedDocx, buildWordOutline, parseDocxBytes},
        docxWriter::buildDocxFromIr,
        ids::BlockIdAllocator,
        ir::{
            AnchorEdge, AnchorKind, BlockId, RevisionKind, VMergeState,
            WordAssetMeta, WordBlock, WordCommentEntry, WordCommentThread, WordDocumentIr,
            WordInline, WordOp, WordRevisionMeta, blockPlainText, docIrToMarkdown,
            inlinesPlainText,
        },
        trackChanges::{
            TrackChangeProposal, applyProposalToParagraphInlines, diffParagraphInlinesToRevisions,
            resolveComplexRevisionsInRawXml, resolveInlineRevisionsInBlock,
        },
    },
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read, Seek},
    path::Path,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordBackingKind {
    Docx,
    Docm,
    Dotx,
    Rtf,
    Odt,
    HtmlWord,
    Ole2ReadOnly,
}

/// 进程内 / 会话子进程内持有的单个 Word 文档编辑会话状态。
#[derive(Debug, Clone)]
pub struct WordSession {
    pub backingKind: WordBackingKind,
    pub parsedDocx: Option<ParsedDocx>,
    pub ir: WordDocumentIr,
    pub idAllocator: BlockIdAllocator,
    pub workingBlocks: Vec<WorkingBlock>,
    pub pageSetupDirty: bool,
    pub commentsDirty: bool,
    pub settingsDirty: bool,
    pub newMedia: BTreeMap<String, (String, String, Vec<u8>)>,
    pub nextRevId: u64,
    pub nextCommentId: u64,
    pub defaultAuthor: String,
    pub rawSourceBytes: Vec<u8>,
}

impl WordSession {
    /// 从磁盘路径加载 Word 会话（支持 `.docx` / `.docm` / `.dotx` / `.rtf` / `.odt` / `.doc` / `.html`）。
    pub fn openFromPath(path: &Path, formatTag: &str) -> Result<Self, DocError> {
        let bytes = std::fs::read(path)
            .map_err(|e| DocError::bad(format!("读取 Word 文档失败：{e}")))?;
        Self::openFromBytes(&bytes, formatTag)
    }

    /// 从内存字节流加载 Word 会话。
    pub fn openFromBytes(bytes: &[u8], formatTag: &str) -> Result<Self, DocError> {
        let lower = formatTag.trim().trim_start_matches('.').to_ascii_lowercase();
        let effectiveKind = match lower.as_str() {
            "docx" => WordBackingKind::Docx,
            "docm" => WordBackingKind::Docm,
            "dotx" => WordBackingKind::Dotx,
            "rtf" => WordBackingKind::Rtf,
            "odt" => WordBackingKind::Odt,
            "html" | "htm" | "xhtml" => WordBackingKind::HtmlWord,
            "doc" => match detectDocVariant(bytes) {
                DocVariant::DocxZip => WordBackingKind::Docx,
                DocVariant::Rtf => WordBackingKind::Rtf,
                DocVariant::HtmlWord => WordBackingKind::HtmlWord,
                DocVariant::Ole2Binary => WordBackingKind::Ole2ReadOnly,
            },
            _ => {
                if bytes.starts_with(b"PK\x03\x04") {
                    WordBackingKind::Docx
                } else {
                    return Err(DocError::new(
                        400,
                        "UNSUPPORTED",
                        format!("暂不支持以 Word 引擎打开 .{lower} 格式"),
                    ));
                }
            }
        };

        match effectiveKind {
            WordBackingKind::Docx | WordBackingKind::Docm | WordBackingKind::Dotx => {
                let parsed = parseDocxBytes(bytes)?;
                let workingBlocks: Vec<WorkingBlock> = parsed
                    .ir
                    .blocks
                    .iter()
                    .enumerate()
                    .map(|(idx, blk)| WorkingBlock {
                        block: blk.clone(),
                        origin: parsed.blockOrigins.get(idx).cloned().flatten(),
                        dirty: false,
                        resolvedRawXml: None,
                        adoptedSectPrXml: None,
                        allocatedParaIdHex: None,
                    })
                    .collect();
                let nextRevId = parsed
                    .ir
                    .revisions
                    .iter()
                    .map(|r| r.revId)
                    .max()
                    .unwrap_or(0)
                    + 1;
                let nextCommentId = parsed
                    .ir
                    .comments
                    .iter()
                    .flat_map(|t| {
                        std::iter::once(t.root.id).chain(t.replies.iter().map(|r| r.id))
                    })
                    .max()
                    .unwrap_or(0)
                    + 1;
                let ir = parsed.ir.clone();
                let idAllocator = parsed.idAllocator.clone();
                Ok(Self {
                    backingKind: effectiveKind,
                    parsedDocx: Some(parsed),
                    ir,
                    idAllocator,
                    workingBlocks,
                    pageSetupDirty: false,
                    commentsDirty: false,
                    settingsDirty: false,
                    newMedia: BTreeMap::new(),
                    nextRevId,
                    nextCommentId,
                    defaultAuthor: "Coda".to_owned(),
                    rawSourceBytes: bytes.to_vec(),
                })
            }
            WordBackingKind::Rtf => {
                let report = parseRtfToIrTracked(bytes)?;
                Ok(Self::fromCompatIr(effectiveKind, report.ir, bytes))
            }
            WordBackingKind::Odt => {
                let ir = parseOdtToIr(bytes)?;
                Ok(Self::fromCompatIr(effectiveKind, ir, bytes))
            }
            WordBackingKind::HtmlWord => {
                let text = decodeTextWithGbFallback(bytes)?;
                let ir = parseHtmlToIr(&text);
                Ok(Self::fromCompatIr(effectiveKind, ir, bytes))
            }
            WordBackingKind::Ole2ReadOnly => {
                let ir = parseOle2DocToIr(bytes)?;
                Ok(Self::fromCompatIr(effectiveKind, ir, bytes))
            }
        }
    }

    fn fromCompatIr(backingKind: WordBackingKind, ir: WordDocumentIr, bytes: &[u8]) -> Self {
        let rawIds: Vec<Option<String>> = vec![None; ir.blocks.len()];
        let (idAllocator, _) = BlockIdAllocator::assignTopLevel(&rawIds);
        let workingBlocks = ir
            .blocks
            .iter()
            .map(|blk| WorkingBlock {
                block: blk.clone(),
                origin: None,
                dirty: false,
                resolvedRawXml: None,
                adoptedSectPrXml: None,
                allocatedParaIdHex: None,
            })
            .collect();
        Self {
            backingKind,
            parsedDocx: None,
            ir,
            idAllocator,
            workingBlocks,
            pageSetupDirty: false,
            commentsDirty: false,
            settingsDirty: false,
            newMedia: BTreeMap::new(),
            nextRevId: 1,
            nextCommentId: 1,
            defaultAuthor: "Coda".to_owned(),
            rawSourceBytes: bytes.to_vec(),
        }
    }

    pub fn isReadOnlyFormat(&self) -> bool {
        matches!(
            self.backingKind,
            WordBackingKind::Ole2ReadOnly | WordBackingKind::HtmlWord
        )
    }

    /// 构造结构摘要（供 `docInspect` 与前端侧栏使用）。
    pub fn inspectSummary(&self) -> Value {
        let mut paragraphCount = 0usize;
        let mut tableCount = 0usize;
        let mut opaqueCount = 0usize;
        let mut totalChars = 0usize;
        for wb in &self.workingBlocks {
            match &wb.block {
                WordBlock::Paragraph { .. } => {
                    paragraphCount += 1;
                    totalChars += blockPlainText(&wb.block).chars().count();
                }
                WordBlock::Table { .. } => {
                    tableCount += 1;
                    totalChars += blockPlainText(&wb.block).chars().count();
                }
                WordBlock::PreservedOpaque { .. } => opaqueCount += 1,
                _ => {}
            }
        }
        let outline = buildWordOutline(&self.ir);
        json!({
            "kind": "word",
            "blockCount": self.workingBlocks.len(),
            "paragraphCount": paragraphCount,
            "tableCount": tableCount,
            "opaqueCount": opaqueCount,
            "charCount": totalChars,
            "outline": outline,
            "commentCount": self.ir.comments.len(),
            "revisionCount": self.ir.revisions.len(),
            "assetCount": self.ir.assets.len(),
            "headerCount": self.ir.headers.len(),
            "footerCount": self.ir.footers.len(),
            "footnoteCount": self.ir.footnotes.len(),
            "trackChangesEnabled": self.ir.trackChangesEnabled,
            "pageSetup": self.ir.pageSetup,
            "roundtripBlockers": self.ir.roundtripBlockers,
            "isMacroEnabled": self.parsedDocx.as_ref().is_some_and(|p| p.isMacroEnabled),
            "isTemplate": self.parsedDocx.as_ref().is_some_and(|p| p.isTemplate),
            "readOnlyFormat": self.isReadOnlyFormat(),
        })
    }

    /// 按需分块读取（`CDW-D9`）：支持 `wordMeta`、`wordBlocks`（按区间或 `blockIds`）与 `wordMarkdown`。
    pub fn readRange(&self, range: &Value) -> Result<Value, DocError> {
        let kind = range
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("wordBlocks");

        match kind {
            "wordMeta" => Ok(json!({
                "kind": "wordMeta",
                "blockCount": self.workingBlocks.len(),
                "pageSetup": self.ir.pageSetup,
                "styles": self.ir.styles,
                "numbering": self.ir.numbering,
                "headers": self.ir.headers,
                "footers": self.ir.footers,
                "footnotes": self.ir.footnotes,
                "comments": self.ir.comments,
                "revisions": self.ir.revisions,
                "assets": self.ir.assets,
                "trackChangesEnabled": self.ir.trackChangesEnabled,
                "roundtripBlockers": self.ir.roundtripBlockers,
                "outline": buildWordOutline(&self.ir),
                "isTemplate": self.parsedDocx.as_ref().is_some_and(|p| p.isTemplate),
                "isMacroEnabled": self.parsedDocx.as_ref().is_some_and(|p| p.isMacroEnabled),
            })),
            "wordMarkdown" => {
                let md = docIrToMarkdown(&self.ir, &BTreeMap::new());
                Ok(json!({
                    "kind": "wordMarkdown",
                    "markdown": md,
                    "assets": self.ir.assets,
                }))
            }
            _ => {
                let total = self.workingBlocks.len();
                let blocks: Vec<&WordBlock> = if let Some(ids) =
                    range.get("blockIds").and_then(Value::as_array)
                {
                    let wanted: BTreeSet<&str> = ids.iter().filter_map(Value::as_str).collect();
                    self.workingBlocks
                        .iter()
                        .filter(|wb| wanted.contains(wb.block.id().asStr()))
                        .map(|wb| &wb.block)
                        .collect()
                } else {
                    let start = range
                        .get("startIndex")
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as usize;
                    let limit = range
                        .get("limit")
                        .and_then(Value::as_u64)
                        .unwrap_or(200)
                        .clamp(1, 500) as usize;
                    let end = start.saturating_add(limit).min(total);
                    if start >= total {
                        Vec::new()
                    } else {
                        self.workingBlocks[start..end]
                            .iter()
                            .map(|wb| &wb.block)
                            .collect()
                    }
                };
                let startIndex = range
                    .get("startIndex")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                let hasMore = startIndex.saturating_add(blocks.len()) < total;
                Ok(json!({
                    "kind": "wordBlocks",
                    "totalBlocks": total,
                    "startIndex": startIndex,
                    "hasMore": hasMore,
                    "blocks": blocks,
                    "comments": self.ir.comments,
                    "revisions": self.ir.revisions,
                    "trackChangesEnabled": self.ir.trackChangesEnabled,
                    "pageSetup": self.ir.pageSetup,
                    "roundtripBlockers": self.ir.roundtripBlockers,
                }))
            }
        }
    }

    /// 读取安全内嵌图片字节（已拒绝 SVG / HTML）。
    pub fn readAsset(&self, assetId: &str) -> Option<(String, Vec<u8>)> {
        if let Some((_, mime, bytes)) = self.newMedia.get(assetId) {
            return Some((mime.clone(), bytes.clone()));
        }
        if let Some(parsed) = self.parsedDocx.as_ref()
            && let Some((_, mime, bytes)) = parsed.mediaByAssetId.get(assetId)
        {
            return Some((mime.clone(), bytes.clone()));
        }
        None
    }

    /// 全文检索（支持普通子串、大小写敏感与正则匹配），返回命中的块 ID 与片段。
    pub fn search(
        &self,
        query: &str,
        isRegex: bool,
        caseSensitive: bool,
        maxHits: usize,
    ) -> Result<Value, DocError> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(json!({ "query": "", "totalHits": 0, "matches": [], "truncated": false }));
        }
        let cap = maxHits.clamp(1, 500);
        let compiledRegex = if isRegex {
            let pat = if caseSensitive {
                q.to_owned()
            } else {
                format!("(?i){q}")
            };
            Some(
                regex::RegexBuilder::new(&pat)
                    .size_limit(2 * 1024 * 1024)
                    .build()
                    .map_err(|_| DocError::bad("搜索正则表达式语法无效"))?,
            )
        } else {
            None
        };
        let needleLower = q.to_lowercase();

        let mut matches = Vec::new();
        let mut truncated = false;
        for (idx, wb) in self.workingBlocks.iter().enumerate() {
            let text = blockPlainText(&wb.block);
            if text.is_empty() {
                continue;
            }
            if let Some(re) = compiledRegex.as_ref() {
                for m in re.find_iter(&text) {
                    if matches.len() >= cap {
                        truncated = true;
                        break;
                    }
                    matches.push(json!({
                        "blockId": wb.block.id().asStr(),
                        "blockIndex": idx,
                        "startByte": m.start(),
                        "endByte": m.end(),
                        "snippet": buildSearchSnippet(&text, m.start(), m.end()),
                    }));
                }
            } else if caseSensitive {
                let mut offset = 0usize;
                while let Some(rel) = text[offset..].find(q) {
                    let pos = offset + rel;
                    if matches.len() >= cap {
                        truncated = true;
                        break;
                    }
                    matches.push(json!({
                        "blockId": wb.block.id().asStr(),
                        "blockIndex": idx,
                        "startByte": pos,
                        "endByte": pos + q.len(),
                        "snippet": buildSearchSnippet(&text, pos, pos + q.len()),
                    }));
                    offset = pos + q.len().max(1);
                }
            } else {
                let lower = text.to_lowercase();
                let mut offset = 0usize;
                while let Some(rel) = lower[offset..].find(&needleLower) {
                    let pos = offset + rel;
                    if matches.len() >= cap {
                        truncated = true;
                        break;
                    }
                    matches.push(json!({
                        "blockId": wb.block.id().asStr(),
                        "blockIndex": idx,
                        "startByte": pos,
                        "endByte": pos + needleLower.len(),
                        "snippet": buildSearchSnippet(&lower, pos, pos + needleLower.len()),
                    }));
                    offset = pos + needleLower.len().max(1);
                }
            }
            if truncated {
                break;
            }
        }

        Ok(json!({
            "query": q,
            "totalHits": matches.len(),
            "matches": matches,
            "truncated": truncated,
        }))
    }

    /// 应用单条 `WordOp` 并返回受影响块 ID / 区域标识列表。
    pub fn applyOp(&mut self, op: &WordOp) -> Result<Vec<String>, DocError> {
        if self.isReadOnlyFormat() {
            return Err(DocError::new(
                403,
                "READ_ONLY",
                "旧版 .doc（二进制或 HTML 伪装）仅支持只读预览，请另存为 .docx 后再编辑",
            ));
        }
        let mut affected = Vec::new();
        match op {
            WordOp::ReplaceBlock { blockId, block } => {
                let Some(idx) = findWorkingBlockIndex(&self.workingBlocks, blockId) else {
                    return Err(DocError::notFound(format!("未找到文档块：{}", blockId.asStr())));
                };
                if self.workingBlocks[idx].block.isOpaque() {
                    return Err(DocError::new(
                        409,
                        "OPAQUE_BLOCK_READONLY",
                        "该块包含受保护的复杂对象或未解决的格式/表格修订，不可直接改写",
                    ));
                }
                let mut nextBlock = block.clone();
                ensureBlockId(&mut nextBlock, blockId);
                // 修订模式开启时，将段落文字改动自动包成原生 w:del / w:ins
                if self.ir.trackChangesEnabled
                    && let (
                        WordBlock::Paragraph {
                            inlines: oldInlines,
                            ..
                        },
                        WordBlock::Paragraph {
                            inlines: newInlines,
                            ..
                        },
                    ) = (&self.workingBlocks[idx].block, &mut nextBlock)
                {
                    let delId = self.nextRevId;
                    let insId = self.nextRevId + 1;
                    self.nextRevId += 2;
                    let author = self.defaultAuthor.clone();
                    let dateIso = currentUtcIso();
                    let diffed = diffParagraphInlinesToRevisions(
                        oldInlines,
                        newInlines,
                        delId,
                        insId,
                        &author,
                        &dateIso,
                    );
                    *newInlines = diffed;
                    self.settingsDirty = true;
                }
                self.workingBlocks[idx].block = nextBlock;
                self.workingBlocks[idx].dirty = true;
                affected.push(format!("block:{}", blockId.asStr()));
            }
            WordOp::InsertBlocks {
                afterBlockId,
                blocks,
            } => {
                if blocks.is_empty() {
                    return Ok(affected);
                }
                let insertPos = match afterBlockId {
                    None => 0,
                    Some(aid) => findWorkingBlockIndex(&self.workingBlocks, aid)
                        .map(|i| i + 1)
                        .ok_or_else(|| {
                            DocError::notFound(format!("未找到锚点块：{}", aid.asStr()))
                        })?,
                };
                let mut created = Vec::with_capacity(blocks.len());
                for rawBlk in blocks {
                    let (newId, paraHex) = self.idAllocator.allocateNewBlock();
                    let mut blk = rawBlk.clone();
                    ensureBlockId(&mut blk, &newId);
                    affected.push(format!("block:{}", newId.asStr()));
                    created.push(WorkingBlock {
                        block: blk,
                        origin: None,
                        dirty: true,
                        resolvedRawXml: None,
                        adoptedSectPrXml: None,
                        allocatedParaIdHex: Some(paraHex),
                    });
                }
                self.workingBlocks.splice(insertPos..insertPos, created);
            }
            WordOp::DeleteBlocks {
                blockIds,
                allowOpaque,
                allowSectionBreakDelete,
            } => {
                if blockIds.is_empty() {
                    return Ok(affected);
                }
                let mut removeIndices = BTreeSet::new();
                for bid in blockIds {
                    if let Some(idx) = findWorkingBlockIndex(&self.workingBlocks, bid) {
                        removeIndices.insert(idx);
                    }
                }
                if removeIndices.is_empty() {
                    return Ok(affected);
                }

                let currentBlocks: Vec<WordBlock> = self
                    .workingBlocks
                    .iter()
                    .map(|wb| wb.block.clone())
                    .collect();
                let index = CrossBlockIndex::build(&currentBlocks);
                let plan = index.planDeletion(
                    &currentBlocks,
                    &removeIndices,
                    *allowOpaque,
                    *allowSectionBreakDelete,
                );
                if !plan.conflicts.is_empty() {
                    return Err(DocError::new(
                        409,
                        "CROSS_BLOCK_CONFLICT",
                        plan.conflicts.join("；"),
                    ));
                }

                // 迁移被删分节段落的原始或已继承的 <w:sectPr>
                for &(srcIdx, dstIdx) in &plan.relocatedSectPr {
                    let sectXml = self.workingBlocks[srcIdx]
                        .adoptedSectPrXml
                        .clone()
                        .or_else(|| {
                            self.workingBlocks[srcIdx]
                                .origin
                                .as_ref()
                                .and_then(|o| extractParaSectPrXml(&o.rawXml))
                        });
                    if let Some(xml) = sectXml {
                        self.workingBlocks[dstIdx].adoptedSectPrXml = Some(xml);
                        self.workingBlocks[dstIdx].dirty = true;
                    }
                }

                // 应用跨块锚点收缩
                let mut mutableBlocks = currentBlocks;
                let adjustedIds = applyDeletionAdjustmentsToBlocks(&mut mutableBlocks, &plan);
                for (i, blk) in mutableBlocks.into_iter().enumerate() {
                    if adjustedIds.contains(blk.id()) {
                        self.workingBlocks[i].block = blk;
                        self.workingBlocks[i].dirty = true;
                        affected.push(format!("block:{}", self.workingBlocks[i].block.id().asStr()));
                    }
                }

                // 清理被整体删除范围对应的批注线程
                if !plan.removedCommentIds.is_empty() {
                    self.ir
                        .comments
                        .retain(|t| !plan.removedCommentIds.contains(&t.id));
                    self.commentsDirty = true;
                    affected.push("comments".to_owned());
                }

                // 按倒序删除块
                for &idx in removeIndices.iter().rev() {
                    let removedId = self.workingBlocks[idx].block.id().asStr().to_owned();
                    self.workingBlocks.remove(idx);
                    affected.push(format!("block:{removedId}"));
                }
            }
            WordOp::UpdateTableCell {
                blockId,
                row,
                col,
                inlines,
                mergeAction,
            } => {
                let Some(idx) = findWorkingBlockIndex(&self.workingBlocks, blockId) else {
                    return Err(DocError::notFound(format!("未找到表格块：{}", blockId.asStr())));
                };
                let WordBlock::Table { rows, .. } = &mut self.workingBlocks[idx].block else {
                    return Err(DocError::bad("目标块不是表格"));
                };
                let Some(targetRow) = rows.get_mut(*row) else {
                    return Err(DocError::bad("表格行号越界"));
                };
                if *col >= targetRow.cells.len() {
                    return Err(DocError::bad("表格列号越界"));
                }

                // 更新单元格首段内容
                let cell = &mut targetRow.cells[*col];
                if let Some(WordBlock::Paragraph {
                    inlines: cellInlines,
                    ..
                }) = cell.blocks.first_mut()
                {
                    *cellInlines = inlines.clone();
                } else {
                    cell.blocks.insert(
                        0,
                        WordBlock::Paragraph {
                            id: BlockId(format!("{}:r{row}c{col}b0", blockId.asStr())),
                            styleId: None,
                            headingLevel: None,
                            listInfo: None,
                            align: crate::word::ir::TextAlign::Left,
                            indent: Default::default(),
                            spacing: Default::default(),
                            sectionBreak: false,
                            inlines: inlines.clone(),
                        },
                    );
                }

                if let Some(action) = mergeAction {
                    match action {
                        crate::word::ir::TableMergeAction::MergeRight => {
                            if *col + 1 < rows[*row].cells.len() {
                                let rightCell = rows[*row].cells.remove(*col + 1);
                                rows[*row].cells[*col].gridSpan = rows[*row].cells[*col]
                                    .gridSpan
                                    .saturating_add(rightCell.gridSpan.max(1));
                                rows[*row].cells[*col].blocks.extend(rightCell.blocks);
                            }
                        }
                        crate::word::ir::TableMergeAction::MergeDown => {
                            if *row + 1 < rows.len() && *col < rows[*row + 1].cells.len() {
                                rows[*row].cells[*col].vMerge = VMergeState::Restart;
                                rows[*row + 1].cells[*col].vMerge = VMergeState::Continue;
                            }
                        }
                        crate::word::ir::TableMergeAction::Split => {
                            let span = rows[*row].cells[*col].gridSpan;
                            if span > 1 {
                                rows[*row].cells[*col].gridSpan = 1;
                                for extra in 1..span {
                                    rows[*row].cells.insert(
                                        *col + extra as usize,
                                        crate::word::ir::WordTableCell {
                                            blocks: Vec::new(),
                                            gridSpan: 1,
                                            vMerge: VMergeState::None,
                                            widthTwips: None,
                                            shading: None,
                                        },
                                    );
                                }
                            }
                            rows[*row].cells[*col].vMerge = VMergeState::None;
                        }
                    }
                }
                self.workingBlocks[idx].dirty = true;
                affected.push(format!("block:{}", blockId.asStr()));
            }
            WordOp::InsertImage {
                blockId,
                offset,
                assetBytesBase64,
                widthEmu,
                heightEmu,
                alt,
            } => {
                let rawB64 = assetBytesBase64
                    .as_deref()
                    .ok_or_else(|| DocError::bad("缺少图片数据 assetBytesBase64"))?;
                let imgBytes = decodeBase64Strict(rawB64)?;
                let (assetId, partPath, mime) = prepareEmbeddedImage(&imgBytes)?;
                let Some(idx) = findWorkingBlockIndex(&self.workingBlocks, blockId) else {
                    return Err(DocError::notFound(format!("未找到目标段落：{}", blockId.asStr())));
                };
                let WordBlock::Paragraph { inlines, .. } = &mut self.workingBlocks[idx].block else {
                    return Err(DocError::bad("只能在段落块中插入图片"));
                };
                self.newMedia
                    .entry(assetId.clone())
                    .or_insert_with(|| (partPath.clone(), mime.to_owned(), imgBytes.clone()));
                if !self.ir.assets.iter().any(|a| a.assetId == assetId) {
                    self.ir.assets.push(WordAssetMeta {
                        assetId: assetId.clone(),
                        partPath: partPath.clone(),
                        mimeType: mime.to_owned(),
                        byteSize: imgBytes.len(),
                    });
                }
                let imgInline = WordInline::Image {
                    assetId,
                    relId: None,
                    target: Some(partPath),
                    widthEmu: widthEmu.unwrap_or(3_657_600), // 默认 4 英寸
                    heightEmu: heightEmu.unwrap_or(2_743_200), // 默认 3 英寸
                    alt: alt.clone(),
                };
                let pos = (*offset).min(inlines.len());
                inlines.insert(pos, imgInline);
                self.workingBlocks[idx].dirty = true;
                affected.push(format!("block:{}", blockId.asStr()));
            }
            WordOp::AddComment {
                startBlockId,
                endBlockId,
                text,
                author,
                ..
            } => {
                let commentText = text.trim();
                if commentText.is_empty() {
                    return Err(DocError::bad("批注内容不能为空"));
                }
                let Some(startIdx) = findWorkingBlockIndex(&self.workingBlocks, startBlockId) else {
                    return Err(DocError::notFound(format!(
                        "未找到批注起始块：{}",
                        startBlockId.asStr()
                    )));
                };
                let endIdx = match endBlockId.as_ref() {
                    Some(eid) => findWorkingBlockIndex(&self.workingBlocks, eid).ok_or_else(|| {
                        DocError::notFound(format!("未找到批注结束块：{}", eid.asStr()))
                    })?,
                    None => startIdx,
                };
                if startIdx > endIdx {
                    return Err(DocError::bad("批注起始块不能晚于结束块"));
                }
                if !matches!(self.workingBlocks[startIdx].block, WordBlock::Paragraph { .. })
                    || !matches!(self.workingBlocks[endIdx].block, WordBlock::Paragraph { .. })
                {
                    return Err(DocError::bad("批注起止块必须为段落"));
                }
                let cid = self.nextCommentId;
                self.nextCommentId += 1;
                let paraId = self.idAllocator.allocateFreshParaIdHex();
                let durableId = self.idAllocator.allocateFreshParaIdHex();
                let authorName = if author.trim().is_empty() {
                    self.defaultAuthor.clone()
                } else {
                    author.trim().to_owned()
                };

                if let WordBlock::Paragraph { inlines, .. } = &mut self.workingBlocks[startIdx].block {
                    inlines.insert(
                        0,
                        WordInline::Anchor {
                            kind: AnchorKind::CommentRange,
                            anchorId: cid,
                            edge: AnchorEdge::Start,
                            name: None,
                        },
                    );
                    self.workingBlocks[startIdx].dirty = true;
                    affected.push(format!("block:{}", startBlockId.asStr()));
                }
                if let WordBlock::Paragraph { inlines, .. } = &mut self.workingBlocks[endIdx].block {
                    inlines.push(WordInline::Anchor {
                        kind: AnchorKind::CommentRange,
                        anchorId: cid,
                        edge: AnchorEdge::End,
                        name: None,
                    });
                    inlines.push(WordInline::Anchor {
                        kind: AnchorKind::CommentRef,
                        anchorId: cid,
                        edge: AnchorEdge::Point,
                        name: None,
                    });
                    self.workingBlocks[endIdx].dirty = true;
                    affected.push(format!(
                        "block:{}",
                        self.workingBlocks[endIdx].block.id().asStr()
                    ));
                }

                self.ir.comments.push(WordCommentThread {
                    id: cid,
                    root: WordCommentEntry {
                        id: cid,
                        author: authorName,
                        initials: None,
                        dateIso: currentUtcIso(),
                        text: commentText.to_owned(),
                        paraId: Some(paraId),
                        durableId: Some(durableId),
                    },
                    replies: Vec::new(),
                    resolved: false,
                    anchorBlockId: Some(startBlockId.clone()),
                });
                self.commentsDirty = true;
                affected.push("comments".to_owned());
            }
            WordOp::ReplyComment {
                commentId,
                text,
                author,
            } => {
                let replyText = text.trim();
                if replyText.is_empty() {
                    return Err(DocError::bad("批注回复内容不能为空"));
                }
                let Some(thread) = self.ir.comments.iter_mut().find(|t| t.id == *commentId) else {
                    return Err(DocError::notFound(format!("未找到批注 #{commentId}")));
                };
                let rid = self.nextCommentId;
                self.nextCommentId += 1;
                let paraId = self.idAllocator.allocateFreshParaIdHex();
                let durableId = self.idAllocator.allocateFreshParaIdHex();
                let authorName = if author.trim().is_empty() {
                    self.defaultAuthor.clone()
                } else {
                    author.trim().to_owned()
                };
                thread.replies.push(WordCommentEntry {
                    id: rid,
                    author: authorName,
                    initials: None,
                    dateIso: currentUtcIso(),
                    text: replyText.to_owned(),
                    paraId: Some(paraId),
                    durableId: Some(durableId),
                });
                self.commentsDirty = true;
                affected.push("comments".to_owned());
            }
            WordOp::ResolveComment {
                commentId,
                resolved,
            } => {
                let Some(thread) = self.ir.comments.iter_mut().find(|t| t.id == *commentId) else {
                    return Err(DocError::notFound(format!("未找到批注 #{commentId}")));
                };
                thread.resolved = *resolved;
                self.commentsDirty = true;
                affected.push("comments".to_owned());
            }
            WordOp::ResolveRevision { revId, all, action } => {
                let target = if *all { None } else { *revId };
                if !*all && target.is_none() {
                    return Err(DocError::bad("请指定 revId 或设置 all: true"));
                }
                for wb in &mut self.workingBlocks {
                    let opaqueTarget = match &wb.block {
                        WordBlock::PreservedOpaque {
                            id,
                            reason,
                            revisionIds,
                            ..
                        } if matches!(
                            reason,
                            crate::word::ir::PreservedReason::FormattingRevision
                                | crate::word::ir::PreservedReason::TableRevision
                                | crate::word::ir::PreservedReason::MoveRevision
                        ) && target.is_none_or(|tid| revisionIds.contains(&tid)) =>
                        {
                            Some(id.clone())
                        }
                        _ => None,
                    };
                    if let Some(id) = opaqueTarget {
                        if let Some(raw) = wb
                            .resolvedRawXml
                            .as_deref()
                            .or_else(|| wb.origin.as_ref().map(|o| o.rawXml.as_slice()))
                        {
                            let (cleanedBytes, didChange) =
                                resolveComplexRevisionsInRawXml(raw, target, *action)?;
                            if didChange {
                                wb.resolvedRawXml = Some(cleanedBytes.clone());
                                wb.dirty = false;
                                // 重解析该块：若不再包含阻塞修订，自动恢复为可编辑 Paragraph / Table
                                if let Ok(reparsed) = reparseSingleBlockFromXml(
                                    &cleanedBytes,
                                    &id,
                                    self.parsedDocx.as_ref(),
                                ) {
                                    wb.block = reparsed;
                                }
                                affected.push(format!("block:{}", id.asStr()));
                            }
                        }
                    } else if resolveInlineRevisionsInBlock(&mut wb.block, target, *action) {
                        wb.dirty = true;
                        affected.push(format!("block:{}", wb.block.id().asStr()));
                    }
                }
                affected.push("revisions".to_owned());
            }
            WordOp::UpdatePageSetup { pageSetup } => {
                self.ir.pageSetup = pageSetup.clone();
                self.pageSetupDirty = true;
                affected.push("pageSetup".to_owned());
            }
            WordOp::SetTrackChanges { enabled, author } => {
                self.ir.trackChangesEnabled = *enabled;
                if let Some(a) = author.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    self.defaultAuthor = a.to_owned();
                }
                self.settingsDirty = true;
                affected.push("settings".to_owned());
            }
            WordOp::ProposeChange {
                blockId,
                originalText,
                replacement,
                rationale,
                author,
            } => {
                let Some(idx) = findWorkingBlockIndex(&self.workingBlocks, blockId) else {
                    return Err(DocError::notFound(format!("未找到目标段落：{}", blockId.asStr())));
                };
                let WordBlock::Paragraph { inlines, .. } = &mut self.workingBlocks[idx].block else {
                    return Err(DocError::bad("仅支持对段落块提出修订建议"));
                };
                let authorName = if author.trim().is_empty() {
                    self.defaultAuthor.clone()
                } else {
                    author.trim().to_owned()
                };
                let dateIso = currentUtcIso();
                let proposal = TrackChangeProposal {
                    originalText: originalText.clone(),
                    replacement: replacement.clone(),
                    rationale: rationale.clone(),
                    author: authorName.clone(),
                    dateIso: dateIso.clone(),
                    contextBefore: None,
                    contextAfter: None,
                };
                let commentId = if !rationale.trim().is_empty() {
                    Some(self.nextCommentId)
                } else {
                    None
                };
                if !applyProposalToParagraphInlines(
                    inlines,
                    &proposal,
                    self.nextRevId,
                    self.nextRevId + 1,
                    commentId,
                ) {
                    return Err(DocError::new(
                        409,
                        "TEXT_NOT_FOUND",
                        "在目标段落中未匹配到待替换原文，请重新读取最新段落后再试",
                    ));
                }
                self.nextRevId += 2;
                self.workingBlocks[idx].dirty = true;
                self.ir.trackChangesEnabled = true;
                self.settingsDirty = true;
                if let Some(cid) = commentId {
                    self.nextCommentId += 1;
                    let paraId = self.idAllocator.allocateFreshParaIdHex();
                    let durableId = self.idAllocator.allocateFreshParaIdHex();
                    self.ir.comments.push(WordCommentThread {
                        id: cid,
                        root: WordCommentEntry {
                            id: cid,
                            author: authorName,
                            initials: None,
                            dateIso,
                            text: rationale.trim().to_owned(),
                            paraId: Some(paraId),
                            durableId: Some(durableId),
                        },
                        replies: Vec::new(),
                        resolved: false,
                        anchorBlockId: Some(blockId.clone()),
                    });
                    self.commentsDirty = true;
                    affected.push("comments".to_owned());
                }
                affected.push(format!("block:{}", blockId.asStr()));
                affected.push("revisions".to_owned());
            }
        }

        self.syncIrBlocksAndRevisions();
        Ok(affected)
    }

    /// 同步更新 `self.ir.blocks` 与 `self.ir.revisions` 列表。
    fn syncIrBlocksAndRevisions(&mut self) {
        self.ir.blocks = self.workingBlocks.iter().map(|w| w.block.clone()).collect();
        let mut revs = Vec::new();
        for blk in &self.ir.blocks {
            collectBlockRevisions(blk, &mut revs);
        }
        self.ir.revisions = revs;
        if let Some(parsed) = self.parsedDocx.as_mut() {
            parsed.ir.pageSetup = self.ir.pageSetup.clone();
            parsed.ir.comments = self.ir.comments.clone();
            parsed.ir.trackChangesEnabled = self.ir.trackChangesEnabled;
        }
    }

    /// 构造局部写回 `PatchPlan`（适用于 `.docx` / `.docm` / `.dotx`）；与外部 `docProps` 补丁可合并写入同一 ZIP。
    pub fn buildPatchPlan<R: Read + Seek>(
        &self,
        sourcePkg: &mut ZipPackage<R>,
    ) -> Result<PatchPlan, DocError> {
        let Some(parsed) = self.parsedDocx.as_ref() else {
            return Err(DocError::bad("非 OOXML Word 文档不支持局部 PatchPlan 写回"));
        };
        let existingSettings = sourcePkg.readEntry("word/settings.xml")?;
        buildDocxPatchPlan(
            parsed,
            &self.workingBlocks,
            self.pageSetupDirty,
            self.commentsDirty,
            self.settingsDirty,
            existingSettings.as_deref(),
            &self.newMedia,
        )
    }

    /// 将当前会话序列化为目标格式字节流（`.docx` 优先走 `PatchPlan` 原样拷贝写回；`.docm → .docx` 自动剥离宏；`.rtf` 输出 RTF）。
    pub fn serializeToBytes(&self, targetFormat: Option<&str>) -> Result<Vec<u8>, DocError> {
        let target = targetFormat
            .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase());
        match target.as_deref() {
            Some("rtf") => Ok(buildRtfFromIr(&self.ir).into_bytes()),
            Some("md" | "markdown") => Ok(docIrToMarkdown(&self.ir, &BTreeMap::new()).into_bytes()),
            _ => {
                if self.parsedDocx.is_some() {
                    let mut pkg = ZipPackage::open(Cursor::new(self.rawSourceBytes.as_slice()))?;
                    let plan = self.buildPatchPlan(&mut pkg)?;
                    let bytes = if plan.isEmpty() {
                        self.rawSourceBytes.clone()
                    } else {
                        pkg.writePatchedTo(&plan, Cursor::new(Vec::new()))?
                            .into_inner()
                    };
                    let wantNormalizeToDocx = target.as_deref() == Some("docx")
                        && (matches!(
                            self.backingKind,
                            WordBackingKind::Docm | WordBackingKind::Dotx
                        ) || self
                            .parsedDocx
                            .as_ref()
                            .is_some_and(|p| p.isMacroEnabled || p.isTemplate));
                    if wantNormalizeToDocx {
                        stripDocmMacros(&bytes)
                    } else {
                        Ok(bytes)
                    }
                } else {
                    match (self.backingKind, target.as_deref()) {
                        (WordBackingKind::Ole2ReadOnly | WordBackingKind::HtmlWord, None) => {
                            Err(DocError::new(
                                403,
                                "READ_ONLY",
                                "旧版 .doc（二进制或 HTML 伪装）不支持原位保存，请另存为 .docx 副本",
                            ))
                        }
                        (WordBackingKind::Rtf, None) => Ok(buildRtfFromIr(&self.ir).into_bytes()),
                        _ => {
                            let mut allMedia = self.newMedia.clone();
                            if let Some(p) = self.parsedDocx.as_ref() {
                                for (k, v) in &p.mediaByAssetId {
                                    allMedia.entry(k.clone()).or_insert_with(|| v.clone());
                                }
                            }
                            buildDocxFromIr(&self.ir, None, &allMedia)
                        }
                    }
                }
            }
        }
    }
}

fn ensureBlockId(block: &mut WordBlock, id: &BlockId) {
    match block {
        WordBlock::Paragraph { id: bid, .. }
        | WordBlock::Table { id: bid, .. }
        | WordBlock::ContentControl { id: bid, .. }
        | WordBlock::PageBreak { id: bid }
        | WordBlock::PreservedOpaque { id: bid, .. } => {
            *bid = id.clone();
        }
    }
}

fn collectBlockRevisions(block: &WordBlock, out: &mut Vec<WordRevisionMeta>) {
    match block {
        WordBlock::Paragraph { id, inlines, .. } => {
            collectInlineRevisions(id, inlines, out);
        }
        WordBlock::Table { rows, .. } => {
            for row in rows {
                for cell in &row.cells {
                    for child in &cell.blocks {
                        collectBlockRevisions(child, out);
                    }
                }
            }
        }
        WordBlock::ContentControl { children, .. } => {
            for child in children {
                collectBlockRevisions(child, out);
            }
        }
        WordBlock::PreservedOpaque {
            id,
            reason,
            revisionIds,
            ..
        } => {
            let kind = match reason {
                crate::word::ir::PreservedReason::FormattingRevision => Some(RevisionKind::Format),
                crate::word::ir::PreservedReason::TableRevision => Some(RevisionKind::Table),
                crate::word::ir::PreservedReason::MoveRevision => Some(RevisionKind::Move),
                _ => None,
            };
            if let Some(k) = kind {
                for &rid in revisionIds {
                    out.push(WordRevisionMeta {
                        revId: rid,
                        kind: k,
                        author: String::new(),
                        dateIso: String::new(),
                        blockId: id.clone(),
                        summary: reason.labelZh().to_owned(),
                    });
                }
            }
        }
        WordBlock::PageBreak { .. } => {}
    }
}

fn collectInlineRevisions(
    blockId: &BlockId,
    inlines: &[WordInline],
    out: &mut Vec<WordRevisionMeta>,
) {
    for inl in inlines {
        match inl {
            WordInline::RevisionIns {
                revId,
                author,
                dateIso,
                children,
            } => {
                out.push(WordRevisionMeta {
                    revId: *revId,
                    kind: RevisionKind::Insert,
                    author: author.clone(),
                    dateIso: dateIso.clone(),
                    blockId: blockId.clone(),
                    summary: inlinesPlainText(children, true),
                });
                collectInlineRevisions(blockId, children, out);
            }
            WordInline::RevisionDel {
                revId,
                author,
                dateIso,
                children,
            } => {
                out.push(WordRevisionMeta {
                    revId: *revId,
                    kind: RevisionKind::Delete,
                    author: author.clone(),
                    dateIso: dateIso.clone(),
                    blockId: blockId.clone(),
                    summary: inlinesPlainText(children, true),
                });
                collectInlineRevisions(blockId, children, out);
            }
            WordInline::Hyperlink { children, .. } => {
                collectInlineRevisions(blockId, children, out);
            }
            _ => {}
        }
    }
}

/// 将刚解决完复杂修订的单块 XML 重新构造成极简 DOCX 片段并解析，自动解除其只读态。
fn reparseSingleBlockFromXml(
    blockXml: &[u8],
    blockId: &BlockId,
    _parsedDocx: Option<&ParsedDocx>,
) -> Result<WordBlock, DocError> {
    let wrapped = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"><w:body>{}</w:body></w:document>"#,
        String::from_utf8_lossy(blockXml)
    );
    let mut zipBuf = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut zipBuf);
        let opt = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let ct = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
        let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
        use std::io::Write;
        writer.start_file("[Content_Types].xml", opt).map_err(|_| DocError::bad("重解析失败"))?;
        writer.write_all(ct.as_bytes()).map_err(|_| DocError::bad("重解析失败"))?;
        writer.start_file("_rels/.rels", opt).map_err(|_| DocError::bad("重解析失败"))?;
        writer.write_all(rels.as_bytes()).map_err(|_| DocError::bad("重解析失败"))?;
        writer.start_file("word/document.xml", opt).map_err(|_| DocError::bad("重解析失败"))?;
        writer.write_all(wrapped.as_bytes()).map_err(|_| DocError::bad("重解析失败"))?;
        writer.finish().map_err(|_| DocError::bad("重解析失败"))?;
    }
    let parsed = parseDocxBytes(&zipBuf.into_inner())?;
    let mut blk = parsed
        .ir
        .blocks
        .into_iter()
        .next()
        .ok_or_else(|| DocError::bad("重解析结果为空"))?;
    ensureBlockId(&mut blk, blockId);
    Ok(blk)
}

fn buildSearchSnippet(text: &str, startByte: usize, endByte: usize) -> String {
    let mut s = startByte.saturating_sub(36);
    while s > 0 && !text.is_char_boundary(s) {
        s -= 1;
    }
    let mut e = endByte.saturating_add(48).min(text.len());
    while e < text.len() && !text.is_char_boundary(e) {
        e += 1;
    }
    text[s..e].trim().to_owned()
}

fn currentUtcIso() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // 简易无依赖 UTC ISO-8601 格式化
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;
    let (year, month, day) = civilFromDays(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}Z")
}

fn civilFromDays(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + if m <= 2 { 1 } else { 0 }, m as u32, d as u32)
}

fn decodeBase64Strict(input: &str) -> Result<Vec<u8>, DocError> {
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if !clean.len().is_multiple_of(4) {
        return Err(DocError::bad("图片 Base64 编码长度无效"));
    }
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.as_chunks::<4>().0 {
        let mut vals = [0u8; 4];
        let mut pad = 0usize;
        for (i, &b) in chunk.iter().enumerate() {
            if b == b'=' {
                pad += 1;
                vals[i] = 0;
            } else {
                vals[i] = match b {
                    b'A'..=b'Z' => b - b'A',
                    b'a'..=b'z' => b - b'a' + 26,
                    b'0'..=b'9' => b - b'0' + 52,
                    b'+' => 62,
                    b'/' => 63,
                    _ => return Err(DocError::bad("图片 Base64 包含非法字符")),
                };
            }
        }
        out.push((vals[0] << 2) | (vals[1] >> 4));
        if pad < 2 {
            out.push((vals[1] << 4) | (vals[2] >> 2));
        }
        if pad < 1 {
            out.push((vals[2] << 6) | vals[3]);
        }
    }
    Ok(out)
}
