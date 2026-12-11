//! Word 原生修订追踪与批注线程读写（`docs/codaDocsWordDesign.md` §3.6）。
//!
//! 覆盖：
//! - 插入 / 删除修订（`w:ins` / `w:del`）的生成、文本级建议切分（供 Science 与 Agent `docProposeChanges` 共用）与逐条/全部接受拒绝；
//! - 格式修订（`w:rPrChange` / `w:pPrChange` / `w:sectPrChange`）与表格修订（`w:tblPrChange` / `w:tcPrChange` / `w:trPr` 下 `w:ins`/`w:del` / `w:cellIns`/`w:cellDel`/`w:cellMerge`）的接受与拒绝（恢复旧属性后由会话重解析解除只读）；
//! - 自闭合 `<w:settings/>` 安全展开并写入 `<w:trackRevisions/>`；
//! - 批注线程序列化：`word/comments.xml`、`word/commentsExtended.xml`（`w15:paraIdParent` + `w15:done`）、
//!   `word/commentsIds.xml`（`w16cid:durableId`）、`word/commentsExtensible.xml` 与 `word/people.xml`。

use crate::{
    error::DocError,
    ooxml::{
        opc::{ContentTypes, Relationships, validateSafeXml},
        xmlPatch::{escapeXmlAttr, escapeXmlText},
    },
    word::ir::{
        AnchorEdge, AnchorKind, RevisionAction, RunStyle, WordBlock, WordCommentEntry,
        WordCommentThread, WordInline, inlinesPlainText,
    },
};
use quick_xml::{Reader, events::Event};
use std::collections::BTreeSet;

pub const commentsRelType: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments";
pub const commentsExtRelType: &str =
    "http://schemas.microsoft.com/office/2011/relationships/commentsExtended";
pub const commentsIdsRelType: &str =
    "http://schemas.microsoft.com/office/2016/09/relationships/commentsIds";
pub const commentsExtensibleRelType: &str =
    "http://schemas.microsoft.com/office/2018/08/relationships/commentsExtensible";
pub const peopleRelType: &str =
    "http://schemas.microsoft.com/office/2011/relationships/people";

pub const commentsContentType: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml";
pub const commentsExtContentType: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtended+xml";
pub const commentsIdsContentType: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.commentsIds+xml";
pub const commentsExtensibleContentType: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtensible+xml";
pub const peopleContentType: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.people+xml";

/// 供 Science 与 Agent `docProposeChanges` 共用的单条修订建议项。
#[derive(Debug, Clone)]
pub struct TrackChangeProposal {
    pub originalText: String,
    pub replacement: String,
    pub rationale: String,
    pub author: String,
    pub dateIso: String,
    pub contextBefore: Option<String>,
    pub contextAfter: Option<String>,
}

struct ProposalApplyCtx<'a> {
    replacement: &'a str,
    author: &'a str,
    dateIso: &'a str,
    delRevId: u64,
    insRevId: u64,
    commentId: Option<u64>,
}

fn inlineVisibleByteLen(item: &WordInline) -> usize {
    match item {
        WordInline::Run { text, .. } => text.len(),
        WordInline::Image { alt, .. } => {
            if alt.is_empty() {
                0
            } else {
                alt.len() + 2
            }
        }
        WordInline::Hyperlink { children, .. } | WordInline::RevisionIns { children, .. } => {
            children.iter().map(inlineVisibleByteLen).sum()
        }
        WordInline::Tab | WordInline::LineBreak => 1,
        WordInline::RevisionDel { .. }
        | WordInline::Anchor { .. }
        | WordInline::FootnoteRef { .. } => 0,
    }
}

fn emitProposalReplacement(
    out: &mut Vec<WordInline>,
    deletedChildren: &mut Vec<WordInline>,
    trailingZeroWidth: &mut Vec<WordInline>,
    firstDeletedStyle: &Option<RunStyle>,
    ctx: &ProposalApplyCtx<'_>,
) {
    if let Some(cid) = ctx.commentId {
        out.push(WordInline::Anchor {
            kind: AnchorKind::CommentRange,
            anchorId: cid,
            edge: AnchorEdge::Start,
            name: None,
        });
    }
    out.push(WordInline::RevisionDel {
        revId: ctx.delRevId,
        author: ctx.author.to_owned(),
        dateIso: ctx.dateIso.to_owned(),
        children: std::mem::take(deletedChildren),
    });
    if !ctx.replacement.is_empty() {
        out.push(WordInline::RevisionIns {
            revId: ctx.insRevId,
            author: ctx.author.to_owned(),
            dateIso: ctx.dateIso.to_owned(),
            children: vec![WordInline::Run {
                text: ctx.replacement.to_owned(),
                style: firstDeletedStyle.clone().unwrap_or_default(),
            }],
        });
    }
    if let Some(cid) = ctx.commentId {
        out.push(WordInline::Anchor {
            kind: AnchorKind::CommentRange,
            anchorId: cid,
            edge: AnchorEdge::End,
            name: None,
        });
        out.push(WordInline::Anchor {
            kind: AnchorKind::CommentRef,
            anchorId: cid,
            edge: AnchorEdge::Point,
            name: None,
        });
    }
    out.append(trailingZeroWidth);
}

