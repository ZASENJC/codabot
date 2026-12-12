//! 跨块结构索引、配对检查与删除边界修正（`docs/codaDocsWordDesign.md` §3.3）。
//!
//! 覆盖：
//! - 书签（`w:bookmarkStart` / `End`）、权限范围（`w:permStart` / `End`）：删除区间仅覆盖一端时把孤立端移到相邻保留块边界（范围收缩）；两端全在删除区间内时整体删除；
//! - 批注范围（`w:commentRangeStart` / `End` + `w:commentReference`）：同上，整体删除时返回待清理的 `commentIds` 同步删除 `comments*.xml` 对应条目；
//! - 节属性（`w:pPr/w:sectPr`）：删除带 `sectionBreak` 的段落时优先把 `sectPr` 移到前一个保留段落，否则要求调用方显式确认 `allowSectionBreakDelete`；
//! - 移动修订与不可安全处理的跨块结构冲突时返回 `CrossBlockConflict`。

use crate::word::ir::{AnchorEdge, AnchorKind, BlockId, PreservedReason, WordBlock, WordInline};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrossBlockEntry {
    pub kind: AnchorKind,
    pub anchorId: u64,
    pub name: Option<String>,
    pub startBlockIdx: usize,
    pub endBlockIdx: usize,
}

#[derive(Debug, Clone, Default)]
pub struct CrossBlockIndex {
    pub entries: Vec<CrossBlockEntry>,
}

/// 删除块计划的修正动作。
#[derive(Debug, Clone, Default)]
pub struct DeletionAdjustmentPlan {
    /// 需整体从 `comments*.xml` 删除的批注 ID 集合。
    pub removedCommentIds: BTreeSet<u64>,
    /// 需移动到保留块边界的孤立锚点：`(目标保留块索引, 是否插入到块尾, Anchor)`。
    pub relocatedAnchors: Vec<(usize, bool, WordInline)>,
    /// 需把被删段落的 `sectPr` 转移到的保留块索引：`(源被删块索引, 目标保留块索引)`。
    pub relocatedSectPr: Vec<(usize, usize)>,
    /// 无法安全执行的冲突列表。
    pub conflicts: Vec<String>,
}

impl CrossBlockIndex {
    /// 扫描顶层块列表，建立所有跨块锚点（书签、批注范围、权限范围、移动修订）的起止块索引。
    pub fn build(blocks: &[WordBlock]) -> Self {
        let mut starts: HashMap<(u8, u64), (usize, AnchorKind, Option<String>)> = HashMap::new();
        let mut ends: HashMap<(u8, u64), (usize, AnchorKind)> = HashMap::new();

        for (idx, block) in blocks.iter().enumerate() {
            collectBlockAnchors(block, idx, &mut starts, &mut ends);
        }

        let mut entries = Vec::new();
        let mut seenKeys = BTreeSet::new();
        for (key, (startIdx, kind, name)) in &starts {
            seenKeys.insert(*key);
            let endIdx = ends.get(key).map(|(e, _)| *e).unwrap_or(*startIdx);
            entries.push(CrossBlockEntry {
                kind: *kind,
                anchorId: key.1,
                name: name.clone(),
                startBlockIdx: (*startIdx).min(endIdx),
                endBlockIdx: (*startIdx).max(endIdx),
            });
        }
        for (key, (endIdx, kind)) in &ends {
            if !seenKeys.contains(key) {
                entries.push(CrossBlockEntry {
                    kind: *kind,
                    anchorId: key.1,
                    name: None,
                    startBlockIdx: *endIdx,
                    endBlockIdx: *endIdx,
                });
            }
        }
        Self { entries }
    }

