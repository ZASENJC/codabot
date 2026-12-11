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

/// 在段落的 `inlines` 中把首次命中的 `originalText`（结合可选前后文消歧）替换为
/// `RevisionDel(originalText) + RevisionIns(replacement)`，并可选附带批注锚点。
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
    let Some(matchByteStart) = findDisambiguatedMatch(
        &plain,
        &proposal.originalText,
        proposal.contextBefore.as_deref(),
        proposal.contextAfter.as_deref(),
    ) else {
        return false;
    };
    let matchByteEnd = matchByteStart + proposal.originalText.len();

    // 若段落仅由普通 Run 组成则保留首尾原样式；否则按纯文本前缀/中段/后缀安全重组同时保留锚点
    let mut inheritedStyle = RunStyle::default();
    let mut preservedAnchors = Vec::new();
    for item in inlines.iter() {
        match item {
            WordInline::Run { style, .. } if inheritedStyle.isEmpty() => {
                inheritedStyle = style.clone();
            }
            WordInline::Anchor { .. } => preservedAnchors.push(item.clone()),
            _ => {}
        }
    }

    let prefix = &plain[..matchByteStart];
    let suffix = &plain[matchByteEnd..];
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

    let mut rebuilt = Vec::new();
    rebuilt.extend(preservedAnchors);
    if !prefix.is_empty() {
        rebuilt.push(WordInline::Run {
            text: prefix.to_owned(),
            style: inheritedStyle.clone(),
        });
    }
    if let Some(cid) = commentId {
        rebuilt.push(WordInline::Anchor {
            kind: AnchorKind::CommentRange,
            anchorId: cid,
            edge: AnchorEdge::Start,
            name: None,
        });
    }
    rebuilt.push(WordInline::RevisionDel {
        revId: delRevId,
        author: author.clone(),
        dateIso: dateIso.clone(),
        children: vec![WordInline::Run {
            text: proposal.originalText.clone(),
            style: inheritedStyle.clone(),
        }],
    });
    if !proposal.replacement.is_empty() {
        rebuilt.push(WordInline::RevisionIns {
            revId: insRevId,
            author,
            dateIso,
            children: vec![WordInline::Run {
                text: proposal.replacement.clone(),
                style: inheritedStyle.clone(),
            }],
        });
    }
    if let Some(cid) = commentId {
        rebuilt.push(WordInline::Anchor {
            kind: AnchorKind::CommentRange,
            anchorId: cid,
            edge: AnchorEdge::End,
            name: None,
        });
        rebuilt.push(WordInline::Anchor {
            kind: AnchorKind::CommentRef,
            anchorId: cid,
            edge: AnchorEdge::Point,
            name: None,
        });
    }
    if !suffix.is_empty() {
        rebuilt.push(WordInline::Run {
            text: suffix.to_owned(),
            style: inheritedStyle,
        });
    }

    *inlines = rebuilt;
    true
}

/// 修订模式开启时，把段落从 `oldInlines` 到 `newInlines` 的文本差异包装成原生 `w:del` / `w:ins`。
pub fn diffParagraphInlinesToRevisions(
    oldInlines: &[WordInline],
    newInlines: &[WordInline],
    delRevId: u64,
    insRevId: u64,
    author: &str,
    dateIso: &str,
) -> Vec<WordInline> {
    let oldText = inlinesPlainText(oldInlines, false);
    let newText = inlinesPlainText(newInlines, false);
    if oldText == newText {
        return newInlines.to_vec();
    }

    let oldChars: Vec<char> = oldText.chars().collect();
    let newChars: Vec<char> = newText.chars().collect();
    let mut prefixLen = 0usize;
    while prefixLen < oldChars.len()
        && prefixLen < newChars.len()
        && oldChars[prefixLen] == newChars[prefixLen]
    {
        prefixLen += 1;
    }
    let mut suffixLen = 0usize;
    while suffixLen + prefixLen < oldChars.len()
        && suffixLen + prefixLen < newChars.len()
        && oldChars[oldChars.len() - 1 - suffixLen] == newChars[newChars.len() - 1 - suffixLen]
    {
        suffixLen += 1;
    }

    let prefix: String = oldChars[..prefixLen].iter().collect();
    let removed: String = oldChars[prefixLen..oldChars.len() - suffixLen]
        .iter()
        .collect();
    let inserted: String = newChars[prefixLen..newChars.len() - suffixLen]
        .iter()
        .collect();
    let suffix: String = oldChars[oldChars.len() - suffixLen..].iter().collect();

    let style = newInlines
        .iter()
        .find_map(|i| match i {
            WordInline::Run { style, .. } => Some(style.clone()),
            _ => None,
        })
        .unwrap_or_default();

    let mut out = Vec::new();
    // 保留旧行内的非文本锚点
    for item in oldInlines {
        if matches!(item, WordInline::Anchor { .. }) {
            out.push(item.clone());
        }
    }
    if !prefix.is_empty() {
        out.push(WordInline::Run {
            text: prefix,
            style: style.clone(),
        });
    }
    if !removed.is_empty() {
        out.push(WordInline::RevisionDel {
            revId: delRevId,
            author: author.to_owned(),
            dateIso: dateIso.to_owned(),
            children: vec![WordInline::Run {
                text: removed,
                style: style.clone(),
            }],
        });
    }
    if !inserted.is_empty() {
        out.push(WordInline::RevisionIns {
            revId: insRevId,
            author: author.to_owned(),
            dateIso: dateIso.to_owned(),
            children: vec![WordInline::Run {
                text: inserted,
                style: style.clone(),
            }],
        });
    }
    if !suffix.is_empty() {
        out.push(WordInline::Run { text: suffix, style });
    }
    out
}

fn findDisambiguatedMatch(
    haystack: &str,
    needle: &str,
    before: Option<&str>,
    after: Option<&str>,
) -> Option<usize> {
    let mut matches = Vec::new();
    let mut offset = 0usize;
    while let Some(rel) = haystack[offset..].find(needle) {
        let pos = offset + rel;
        matches.push(pos);
        offset = pos + needle.len().max(1);
    }
    if matches.is_empty() {
        return None;
    }
    if matches.len() == 1 {
        return Some(matches[0]);
    }
    let beforeTrim = before.map(str::trim).filter(|s| !s.is_empty());
    let afterTrim = after.map(str::trim).filter(|s| !s.is_empty());
    for &pos in &matches {
        let prefixOk = beforeTrim.is_none_or(|b| haystack[..pos].ends_with(b) || haystack[..pos].contains(b));
        let suffixOk = afterTrim.is_none_or(|a| {
            let tail = &haystack[pos + needle.len()..];
            tail.starts_with(a) || tail.contains(a)
        });
        if prefixOk && suffixOk {
            return Some(pos);
        }
    }
    Some(matches[0])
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