fn replaceVisibleRangeWithRevision(
    inlines: &[WordInline],
    baseOffset: usize,
    matchStart: usize,
    matchEnd: usize,
    ctx: &ProposalApplyCtx<'_>,
) -> Option<Vec<WordInline>> {
    let mut out = Vec::with_capacity(inlines.len() + 4);
    let mut cursor = baseOffset;
    let mut collecting = false;
    let mut inserted = false;
    let mut deletedChildren = Vec::new();
    let mut trailingZeroWidth = Vec::new();
    let mut firstDeletedStyle: Option<RunStyle> = None;

    for item in inlines {
        let len = inlineVisibleByteLen(item);
        let itemStart = cursor;
        let itemEnd = cursor + len;
        cursor = itemEnd;

        if len == 0 {
            if collecting {
                trailingZeroWidth.push(item.clone());
            } else {
                out.push(item.clone());
            }
            continue;
        }
        if itemEnd <= matchStart {
            out.push(item.clone());
            continue;
        }
        if itemStart >= matchEnd {
            if collecting {
                emitProposalReplacement(
                    &mut out,
                    &mut deletedChildren,
                    &mut trailingZeroWidth,
                    &firstDeletedStyle,
                    ctx,
                );
                collecting = false;
                inserted = true;
            }
            out.push(item.clone());
            continue;
        }

        // 与目标范围 [matchStart, matchEnd) 重叠
        match item {
            WordInline::Image { .. } | WordInline::RevisionIns { .. } => {
                // 不允许覆盖图片或向既有插入修订内再套修订
                return None;
            }
            WordInline::Hyperlink {
                href,
                relId,
                children,
            } => {
                if !collecting && itemStart <= matchStart && matchEnd <= itemEnd {
                    let nextChildren = replaceVisibleRangeWithRevision(
                        children, itemStart, matchStart, matchEnd, ctx,
                    )?;
                    out.push(WordInline::Hyperlink {
                        href: href.clone(),
                        relId: relId.clone(),
                        children: nextChildren,
                    });
                    inserted = true;
                } else {
                    // 跨超链接边界的建议拒绝原地拍平，保留原超链接结构
                    return None;
                }
            }
            WordInline::Run { text, style } => {
                let localStart = matchStart.saturating_sub(itemStart);
                let localEnd = (matchEnd - itemStart).min(text.len());
                if !text.is_char_boundary(localStart) || !text.is_char_boundary(localEnd) {
                    return None;
                }
                if localStart > 0 {
                    out.push(WordInline::Run {
                        text: text[..localStart].to_owned(),
                        style: style.clone(),
                    });
                }
                collecting = true;
                if localEnd > localStart {
                    if firstDeletedStyle.is_none() {
                        firstDeletedStyle = Some(style.clone());
                    }
                    deletedChildren.push(WordInline::Run {
                        text: text[localStart..localEnd].to_owned(),
                        style: style.clone(),
                    });
                }
                if itemEnd >= matchEnd {
                    emitProposalReplacement(
                        &mut out,
                        &mut deletedChildren,
                        &mut trailingZeroWidth,
                        &firstDeletedStyle,
                        ctx,
                    );
                    collecting = false;
                    inserted = true;
                }
                if localEnd < text.len() {
                    out.push(WordInline::Run {
                        text: text[localEnd..].to_owned(),
                        style: style.clone(),
                    });
                }
            }
            WordInline::Tab | WordInline::LineBreak => {
                collecting = true;
                deletedChildren.push(item.clone());
                if itemEnd >= matchEnd {
                    emitProposalReplacement(
                        &mut out,
                        &mut deletedChildren,
                        &mut trailingZeroWidth,
                        &firstDeletedStyle,
                        ctx,
                    );
                    collecting = false;
                    inserted = true;
                }
            }
            WordInline::RevisionDel { .. }
            | WordInline::Anchor { .. }
            | WordInline::FootnoteRef { .. } => {
                if collecting {
                    trailingZeroWidth.push(item.clone());
                } else {
                    out.push(item.clone());
                }
            }
        }
    }

    if collecting {
        emitProposalReplacement(
            &mut out,
            &mut deletedChildren,
            &mut trailingZeroWidth,
            &firstDeletedStyle,
            ctx,
        );
        inserted = true;
    }

    if inserted { Some(out) } else { None }
}

/// 在段落的 `inlines` 中把首次命中的 `originalText`（结合可选前后文消歧）原地切分替换为
/// `RevisionDel(originalText) + RevisionIns(replacement)`，并可选附带批注锚点；
/// 完整保留未命中范围内的超链接、图片、脚注、锚点、既有修订与混排样式。
/// 若命中并改写成功则返回 `true`。
pub fn applyProposalToParagraphInlines(
    inlines: &mut Vec<WordInline>,
    proposal: &TrackChangeProposal,
    delRevId: u64,
    insRevId: u64,
    commentId: Option<u64>,
) -> bool {
    if proposal.originalText.is_empty() {
        return false;
    }
    let plain = inlinesPlainText(inlines, false);
    let candidates = findDisambiguatedMatches(
        &plain,
        &proposal.originalText,
        proposal.contextBefore.as_deref(),
        proposal.contextAfter.as_deref(),
    );
    if candidates.is_empty() {
        return false;
    }

    let author = if proposal.author.trim().is_empty() {
        "Coda".to_owned()
    } else {
        proposal.author.trim().to_owned()
    };
    let dateIso = if proposal.dateIso.trim().is_empty() {
        "2026-01-01T00:00:00Z".to_owned()
    } else {
        proposal.dateIso.trim().to_owned()
    };
    let ctx = ProposalApplyCtx {
        replacement: &proposal.replacement,
        author: &author,
        dateIso: &dateIso,
        delRevId,
        insRevId,
        commentId,
    };

    for matchByteStart in candidates {
        let matchByteEnd = matchByteStart + proposal.originalText.len();
        if let Some(rebuilt) =
            replaceVisibleRangeWithRevision(inlines, 0, matchByteStart, matchByteEnd, &ctx)
        {
            *inlines = rebuilt;
            return true;
        }
    }
    false
}

fn isSimpleTextInline(item: &WordInline) -> bool {
    matches!(
        item,
        WordInline::Run { .. } | WordInline::Tab | WordInline::LineBreak
    )
}