    /// 评估删除指定块索引集合的影响并生成安全的范围收缩与迁移计划。
    pub fn planDeletion(
        &self,
        blocks: &[WordBlock],
        removeIndices: &BTreeSet<usize>,
        allowOpaque: bool,
        allowSectionBreakDelete: bool,
    ) -> DeletionAdjustmentPlan {
        let mut plan = DeletionAdjustmentPlan::default();
        if removeIndices.is_empty() {
            return plan;
        }

        // 1. 检查 PreservedOpaque 与移动修订保护
        for &idx in removeIndices {
            let Some(block) = blocks.get(idx) else {
                continue;
            };
            if let WordBlock::PreservedOpaque { reason, .. } = block {
                if !allowOpaque {
                    plan.conflicts.push(format!(
                        "块 {} 包含只读保护内容（{}），需显式确认 allowOpaque 才可删除",
                        block.id().asStr(),
                        reason.labelZh()
                    ));
                }
                if *reason == PreservedReason::MoveRevision && !allowOpaque {
                    plan.conflicts.push(format!(
                        "块 {} 含移动修订范围，需成对解决后再删除",
                        block.id().asStr()
                    ));
                }
            }
        }

        let survivingIndices: Vec<usize> = (0..blocks.len())
            .filter(|i| !removeIndices.contains(i))
            .collect();

        // 2. 处理分节符段落（w:pPr/w:sectPr）
        for &idx in removeIndices {
            if let Some(WordBlock::Paragraph {
                sectionBreak: true,
                id,
                ..
            }) = blocks.get(idx)
            {
                let prevSurviving = survivingIndices
                    .iter()
                    .rev()
                    .copied()
                    .find(|&s| s < idx && matches!(blocks.get(s), Some(WordBlock::Paragraph { .. })));
                let nextSurviving = survivingIndices
                    .iter()
                    .copied()
                    .find(|&s| s > idx && matches!(blocks.get(s), Some(WordBlock::Paragraph { .. })));
                if let Some(target) = prevSurviving.or(nextSurviving) {
                    plan.relocatedSectPr.push((idx, target));
                } else if !allowSectionBreakDelete {
                    plan.conflicts.push(format!(
                        "删除分节段落 {} 将删除分节符，需主人确认后重试",
                        id.asStr()
                    ));
                }
            }
        }

        // 3. 检查跨块锚点配对（书签 / 权限 / 批注范围）
        for entry in &self.entries {
            let startRemoved = removeIndices.contains(&entry.startBlockIdx);
            let endRemoved = removeIndices.contains(&entry.endBlockIdx);
            if !startRemoved && !endRemoved {
                continue;
            }
            if startRemoved && endRemoved {
                // 两端均在删除范围内：整体删除；若为批注则同步移除 comments*.xml
                if entry.kind == AnchorKind::CommentRange {
                    plan.removedCommentIds.insert(entry.anchorId);
                }
                continue;
            }
            // 仅删掉一端：执行范围收缩，把孤立标记移到相邻保留块边界
            if entry.kind == AnchorKind::MoveFromRange || entry.kind == AnchorKind::MoveToRange {
                plan.conflicts.push(format!(
                    "删除操作破坏移动修订范围 #{} 的配对，已阻止以保护文档完整性",
                    entry.anchorId
                ));
                continue;
            }
            if startRemoved {
                // 起始块被删，寻找 > startBlockIdx 且 <= endBlockIdx 的首个保留段落（仅限 Paragraph，防丢锚点）
                let target = survivingIndices.iter().copied().find(|&s| {
                    s > entry.startBlockIdx
                        && s <= entry.endBlockIdx
                        && matches!(blocks.get(s), Some(WordBlock::Paragraph { .. }))
                });
                if let Some(t) = target {
                    plan.relocatedAnchors.push((
                        t,
                        false,
                        WordInline::Anchor {
                            kind: entry.kind,
                            anchorId: entry.anchorId,
                            edge: AnchorEdge::Start,
                            name: entry.name.clone(),
                        },
                    ));
                } else if entry.kind == AnchorKind::CommentRange {
                    plan.removedCommentIds.insert(entry.anchorId);
                }
            } else {
                // 结束块被删，寻找 >= startBlockIdx 且 < endBlockIdx 的最后一个保留段落（仅限 Paragraph）
                let target = survivingIndices.iter().rev().copied().find(|&s| {
                    s >= entry.startBlockIdx
                        && s < entry.endBlockIdx
                        && matches!(blocks.get(s), Some(WordBlock::Paragraph { .. }))
                });
                if let Some(t) = target {
                    plan.relocatedAnchors.push((
                        t,
                        true,
                        WordInline::Anchor {
                            kind: entry.kind,
                            anchorId: entry.anchorId,
                            edge: AnchorEdge::End,
                            name: None,
                        },
                    ));
                    if entry.kind == AnchorKind::CommentRange {
                        plan.relocatedAnchors.push((
                            t,
                            true,
                            WordInline::Anchor {
                                kind: AnchorKind::CommentRef,
                                anchorId: entry.anchorId,
                                edge: AnchorEdge::Point,
                                name: None,
                            },
                        ));
                    }
                } else if entry.kind == AnchorKind::CommentRange {
                    plan.removedCommentIds.insert(entry.anchorId);
                }
            }
        }

        // 同步扫描被删块中只带单点 CommentRef 的批注
        let mut survivingCommentRefs = BTreeSet::new();
        for &idx in &survivingIndices {
            if let Some(block) = blocks.get(idx) {
                collectCommentIds(block, &mut survivingCommentRefs);
            }
        }
        for &idx in removeIndices {
            if let Some(block) = blocks.get(idx) {
                let mut deletedIds = BTreeSet::new();
                collectCommentIds(block, &mut deletedIds);
                for cid in deletedIds {
                    if !survivingCommentRefs.contains(&cid) {
                        plan.removedCommentIds.insert(cid);
                    }
                }
            }
        }

        plan
    }
}