fn sliceSimpleTextInlines(
    inlines: &[WordInline],
    startByte: usize,
    endByte: usize,
) -> Vec<WordInline> {
    if startByte >= endByte {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut cursor = 0usize;
    for item in inlines {
        match item {
            WordInline::Run { text, style } => {
                let itemStart = cursor;
                let itemEnd = cursor + text.len();
                cursor = itemEnd;
                if itemEnd <= startByte || itemStart >= endByte {
                    continue;
                }
                let ls = startByte.saturating_sub(itemStart);
                let le = (endByte - itemStart).min(text.len());
                if ls < le && text.is_char_boundary(ls) && text.is_char_boundary(le) {
                    out.push(WordInline::Run {
                        text: text[ls..le].to_owned(),
                        style: style.clone(),
                    });
                }
            }
            WordInline::Tab | WordInline::LineBreak => {
                let itemStart = cursor;
                let itemEnd = cursor + 1;
                cursor = itemEnd;
                if itemStart >= startByte && itemEnd <= endByte {
                    out.push(item.clone());
                }
            }
            _ => {}
        }
    }
    out
}

fn commonCharPrefixSuffixBytes(oldText: &str, newText: &str) -> (usize, usize) {
    let oldChars: Vec<char> = oldText.chars().collect();
    let newChars: Vec<char> = newText.chars().collect();
    let mut prefixChars = 0usize;
    while prefixChars < oldChars.len()
        && prefixChars < newChars.len()
        && oldChars[prefixChars] == newChars[prefixChars]
    {
        prefixChars += 1;
    }
    let mut suffixChars = 0usize;
    while suffixChars + prefixChars < oldChars.len()
        && suffixChars + prefixChars < newChars.len()
        && oldChars[oldChars.len() - 1 - suffixChars] == newChars[newChars.len() - 1 - suffixChars]
    {
        suffixChars += 1;
    }
    let prefixBytes: usize = oldChars[..prefixChars].iter().map(|c| c.len_utf8()).sum();
    let suffixBytes: usize = oldChars[oldChars.len() - suffixChars..]
        .iter()
        .map(|c| c.len_utf8())
        .sum();
    (prefixBytes, suffixBytes)
}

/// 修订模式开启时，把段落从 `oldInlines` 到 `newInlines` 的差异包装成原生 `w:del` / `w:ins`，
/// 保留未改动范围内的超链接、图片、脚注、锚点、既有修订与各 Run 独立样式。
pub fn diffParagraphInlinesToRevisions(
    oldInlines: &[WordInline],
    newInlines: &[WordInline],
    delRevId: u64,
    insRevId: u64,
    author: &str,
    dateIso: &str,
) -> Vec<WordInline> {
    if oldInlines == newInlines {
        return newInlines.to_vec();
    }
    let oldText = inlinesPlainText(oldInlines, false);
    let newText = inlinesPlainText(newInlines, false);
    if oldText == newText {
        return newInlines.to_vec();
    }

    // 1. 剥离完全一致的首尾结构节点（保留超链接/图片/脚注/锚点/混排 Run/既有修订）
    let mut prefixCount = 0usize;
    let minLen = oldInlines.len().min(newInlines.len());
    while prefixCount < minLen && oldInlines[prefixCount] == newInlines[prefixCount] {
        prefixCount += 1;
    }
    let mut suffixCount = 0usize;
    while suffixCount + prefixCount < minLen
        && oldInlines[oldInlines.len() - 1 - suffixCount]
            == newInlines[newInlines.len() - 1 - suffixCount]
    {
        suffixCount += 1;
    }

    let mut outPrefix: Vec<WordInline> = oldInlines[..prefixCount].to_vec();
    let outSuffix: Vec<WordInline> = oldInlines[oldInlines.len() - suffixCount..].to_vec();

    let mut oldStart = prefixCount;
    let mut oldEnd = oldInlines.len() - suffixCount;
    let newStart = prefixCount;
    let newEnd = newInlines.len() - suffixCount;

    // 2. 剥离中段首尾既有的零宽锚点与旧删除修订，避免被二次包裹或丢失
    while oldStart < oldEnd
        && matches!(
            oldInlines[oldStart],
            WordInline::Anchor { .. } | WordInline::RevisionDel { .. }
        )
    {
        outPrefix.push(oldInlines[oldStart].clone());
        oldStart += 1;
    }
    let mut peeledSuffix = Vec::new();
    while oldStart < oldEnd
        && matches!(
            oldInlines[oldEnd - 1],
            WordInline::Anchor { .. } | WordInline::RevisionDel { .. }
        )
    {
        oldEnd -= 1;
        peeledSuffix.push(oldInlines[oldEnd].clone());
    }
    peeledSuffix.reverse();

    let oldMid = &oldInlines[oldStart..oldEnd];
    let newMid = &newInlines[newStart..newEnd];

    let mut midOut = Vec::new();

    // 3. 同一超链接内部文字修改：递归在超链接内部生成修订，保留原链接
    if let (
        [
            WordInline::Hyperlink {
                href: oldHref,
                relId: oldRelId,
                children: oldChildren,
            },
        ],
        [
            WordInline::Hyperlink {
                href: newHref,
                relId: newRelId,
                children: newChildren,
            },
        ],
    ) = (oldMid, newMid)
        && oldHref == newHref
    {
        let diffedChildren = diffParagraphInlinesToRevisions(
            oldChildren,
            newChildren,
            delRevId,
            insRevId,
            author,
            dateIso,
        );
        midOut.push(WordInline::Hyperlink {
            href: oldHref.clone(),
            relId: oldRelId.clone().or_else(|| newRelId.clone()),
            children: diffedChildren,
        });
    } else if oldMid.iter().all(isSimpleTextInline) && newMid.iter().all(isSimpleTextInline) {
        // 4. 纯文本 Run 中段：按字符级前后缀切分并完整保留每个 Run 的独立样式
        let oldMidPlain = inlinesPlainText(oldMid, false);
        let newMidPlain = inlinesPlainText(newMid, false);
        let (prefixBytes, suffixBytes) = commonCharPrefixSuffixBytes(&oldMidPlain, &newMidPlain);

        midOut.extend(sliceSimpleTextInlines(oldMid, 0, prefixBytes));
        let deletedRuns =
            sliceSimpleTextInlines(oldMid, prefixBytes, oldMidPlain.len() - suffixBytes);
        let insertedRuns =
            sliceSimpleTextInlines(newMid, prefixBytes, newMidPlain.len() - suffixBytes);
        if !deletedRuns.is_empty() {
            midOut.push(WordInline::RevisionDel {
                revId: delRevId,
                author: author.to_owned(),
                dateIso: dateIso.to_owned(),
                children: deletedRuns,
            });
        }
        if !insertedRuns.is_empty() {
            midOut.push(WordInline::RevisionIns {
                revId: insRevId,
                author: author.to_owned(),
                dateIso: dateIso.to_owned(),
                children: insertedRuns,
            });
        }
        midOut.extend(sliceSimpleTextInlines(
            newMid,
            newMidPlain.len() - suffixBytes,
            newMidPlain.len(),
        ));
    } else {
        // 5. 混合富行内中段：保留非修订结构节点完整形态，防止超链接/图片/脚注/样式拍平丢失
        let mut deletedItems = Vec::new();
        for item in oldMid {
            match item {
                WordInline::Anchor { .. } | WordInline::RevisionDel { .. } => {
                    midOut.push(item.clone());
                }
                WordInline::RevisionIns { children, .. } => {
                    deletedItems.extend(children.iter().cloned());
                }
                other => deletedItems.push(other.clone()),
            }
        }
        let mut insertedItems = Vec::new();
        let mut preservedNewTail = Vec::new();
        for item in newMid {
            match item {
                WordInline::Anchor { .. }
                | WordInline::RevisionDel { .. }
                | WordInline::RevisionIns { .. } => {
                    preservedNewTail.push(item.clone());
                }
                other => insertedItems.push(other.clone()),
            }
        }
        if !deletedItems.is_empty() {
            midOut.push(WordInline::RevisionDel {
                revId: delRevId,
                author: author.to_owned(),
                dateIso: dateIso.to_owned(),
                children: deletedItems,
            });
        }
        if !insertedItems.is_empty() {
            midOut.push(WordInline::RevisionIns {
                revId: insRevId,
                author: author.to_owned(),
                dateIso: dateIso.to_owned(),
                children: insertedItems,
            });
        }
        midOut.extend(preservedNewTail);
    }

    let mut out = Vec::with_capacity(
        outPrefix.len() + midOut.len() + peeledSuffix.len() + outSuffix.len(),
    );
    out.extend(outPrefix);
    out.extend(midOut);
    out.extend(peeledSuffix);
    out.extend(outSuffix);
    out
}

fn findDisambiguatedMatches(
    haystack: &str,
    needle: &str,
    before: Option<&str>,
    after: Option<&str>,
) -> Vec<usize> {
    let mut matches = Vec::new();
    let mut offset = 0usize;
    while let Some(rel) = haystack[offset..].find(needle) {
        let pos = offset + rel;
        matches.push(pos);
        offset = pos + needle.len().max(1);
    }
    if matches.len() <= 1 {
        return matches;
    }
    let beforeTrim = before.map(str::trim).filter(|s| !s.is_empty());
    let afterTrim = after.map(str::trim).filter(|s| !s.is_empty());
    if beforeTrim.is_none() && afterTrim.is_none() {
        return matches;
    }
    let mut preferred = Vec::new();
    let mut fallback = Vec::new();
    for pos in matches {
        let prefixOk =
            beforeTrim.is_none_or(|b| haystack[..pos].ends_with(b) || haystack[..pos].contains(b));
        let suffixOk = afterTrim.is_none_or(|a| {
            let tail = &haystack[pos + needle.len()..];
            tail.starts_with(a) || tail.contains(a)
        });
        if prefixOk && suffixOk {
            preferred.push(pos);
        } else {
            fallback.push(pos);
        }
    }
    preferred.extend(fallback);
    preferred
}

/// 在 `DocIR` 块上接受或拒绝 `w:ins` / `w:del` 文本修订；返回是否修改了内容。
pub fn resolveInlineRevisionsInBlock(
    block: &mut WordBlock,
    targetRevId: Option<u64>,
    action: RevisionAction,
) -> bool {
    match block {
        WordBlock::Paragraph { inlines, .. } => {
            resolveInlineRevisions(inlines, targetRevId, action)
        }
        WordBlock::Table { rows, .. } => {
            let mut changed = false;
            for row in rows {
                for cell in &mut row.cells {
                    for child in &mut cell.blocks {
                        if resolveInlineRevisionsInBlock(child, targetRevId, action) {
                            changed = true;
                        }
                    }
                }
            }
            changed
        }
        WordBlock::ContentControl { children, .. } => {
            let mut changed = false;
            for child in children {
                if resolveInlineRevisionsInBlock(child, targetRevId, action) {
                    changed = true;
                }
            }
            changed
        }
        WordBlock::PageBreak { .. } | WordBlock::PreservedOpaque { .. } => false,
    }
}

fn resolveInlineRevisions(
    inlines: &mut Vec<WordInline>,
    targetRevId: Option<u64>,
    action: RevisionAction,
) -> bool {
    let mut changed = false;
    let mut next = Vec::with_capacity(inlines.len());
    for item in std::mem::take(inlines) {
        match item {
            WordInline::RevisionIns {
                revId,
                author,
                dateIso,
                mut children,
            } => {
                if targetRevId.is_none() || targetRevId == Some(revId) {
                    changed = true;
                    if action == RevisionAction::Accept {
                        resolveInlineRevisions(&mut children, targetRevId, action);
                        next.extend(children);
                    }
                    // Reject 插入：丢弃 children
                } else {
                    if resolveInlineRevisions(&mut children, targetRevId, action) {
                        changed = true;
                    }
                    next.push(WordInline::RevisionIns {
                        revId,
                        author,
                        dateIso,
                        children,
                    });
                }
            }
            WordInline::RevisionDel {
                revId,
                author,
                dateIso,
                mut children,
            } => {
                if targetRevId.is_none() || targetRevId == Some(revId) {
                    changed = true;
                    if action == RevisionAction::Reject {
                        resolveInlineRevisions(&mut children, targetRevId, action);
                        next.extend(children);
                    }
                    // Accept 删除：丢弃 children
                } else {
                    if resolveInlineRevisions(&mut children, targetRevId, action) {
                        changed = true;
                    }
                    next.push(WordInline::RevisionDel {
                        revId,
                        author,
                        dateIso,
                        children,
                    });
                }
            }
            WordInline::Hyperlink {
                href,
                relId,
                mut children,
            } => {
                if resolveInlineRevisions(&mut children, targetRevId, action) {
                    changed = true;
                }
                next.push(WordInline::Hyperlink {
                    href,
                    relId,
                    children,
                });
            }
            other => next.push(other),
        }
    }
    *inlines = next;
    changed
}

/// 直接在原始块 XML 上解决格式修订（`w:rPrChange`/`w:pPrChange`/`w:sectPrChange`）、
/// 表格修订（`w:tblPrChange`/`w:tcPrChange`/`w:tblGridChange`/`w:trPrChange`/行 `w:ins`/`w:del`/单元格修订）
/// 与移动修订（`w:moveFrom`/`w:moveTo`），返回清理后的新块 XML 字节流与是否发生了变更。
///
/// 解决后由会话重新解析该块：若不再含只读修订，块自动从 `PreservedOpaque` 恢复为可编辑 `Paragraph` / `Table`。
pub fn resolveComplexRevisionsInRawXml(
    rawXml: &[u8],
    targetRevId: Option<u64>,
    action: RevisionAction,
) -> Result<(Vec<u8>, bool), DocError> {
    validateSafeXml(rawXml)?;
    let xml = std::str::from_utf8(rawXml)
        .map_err(|_| DocError::new(400, "MALFORMED", "修订块 XML 不是有效 UTF-8"))?;

    // 针对 Accept / Reject 做结构化 XML 变换：
    // - *PrChange: Accept 直接删除整个 *PrChange 元素；Reject 提取 *PrChange 内保存的旧 *Pr 替换外层 *Pr；
    // - 表格行 w:trPr 内的 w:ins / w:del:
    //   * Accept + w:del => 删除整个 <w:tr>；Accept + w:ins => 仅删除 <w:ins/> 标记保留行；
    //   * Reject + w:ins => 删除整个 <w:tr>；Reject + w:del => 仅删除 <w:del/> 标记保留行；
    // - w:moveFrom / w:moveTo: Accept 保留 moveTo 内容删除 moveFrom；Reject 保留 moveFrom 内容删除 moveTo。
    let mut current = xml.to_owned();
    let mut changed = false;

    for (outerTag, changeTag) in [
        ("rPr", "rPrChange"),
        ("pPr", "pPrChange"),
        ("sectPr", "sectPrChange"),
        ("tblPr", "tblPrChange"),
        ("tcPr", "tcPrChange"),
        ("trPr", "trPrChange"),
        ("tblGrid", "tblGridChange"),
    ] {
        let (next, c) = resolvePrChangeElements(&current, outerTag, changeTag, targetRevId, action);
        if c {
            current = next;
            changed = true;
        }
    }

    for cellTag in ["cellIns", "cellDel", "cellMerge"] {
        let (next, c) = stripMatchingTag(&current, cellTag, targetRevId);
        if c {
            current = next;
            changed = true;
        }
    }

    // 处理表格行 w:trPr 下的 w:ins / w:del
    let (next, c) = resolveTableRowRevisions(&current, targetRevId, action);
    if c {
        current = next;
        changed = true;
    }

    // 处理移动修订 w:moveFrom / w:moveTo 及其起止标记
    let (next, c) = resolveMoveRevisions(&current, targetRevId, action);
    if c {
        current = next;
        changed = true;
    }

    Ok((current.into_bytes(), changed))
}

fn tagMatchesId(openTag: &str, targetRevId: Option<u64>) -> bool {
    let Some(expected) = targetRevId else {
        return true;
    };
    let patterns = [
        format!("w:id=\"{expected}\""),
        format!("w:id='{expected}'"),
        format!("id=\"{expected}\""),
        format!("id='{expected}'"),
    ];
    let bytes = openTag.as_bytes();
    for pat in &patterns {
        let mut cursor = 0usize;
        while let Some(rel) = openTag[cursor..].find(pat.as_str()) {
            let pos = cursor + rel;
            // 仅在属性边界（前导空白）匹配，绝不误命中 `paraId="..."` 等后缀同名属性
            if pos > 0 && bytes[pos - 1].is_ascii_whitespace() {
                return true;
            }
            cursor = pos + pat.len();
        }
    }
    false
}

fn resolvePrChangeElements(
    xml: &str,
    outerLocal: &str,
    changeLocal: &str,
    targetRevId: Option<u64>,
    action: RevisionAction,
) -> (String, bool) {
    let changeOpen = format!("<w:{changeLocal}");
    let changeClose = format!("</w:{changeLocal}>");
    if !xml.contains(&changeOpen) {
        return (xml.to_owned(), false);
    }

    if action == RevisionAction::Accept {
        return stripMatchingTag(xml, changeLocal, targetRevId);
    }

    // Reject：在包含匹配 changeTag 的 <w:outerLocal> 中，用 <w:changeLocal> 内保存的旧 <w:outerLocal> 替换整个外层 <w:outerLocal>
    let outerOpen = format!("<w:{outerLocal}");
    let outerClose = format!("</w:{outerLocal}>");
    let mut out = String::with_capacity(xml.len());
    let mut cursor = 0usize;
    let mut changed = false;

    while let Some(relStart) = xml[cursor..].find(&outerOpen) {
        let absStart = cursor + relStart;
        // 确保标签名精确匹配（后接空白或 '>' 或 '/'）
        let afterName = absStart + outerOpen.len();
        if !xml
            .as_bytes()
            .get(afterName)
            .is_some_and(|b| matches!(b, b' ' | b'>' | b'/' | b'\t' | b'\r' | b'\n'))
        {
            out.push_str(&xml[cursor..afterName]);
            cursor = afterName;
            continue;
        }
        // 寻找同级闭合 </w:outerLocal>（跳过内部嵌套的同名标签）
        let Some(absEnd) = findBalancedEnd(xml, absStart, outerLocal) else {
            break;
        };
        let segment = &xml[absStart..absEnd];
        if let Some(cStartRel) = segment.find(&changeOpen)
            && let Some(cEndRel) = findBalancedEnd(segment, cStartRel, changeLocal)
        {
            let changeElem = &segment[cStartRel..cEndRel];
            let openHeader = changeElem.split('>').next().unwrap_or("");
            if tagMatchesId(openHeader, targetRevId) {
                out.push_str(&xml[cursor..absStart]);
                // 提取 changeElem 内部的旧 <w:outerLocal ...>...</w:outerLocal> 或自闭合标签
                let innerStart = changeElem.find('>').map(|p| p + 1).unwrap_or(changeElem.len());
                let innerEnd = changeElem.rfind(&changeClose).unwrap_or(changeElem.len());
                let oldInner = if innerStart <= innerEnd {
                    changeElem[innerStart..innerEnd].trim()
                } else {
                    ""
                };
                if !oldInner.is_empty() {
                    out.push_str(oldInner);
                } else {
                    // 旧属性为空，写入空外层属性壳或移除
                    let _ = outerClose.as_str();
                }
                cursor = absEnd;
                changed = true;
                continue;
            }
        }
        out.push_str(&xml[cursor..absEnd]);
        cursor = absEnd;
    }
    out.push_str(&xml[cursor..]);
    (out, changed)
}

fn stripMatchingTag(xml: &str, localTag: &str, targetRevId: Option<u64>) -> (String, bool) {
    let openPat = format!("<w:{localTag}");
    if !xml.contains(&openPat) {
        return (xml.to_owned(), false);
    }
    let mut out = String::with_capacity(xml.len());
    let mut cursor = 0usize;
    let mut changed = false;
    while let Some(rel) = xml[cursor..].find(&openPat) {
        let absStart = cursor + rel;
        let afterName = absStart + openPat.len();
        if !xml
            .as_bytes()
            .get(afterName)
            .is_some_and(|b| matches!(b, b' ' | b'>' | b'/' | b'\t' | b'\r' | b'\n'))
        {
            out.push_str(&xml[cursor..afterName]);
            cursor = afterName;
            continue;
        }
        let Some(absEnd) = findBalancedEnd(xml, absStart, localTag) else {
            break;
        };
        let elem = &xml[absStart..absEnd];
        let openHeader = elem.split('>').next().unwrap_or("");
        if tagMatchesId(openHeader, targetRevId) {
            out.push_str(&xml[cursor..absStart]);
            changed = true;
        } else {
            out.push_str(&xml[cursor..absEnd]);
        }
        cursor = absEnd;
    }
    out.push_str(&xml[cursor..]);
    (out, changed)
}

fn resolveTableRowRevisions(
    xml: &str,
    targetRevId: Option<u64>,
    action: RevisionAction,
) -> (String, bool) {
    if !xml.contains("<w:trPr") {
        return (xml.to_owned(), false);
    }
    let openTr = "<w:tr";
    let mut out = String::with_capacity(xml.len());
    let mut cursor = 0usize;
    let mut changed = false;

    while let Some(rel) = xml[cursor..].find(openTr) {
        let absStart = cursor + rel;
        let afterName = absStart + openTr.len();
        if !xml
            .as_bytes()
            .get(afterName)
            .is_some_and(|b| matches!(b, b' ' | b'>' | b'\t' | b'\r' | b'\n'))
        {
            out.push_str(&xml[cursor..afterName]);
            cursor = afterName;
            continue;
        }
        let Some(absEnd) = findBalancedEnd(xml, absStart, "tr") else {
            break;
        };
        let rowXml = &xml[absStart..absEnd];
        if let Some(trPrStart) = rowXml.find("<w:trPr")
            && let Some(trPrEnd) = findBalancedEnd(rowXml, trPrStart, "trPr")
        {
            let trPrSlice = &rowXml[trPrStart..trPrEnd];
            let hasMatchingIns = containsMatchingTag(trPrSlice, "ins", targetRevId);
            let hasMatchingDel = containsMatchingTag(trPrSlice, "del", targetRevId);
            if hasMatchingIns || hasMatchingDel {
                out.push_str(&xml[cursor..absStart]);
                changed = true;
                let deleteRow = (action == RevisionAction::Accept && hasMatchingDel)
                    || (action == RevisionAction::Reject && hasMatchingIns);
                if !deleteRow {
                    // 仅剥离 trPr 内的修订标记，保留本行
                    let (cleanTrPr1, _) = stripMatchingTag(trPrSlice, "ins", targetRevId);
                    let (cleanTrPr2, _) = stripMatchingTag(&cleanTrPr1, "del", targetRevId);
                    out.push_str(&rowXml[..trPrStart]);
                    out.push_str(&cleanTrPr2);
                    out.push_str(&rowXml[trPrEnd..]);
                }
                cursor = absEnd;
                continue;
            }
        }
        out.push_str(&xml[cursor..absEnd]);
        cursor = absEnd;
    }
    out.push_str(&xml[cursor..]);
    (out, changed)
}

fn resolveMoveRevisions(
    xml: &str,
    targetRevId: Option<u64>,
    action: RevisionAction,
) -> (String, bool) {
    let mut cur = xml.to_owned();
    let mut changed = false;
    for tag in [
        "moveFromRangeStart",
        "moveFromRangeEnd",
        "moveToRangeStart",
        "moveToRangeEnd",
    ] {
        let (next, c) = stripMatchingTag(&cur, tag, targetRevId);
        if c {
            cur = next;
            changed = true;
        }
    }
    let (dropTag, unwrapTag) = match action {
        RevisionAction::Accept => ("moveFrom", "moveTo"),
        RevisionAction::Reject => ("moveTo", "moveFrom"),
    };
    let (next, c1) = stripMatchingTag(&cur, dropTag, targetRevId);
    cur = next;
    let (next, c2) = unwrapMatchingTag(&cur, unwrapTag, targetRevId);
    cur = next;
    (cur, changed || c1 || c2)
}

fn unwrapMatchingTag(xml: &str, localTag: &str, targetRevId: Option<u64>) -> (String, bool) {
    let openPat = format!("<w:{localTag}");
    let closePat = format!("</w:{localTag}>");
    if !xml.contains(&openPat) {
        return (xml.to_owned(), false);
    }
    let mut out = String::with_capacity(xml.len());
    let mut cursor = 0usize;
    let mut changed = false;
    while let Some(rel) = xml[cursor..].find(&openPat) {
        let absStart = cursor + rel;
        let afterName = absStart + openPat.len();
        if !xml
            .as_bytes()
            .get(afterName)
            .is_some_and(|b| matches!(b, b' ' | b'>' | b'/' | b'\t' | b'\r' | b'\n'))
        {
            out.push_str(&xml[cursor..afterName]);
            cursor = afterName;
            continue;
        }
        let Some(absEnd) = findBalancedEnd(xml, absStart, localTag) else {
            break;
        };
        let elem = &xml[absStart..absEnd];
        let openHeader = elem.split('>').next().unwrap_or("");
        if tagMatchesId(openHeader, targetRevId) {
            out.push_str(&xml[cursor..absStart]);
            if let Some(gt) = elem.find('>')
                && !elem[..gt].ends_with('/')
                && let Some(closePos) = elem.rfind(&closePat)
                && gt < closePos
            {
                out.push_str(&elem[gt + 1..closePos]);
            }
            changed = true;
        } else {
            out.push_str(&xml[cursor..absEnd]);
        }
        cursor = absEnd;
    }
    out.push_str(&xml[cursor..]);
    (out, changed)
}

fn containsMatchingTag(xml: &str, localTag: &str, targetRevId: Option<u64>) -> bool {
    let openPat = format!("<w:{localTag}");
    let mut cursor = 0usize;
    while let Some(rel) = xml[cursor..].find(&openPat) {
        let absStart = cursor + rel;
        let afterName = absStart + openPat.len();
        if xml
            .as_bytes()
            .get(afterName)
            .is_some_and(|b| matches!(b, b' ' | b'>' | b'/' | b'\t' | b'\r' | b'\n'))
        {
            let rest = &xml[absStart..];
            let header = rest.split('>').next().unwrap_or("");
            if tagMatchesId(header, targetRevId) {
                return true;
            }
        }
        cursor = afterName;
    }
    false
}

fn findBalancedEnd(xml: &str, startPos: usize, localTag: &str) -> Option<usize> {
    let slice = &xml[startPos..];
    let mut reader = Reader::from_str(slice);
    let mut depth = 0usize;
    let mut entered = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                if e.local_name().as_ref() == localTag {
                    depth += 1;
                    entered = true;
                }
            }
            Ok(Event::Empty(ref e)) => {
                if !entered && e.local_name().as_ref() == localTag {
                    return Some(startPos + reader.buffer_position() as usize);
                }
            }
            Ok(Event::End(ref e)) => {
                if e.local_name().as_ref() == localTag {
                    depth = depth.saturating_sub(1);
                    if entered && depth == 0 {
                        return Some(startPos + reader.buffer_position() as usize);
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

/// 在 `word/settings.xml` 中开启或关闭 `<w:trackRevisions/>`（兼容自闭合 `<w:settings/>`）。
pub fn patchSettingsTrackRevisions(
    existingSettingsXml: Option<&[u8]>,
    enabled: bool,
) -> Result<Vec<u8>, DocError> {
    let base = match existingSettingsXml {
        Some(bytes) => {
            validateSafeXml(bytes)?;
            String::from_utf8(bytes.to_vec())
                .map_err(|_| DocError::new(400, "MALFORMED", "word/settings.xml 不是有效 UTF-8"))?
        }
        None => r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#.to_owned(),
    };

    // 先移除已有 <w:trackRevisions.../>
    let (cleaned, _) = stripMatchingTag(&base, "trackRevisions", None);
    if !enabled {
        return Ok(cleaned.into_bytes());
    }

    // 处理自闭合 <w:settings .../>
    if let Some(pos) = cleaned.find("<w:settings")
        && let Some(gtRel) = cleaned[pos..].find('>')
    {
        let gtAbs = pos + gtRel;
        if gtAbs > pos && cleaned.as_bytes()[gtAbs - 1] == b'/' {
            let mut out = String::with_capacity(cleaned.len() + 48);
            out.push_str(&cleaned[..gtAbs - 1]);
            out.push_str("><w:trackRevisions/></w:settings>");
            out.push_str(&cleaned[gtAbs + 1..]);
            return Ok(out.into_bytes());
        }
    }

    if let Some(closePos) = cleaned.rfind("</w:settings>") {
        let mut out = String::with_capacity(cleaned.len() + 32);
        out.push_str(&cleaned[..closePos]);
        out.push_str("<w:trackRevisions/>");
        out.push_str(&cleaned[closePos..]);
        return Ok(out.into_bytes());
    }
    Ok(cleaned.into_bytes())
}

/// 批注线程序列化产物：始终生成 `comments.xml`；仅当存在回复、已解决状态或原文件已有扩展部件时
/// 同步写出 `commentsExtended.xml`、`commentsIds.xml`（以及已有的 `commentsExtensible.xml` 与 `people.xml`）。
pub struct SerializedCommentsParts {
    pub commentsXml: Vec<u8>,
    pub commentsExtendedXml: Option<Vec<u8>>,
    pub commentsIdsXml: Option<Vec<u8>>,
    pub commentsExtensibleXml: Option<Vec<u8>>,
    pub peopleXml: Option<Vec<u8>>,
}

pub fn serializeCommentThreads(
    threads: &[WordCommentThread],
    hadExtended: bool,
    hadIds: bool,
    hadExtensible: bool,
    hadPeople: bool,
) -> SerializedCommentsParts {
    let hasThreadedData = threads
        .iter()
        .any(|t| !t.replies.is_empty() || t.resolved);
    let needExtended = hadExtended || hasThreadedData;
    let needIds = hadIds || hasThreadedData;

    let mut commentsXml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml">"#,
    );
    let mut extEntries = Vec::new();
    let mut idEntries = Vec::new();
    let mut extensibleEntries = Vec::new();
    let mut authors = BTreeSet::new();

    let mut appendEntry = |entry: &WordCommentEntry, parentParaId: Option<&str>, done: bool| {
        let paraId = entry
            .paraId
            .clone()
            .unwrap_or_else(|| format!("{:08X}", (entry.id as u32).wrapping_mul(0x0101_0001) | 1));
        let durableId = entry
            .durableId
            .clone()
            .unwrap_or_else(|| format!("{:08X}", (entry.id as u32).wrapping_mul(0x0202_0003) | 1));
        let initials = entry
            .initials
            .clone()
            .unwrap_or_else(|| entry.author.chars().take(2).collect());
        if !entry.author.trim().is_empty() {
            authors.insert(entry.author.trim().to_owned());
        }
        commentsXml.push_str(&format!(
            r#"<w:comment w:id="{}" w:author="{}" w:date="{}" w:initials="{}">"#,
            entry.id,
            escapeXmlAttr(&entry.author),
            escapeXmlAttr(&entry.dateIso),
            escapeXmlAttr(&initials),
        ));
        let lines: Vec<&str> = entry.text.split('\n').collect();
        let lastIdx = lines.len().saturating_sub(1);
        for (lineIdx, line) in lines.into_iter().enumerate() {
            // 按 MS-DOCX 规范，commentsExtended.xml 绑定批注内最后一个段落的 w14:paraId
            let pidAttr = if lineIdx == lastIdx {
                format!(r#" w14:paraId="{}""#, escapeXmlAttr(&paraId))
            } else {
                String::new()
            };
            commentsXml.push_str(&format!(
                r#"<w:p{pidAttr}><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
                escapeXmlText(line)
            ));
        }
        commentsXml.push_str("</w:comment>");

        let doneAttr = if done { "1" } else { "0" };
        if let Some(parent) = parentParaId {
            extEntries.push(format!(
                r#"<w15:commentEx w15:paraId="{}" w15:paraIdParent="{}" w15:done="{doneAttr}"/>"#,
                escapeXmlAttr(&paraId),
                escapeXmlAttr(parent)
            ));
        } else {
            extEntries.push(format!(
                r#"<w15:commentEx w15:paraId="{}" w15:done="{doneAttr}"/>"#,
                escapeXmlAttr(&paraId)
            ));
        }
        idEntries.push(format!(
            r#"<w16cid:commentId w16cid:paraId="{}" w16cid:durableId="{}"/>"#,
            escapeXmlAttr(&paraId),
            escapeXmlAttr(&durableId)
        ));
        extensibleEntries.push(format!(
            r#"<w16cex:commentExtensible w16cex:durableId="{}" w16cex:dateUtc="{}"/>"#,
            escapeXmlAttr(&durableId),
            escapeXmlAttr(&entry.dateIso)
        ));
        paraId
    };

    for thread in threads {
        let rootParaId = appendEntry(&thread.root, None, thread.resolved);
        for reply in &thread.replies {
            appendEntry(reply, Some(&rootParaId), thread.resolved);
        }
    }
    commentsXml.push_str("</w:comments>");

    let commentsExtendedXml = if needExtended {
        let mut s = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w15:commentsEx xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml">"#,
        );
        for item in &extEntries {
            s.push_str(item);
        }
        s.push_str("</w15:commentsEx>");
        Some(s.into_bytes())
    } else {
        None
    };

    let commentsIdsXml = if needIds {
        let mut s = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w16cid:commentsIds xmlns:w16cid="http://schemas.microsoft.com/office/word/2016/wordml/cid">"#,
        );
        for item in &idEntries {
            s.push_str(item);
        }
        s.push_str("</w16cid:commentsIds>");
        Some(s.into_bytes())
    } else {
        None
    };

    let commentsExtensibleXml = if hadExtensible {
        let mut s = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w16cex:commentsExtensible xmlns:w16cex="http://schemas.microsoft.com/office/word/2018/wordml/cex">"#,
        );
        for item in &extensibleEntries {
            s.push_str(item);
        }
        s.push_str("</w16cex:commentsExtensible>");
        Some(s.into_bytes())
    } else {
        None
    };

    let peopleXml = if hadPeople {
        let mut s = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w15:people xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml">"#,
        );
        for author in &authors {
            s.push_str(&format!(
                r#"<w15:person w15:author="{}"/>"#,
                escapeXmlAttr(author)
            ));
        }
        s.push_str("</w15:people>");
        Some(s.into_bytes())
    } else {
        None
    };

    SerializedCommentsParts {
        commentsXml: commentsXml.into_bytes(),
        commentsExtendedXml,
        commentsIdsXml,
        commentsExtensibleXml,
        peopleXml,
    }
}