/// 将 `relocatedAnchors` 应用到目标保留段落，并按 `relocatedSectPr` 标记保留段落的 `sectionBreak`。
pub fn applyDeletionAdjustmentsToBlocks(
    blocks: &mut [WordBlock],
    plan: &DeletionAdjustmentPlan,
) -> BTreeSet<BlockId> {
    let mut dirtyBlockIds = BTreeSet::new();
    let mut byTarget: BTreeMap<usize, Vec<(bool, WordInline)>> = BTreeMap::new();
    for (targetIdx, atEnd, anchor) in &plan.relocatedAnchors {
        byTarget
            .entry(*targetIdx)
            .or_default()
            .push((*atEnd, anchor.clone()));
    }
    for (targetIdx, items) in byTarget {
        if let Some(WordBlock::Paragraph { id, inlines, .. }) = blocks.get_mut(targetIdx) {
            for (atEnd, anchor) in items {
                if atEnd {
                    inlines.push(anchor);
                } else {
                    inlines.insert(0, anchor);
                }
            }
            dirtyBlockIds.insert(id.clone());
        }
    }
    for &(_, targetIdx) in &plan.relocatedSectPr {
        if let Some(WordBlock::Paragraph {
            id, sectionBreak, ..
        }) = blocks.get_mut(targetIdx)
        {
            *sectionBreak = true;
            dirtyBlockIds.insert(id.clone());
        }
    }
    dirtyBlockIds
}

fn kindCode(kind: AnchorKind) -> u8 {
    match kind {
        AnchorKind::Bookmark => 1,
        AnchorKind::CommentRange => 2,
        AnchorKind::CommentRef => 3,
        AnchorKind::Permission => 4,
        AnchorKind::MoveFromRange => 5,
        AnchorKind::MoveToRange => 6,
        AnchorKind::FieldBegin | AnchorKind::FieldSeparate | AnchorKind::FieldEnd => 7,
    }
}

fn collectBlockAnchors(
    block: &WordBlock,
    blockIdx: usize,
    starts: &mut HashMap<(u8, u64), (usize, AnchorKind, Option<String>)>,
    ends: &mut HashMap<(u8, u64), (usize, AnchorKind)>,
) {
    match block {
        WordBlock::Paragraph { inlines, .. } => {
            collectInlineAnchors(inlines, blockIdx, starts, ends);
        }
        WordBlock::Table { rows, .. } => {
            for row in rows {
                for cell in &row.cells {
                    for child in &cell.blocks {
                        collectBlockAnchors(child, blockIdx, starts, ends);
                    }
                }
            }
        }
        WordBlock::ContentControl { children, .. } => {
            for child in children {
                collectBlockAnchors(child, blockIdx, starts, ends);
            }
        }
        WordBlock::PageBreak { .. } | WordBlock::PreservedOpaque { .. } => {}
    }
}

fn collectInlineAnchors(
    inlines: &[WordInline],
    blockIdx: usize,
    starts: &mut HashMap<(u8, u64), (usize, AnchorKind, Option<String>)>,
    ends: &mut HashMap<(u8, u64), (usize, AnchorKind)>,
) {
    for inl in inlines {
        match inl {
            WordInline::Anchor {
                kind,
                anchorId,
                edge,
                name,
            } => {
                if !matches!(
                    kind,
                    AnchorKind::Bookmark
                        | AnchorKind::CommentRange
                        | AnchorKind::Permission
                        | AnchorKind::MoveFromRange
                        | AnchorKind::MoveToRange
                ) {
                    continue;
                }
                let key = (kindCode(*kind), *anchorId);
                match edge {
                    AnchorEdge::Start => {
                        starts
                            .entry(key)
                            .or_insert_with(|| (blockIdx, *kind, name.clone()));
                    }
                    AnchorEdge::End => {
                        ends.insert(key, (blockIdx, *kind));
                    }
                    AnchorEdge::Point => {}
                }
            }
            WordInline::Hyperlink { children, .. }
            | WordInline::RevisionIns { children, .. }
            | WordInline::RevisionDel { children, .. } => {
                collectInlineAnchors(children, blockIdx, starts, ends);
            }
            _ => {}
        }
    }
}

fn collectCommentIds(block: &WordBlock, out: &mut BTreeSet<u64>) {
    match block {
        WordBlock::Paragraph { inlines, .. } => collectInlineCommentIds(inlines, out),
        WordBlock::Table { rows, .. } => {
            for row in rows {
                for cell in &row.cells {
                    for child in &cell.blocks {
                        collectCommentIds(child, out);
                    }
                }
            }
        }
        WordBlock::ContentControl { children, .. } => {
            for child in children {
                collectCommentIds(child, out);
            }
        }
        _ => {}
    }
}

fn collectInlineCommentIds(inlines: &[WordInline], out: &mut BTreeSet<u64>) {
    for inl in inlines {
        match inl {
            WordInline::Anchor {
                kind: AnchorKind::CommentRange | AnchorKind::CommentRef,
                anchorId,
                ..
            } => {
                out.insert(*anchorId);
            }
            WordInline::Hyperlink { children, .. }
            | WordInline::RevisionIns { children, .. }
            | WordInline::RevisionDel { children, .. } => collectInlineCommentIds(children, out),
            _ => {}
        }
    }
}