/// 同步注册批注线程部件到 `[Content_Types].xml` 与 `word/_rels/document.xml.rels`。
pub fn registerCommentPartsInOpc(
    parts: &SerializedCommentsParts,
    contentTypes: &mut ContentTypes,
    docRels: &mut Relationships,
) -> Result<(), DocError> {
    contentTypes.ensureOverride("/word/comments.xml", commentsContentType)?;
    docRels.ensureInternalRelationship(commentsRelType, "comments.xml");
    if parts.commentsExtendedXml.is_some() {
        contentTypes.ensureOverride("/word/commentsExtended.xml", commentsExtContentType)?;
        docRels.ensureInternalRelationship(commentsExtRelType, "commentsExtended.xml");
    }
    if parts.commentsIdsXml.is_some() {
        contentTypes.ensureOverride("/word/commentsIds.xml", commentsIdsContentType)?;
        docRels.ensureInternalRelationship(commentsIdsRelType, "commentsIds.xml");
    }
    if parts.commentsExtensibleXml.is_some() {
        contentTypes.ensureOverride("/word/commentsExtensible.xml", commentsExtensibleContentType)?;
        docRels.ensureInternalRelationship(commentsExtensibleRelType, "commentsExtensible.xml");
    }
    if parts.peopleXml.is_some() {
        contentTypes.ensureOverride("/word/people.xml", peopleContentType)?;
        docRels.ensureInternalRelationship(peopleRelType, "people.xml");
    }
    Ok(())
}
