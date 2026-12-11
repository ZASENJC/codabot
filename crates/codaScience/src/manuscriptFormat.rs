//! 文稿多格式原生编解码、壳层保留写回、首次原件备份与 Word 原生修订追踪（Track Changes）。
//!
//! 覆盖三层文稿生命周期：
//! 1. **纯文本与标记格式**：`.md` `.markdown` `.mdx` `.txt` `.tex` `.rst` `.adoc` `.org` 原位读写；
//! 2. **原生富文本直编与壳层保留**：`.docx` `.docm` `.odt` `.rtf` `.html` `.htm` `.xhtml` `.doc`，
//!    读入后进入统一 TipTap 3 编辑器并支持 AI 改稿内联 diff；覆写前首次自动在
//!    `.coda/science/backups/` 保留原件备份，`.docx`/`.odt`/`.html` 保留原样式/页眉/页脚/媒体壳层；
//! 3. **Word 原生修订追踪（Track Changes）**：支持将待审 AI 修改建议直接以 `<w:del>`/`<w:ins>` +
//!    `word/comments.xml` 写回 `.docx`，或从任意文稿导出「Word 修订版（.docx）」。

use crate::{
    error::{ScienceError, ScienceResult},
    sources::decodeXmlEntityRef,
    workspace::{
        ensureWorkspaceDirs, isDirectTextManuscriptExtension, sha256Hex, splitFrontmatter,
        validateRelativeSegments, writeWorkspaceBytes,
    },
};
use coda_core::storage::WriteMode;
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use quick_xml::{Reader, XmlVersion, events::Event};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    fmt::Write as _,
    io::{Read as _, Write as _},
    path::Path,
    sync::LazyLock,
};

pub const maxManuscriptBinaryBytes: usize = 40 * 1024 * 1024;
const maxZipEntries: usize = 2000;
const maxZipEntryBytes: usize = 32 * 1024 * 1024;
const maxZipTotalBytes: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ManuscriptEditMode {
    Text,
    NativeRich,
    Ole2Upgrade,
    ReadOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocVariant {
    HtmlWord,
    Rtf,
    DocxZip,
    Ole2Binary,
}

#[derive(Debug, Clone)]
pub struct TrackChangeItem {
    pub originalText: String,
    pub replacement: String,
    pub rationale: String,
    pub author: String,
    pub dateIso: String,
    pub contextBefore: Option<String>,
    pub contextAfter: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TrackChangeApplyReport {
    pub bytes: Vec<u8>,
    pub appliedCount: usize,
    pub appliedIndices: Vec<usize>,
    pub backupPath: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ExportedDocument {
    pub filename: String,
    pub mimeType: &'static str,
    pub bytes: Vec<u8>,
    pub appliedTrackChanges: usize,
}

#[derive(Debug, Clone)]
pub struct ZipEntryData {
    pub name: String,
    pub data: Vec<u8>,
    pub storeUncompressed: bool,
}

// ---------------------------------------------------------------------------
// 编码检测、`.doc` 变体嗅探与原件自动备份
// ---------------------------------------------------------------------------

pub fn decodeTextWithGbFallback(bytes: &[u8]) -> ScienceResult<String> {
    if bytes.len() > maxManuscriptBinaryBytes {
        return Err(ScienceError::bad("文稿文件大小不能超过 40 MB"));
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let (decoded, _, hadErr) = encoding_rs::UTF_16LE.decode(&bytes[2..]);
        if !hadErr && !decoded.contains('\0') {
            return Ok(decoded.into_owned());
        }
        return Err(ScienceError::bad("UTF-16LE 文本编码无效"));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (decoded, _, hadErr) = encoding_rs::UTF_16BE.decode(&bytes[2..]);
        if !hadErr && !decoded.contains('\0') {
            return Ok(decoded.into_owned());
        }
        return Err(ScienceError::bad("UTF-16BE 文本编码无效"));
    }
    let cleanBytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(cleanBytes)
        && !s.contains('\0')
    {
        return Ok(s.to_owned());
    }
    if !cleanBytes.contains(&0) {
        let (decoded, _, hadErr) = encoding_rs::GB18030.decode(cleanBytes);
        if !hadErr {
            return Ok(decoded.into_owned());
        }
    }
    Err(ScienceError::bad(
        "文件不是受支持的 UTF-8 / UTF-16 / GB18030 文本",
    ))
}

fn stripLeadingBomAndWs(bytes: &[u8]) -> &[u8] {
    let rest = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let idx = rest
        .iter()
        .position(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        .unwrap_or(rest.len());
    &rest[idx..]
}

fn looksLikeHtmlOrXmlDoc(bytes: &[u8]) -> bool {
    let head = stripLeadingBomAndWs(bytes);
    let probeLen = head.len().min(512);
    let prefix = String::from_utf8_lossy(&head[..probeLen]).to_ascii_lowercase();
    prefix.starts_with("<html")
        || prefix.starts_with("<!doctype")
        || prefix.starts_with("<?xml")
        || prefix.starts_with("<w:worddocument")
        || prefix.starts_with("<o:")
        || prefix.contains("xmlns:w=\"urn:schemas-microsoft-com:office:word\"")
}

pub fn detectDocVariant(bytes: &[u8]) -> DocVariant {
    if bytes.starts_with(b"PK\x03\x04") {
        return DocVariant::DocxZip;
    }
    let trimmedHead = stripLeadingBomAndWs(bytes);
    if trimmedHead.starts_with(b"{\\rtf") {
        return DocVariant::Rtf;
    }
    if looksLikeHtmlOrXmlDoc(bytes) {
        return DocVariant::HtmlWord;
    }
    DocVariant::Ole2Binary
}

pub fn backupRelPathFor(relPath: &str) -> String {
    let normalized = validateRelativeSegments(relPath.trim())
        .map(|parts| parts.join("/"))
        .unwrap_or_else(|_| relPath.trim().to_owned());
    let hash = sha256Hex(normalized.as_bytes());
    let leaf = Path::new(&normalized)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("doc");
    let safeLeaf: String = leaf
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    format!(".coda/science/backups/{}-{}.orig", &hash[..16], safeLeaf)
}

pub fn hasOriginalBackup(workspace: &Path, relPath: &str) -> bool {
    let rel = backupRelPathFor(relPath);
    workspace.join(rel).is_file()
}

/// 首次覆写前自动原子保存原件备份；若备份已存在则保留最初原件并返回 `None`。
pub fn ensureOriginalBackup(
    workspace: &Path,
    clientId: Option<&str>,
    relPath: &str,
    originalBytes: &[u8],
) -> ScienceResult<Option<String>> {
    if originalBytes.is_empty() {
        return Ok(None);
    }
    let rel = backupRelPathFor(relPath);
    if workspace.join(&rel).exists() {
        return Ok(None);
    }
    ensureWorkspaceDirs(workspace, clientId, &[".coda/science/backups"])?;
    match writeWorkspaceBytes(
        workspace,
        clientId,
        &rel,
        originalBytes,
        WriteMode::Exclusive,
        None,
    ) {
        Ok(()) => Ok(Some(rel)),
        Err(err) if err.code == "CONFLICT" || err.code == "EEXIST" => Ok(None),
        Err(err) => Err(err),
    }
}

fn pushUniqueBlocker(blockers: &mut Vec<&'static str>, label: &'static str) {
    if !blockers.contains(&label) {
        blockers.push(label);
    }
}

fn inspectDocxRoundtripBlockers(bytes: &[u8]) -> ScienceResult<Vec<&'static str>> {
    let entries = readZipEntries(bytes)?;
    let docEntry = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("word/document.xml"))
        .ok_or_else(|| ScienceError::bad("DOCX 中缺少正文 word/document.xml"))?;
    let xmlStr = std::str::from_utf8(&docEntry.data)
        .map_err(|_| ScienceError::bad("word/document.xml 不是有效 UTF-8"))?;

    let mut reader = Reader::from_str(xmlStr);
    reader.config_mut().trim_text(false);
    let mut blockers = Vec::new();
    let mut inPpr = false;
    let mut tableDepth = 0usize;
    let mut inCell = false;
    let mut cellParaCount = 0usize;
    let mut inText = false;

    fn checkDocxTag(
        blockers: &mut Vec<&'static str>,
        inPpr: &mut bool,
        tableDepth: &mut usize,
        inCell: &mut bool,
        cellParaCount: &mut usize,
        local: &str,
        isStart: bool,
    ) {
        match local {
            "tbl" if isStart => {
                *tableDepth += 1;
                if *tableDepth > 1 {
                    pushUniqueBlocker(blockers, "合并单元格或嵌套表格");
                }
            }
            "tc" if isStart && *tableDepth == 1 => {
                *inCell = true;
                *cellParaCount = 0;
            }
            "p" if *inCell && *tableDepth == 1 => {
                *cellParaCount += 1;
                if *cellParaCount > 1 {
                    pushUniqueBlocker(blockers, "包含竖线符号或多段落的复杂表格");
                }
            }
            "br" | "cr" if *inCell && *tableDepth == 1 => {
                pushUniqueBlocker(blockers, "包含竖线符号或多段落的复杂表格");
            }
            "pPr" if isStart => {
                *inPpr = true;
            }
            "sectPr" if *inPpr => {
                pushUniqueBlocker(blockers, "多节页面版式");
            }
            "drawing" | "pict" | "object" | "oleObject" | "AlternateContent" | "txbxContent"
            | "chart" | "blip" => {
                pushUniqueBlocker(blockers, "插图或嵌入式绘图对象");
            }
            "ins" | "del" | "moveFrom" | "moveTo" | "rPrChange" | "pPrChange" | "tblPrChange"
            | "sectPrChange" => {
                pushUniqueBlocker(blockers, "既有 Word 修订记录");
            }
            "commentRangeStart" | "commentRangeEnd" | "commentReference" => {
                pushUniqueBlocker(blockers, "批注锚点");
            }
            "footnoteReference" | "endnoteReference" => {
                pushUniqueBlocker(blockers, "脚注或尾注");
            }
            "oMath" | "oMathPara" => {
                pushUniqueBlocker(blockers, "原生 Word 数学公式");
            }
            "numPr" => {
                pushUniqueBlocker(blockers, "原生编号或项目符号列表");
            }
            "hyperlink" | "fldSimple" | "fldChar" | "sdt" | "ffData" => {
                pushUniqueBlocker(blockers, "超链接、域代码或内容控件");
            }
            "gridSpan" | "vMerge" => {
                pushUniqueBlocker(blockers, "合并单元格或嵌套表格");
            }
            _ => {}
        }
    }

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let localName = e.local_name();
                let local = localName.as_ref();
                checkDocxTag(
                    &mut blockers,
                    &mut inPpr,
                    &mut tableDepth,
                    &mut inCell,
                    &mut cellParaCount,
                    local,
                    true,
                );
                if local == "t" && inCell {
                    inText = true;
                }
            }
            Ok(Event::Empty(ref e)) => {
                let localName = e.local_name();
                checkDocxTag(
                    &mut blockers,
                    &mut inPpr,
                    &mut tableDepth,
                    &mut inCell,
                    &mut cellParaCount,
                    localName.as_ref(),
                    false,
                );
            }
            Ok(Event::Text(ref t)) if inText && inCell => {
                if t.xml10_content().contains('|') {
                    pushUniqueBlocker(&mut blockers, "包含竖线符号或多段落的复杂表格");
                }
            }
            Ok(Event::CData(ref t)) if inText && inCell => {
                if t.xml10_content().contains('|') {
                    pushUniqueBlocker(&mut blockers, "包含竖线符号或多段落的复杂表格");
                }
            }
            Ok(Event::GeneralRef(ref r)) if inText && inCell => {
                if decodeXmlEntityRef(r).contains('|') {
                    pushUniqueBlocker(&mut blockers, "包含竖线符号或多段落的复杂表格");
                }
            }
            Ok(Event::End(ref e)) => match e.local_name().as_ref() {
                "t" => inText = false,
                "tc" if tableDepth == 1 => {
                    inCell = false;
                    inText = false;
                }
                "tbl" => tableDepth = tableDepth.saturating_sub(1),
                "pPr" => inPpr = false,
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ScienceError::bad(format!("解析 DOCX XML 失败：{err}")));
            }
            _ => {}
        }
    }
    Ok(blockers)
}

fn inspectOdtRoundtripBlockers(bytes: &[u8]) -> ScienceResult<Vec<&'static str>> {
    let entries = readZipEntries(bytes)?;
    let contentEntry = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("content.xml"))
        .ok_or_else(|| ScienceError::bad("ODT 中缺少正文 content.xml"))?;
    let xmlStr = std::str::from_utf8(&contentEntry.data)
        .map_err(|_| ScienceError::bad("ODT content.xml 不是有效 UTF-8"))?;

    let mut reader = Reader::from_str(xmlStr);
    reader.config_mut().trim_text(false);
    let mut blockers = Vec::new();
    let mut inTextBody = false;
    let mut inPara = false;
    let mut tableDepth = 0usize;
    let mut inCell = false;
    let mut cellParaCount = 0usize;
    let mut listDepth = 0usize;

    fn hasOdtStyleName(e: &quick_xml::events::BytesStart<'_>) -> bool {
        e.attributes().flatten().any(|attr| {
            attr.key.local_name().as_ref() == "style-name" && !attr.value.trim_ascii().is_empty()
        })
    }

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let localName = e.local_name();
                let local = localName.as_ref();
                if local == "text" && e.name().as_ref().starts_with("office:") {
                    inTextBody = true;
                    continue;
                }
                if !inTextBody {
                    continue;
                }
                match local {
                    "table" => {
                        tableDepth += 1;
                        if tableDepth > 1 {
                            pushUniqueBlocker(&mut blockers, "富文本样式、超链接、公式或复杂表格");
                        }
                        if hasOdtStyleName(e) {
                            pushUniqueBlocker(&mut blockers, "自定义 ODT 段落或版式样式");
                        }
                    }
                    "h" | "p" => {
                        inPara = true;
                        if hasOdtStyleName(e) {
                            pushUniqueBlocker(&mut blockers, "自定义 ODT 段落或版式样式");
                        }
                        if inCell && tableDepth == 1 {
                            cellParaCount += 1;
                            if cellParaCount > 1 {
                                pushUniqueBlocker(&mut blockers, "包含竖线符号或多段落的复杂表格");
                            }
                        }
                    }
                    "list" => {
                        listDepth += 1;
                        if listDepth > 1 {
                            pushUniqueBlocker(&mut blockers, "富文本样式、超链接、公式或复杂表格");
                        }
                        if hasOdtStyleName(e) {
                            pushUniqueBlocker(&mut blockers, "自定义 ODT 段落或版式样式");
                        }
                    }
                    "frame" | "image" | "object" | "object-ole" | "g" | "custom-shape"
                    | "rect" | "line" | "polygon" => {
                        pushUniqueBlocker(&mut blockers, "插图或图形对象");
                    }
                    "tracked-changes" | "change" | "change-start" | "change-end"
                    | "changed-region" => {
                        pushUniqueBlocker(&mut blockers, "既有修订记录");
                    }
                    "annotation" | "note" => {
                        pushUniqueBlocker(&mut blockers, "批注、脚注或尾注");
                    }
                    "math" | "a" | "section" | "covered-table-cell" => {
                        pushUniqueBlocker(&mut blockers, "富文本样式、超链接、公式或复杂表格");
                    }
                    "span" if inPara => {
                        pushUniqueBlocker(&mut blockers, "富文本样式、超链接、公式或复杂表格");
                    }
                    "list-item" | "table-row" => {
                        if hasOdtStyleName(e) {
                            pushUniqueBlocker(&mut blockers, "自定义 ODT 段落或版式样式");
                        }
                    }
                    "table-cell" => {
                        if tableDepth == 1 {
                            inCell = true;
                            cellParaCount = 0;
                        }
                        for attr in e.attributes().flatten() {
                            if matches!(
                                attr.key.local_name().as_ref(),
                                "number-columns-spanned" | "number-rows-spanned"
                            ) {
                                pushUniqueBlocker(&mut blockers, "富文本样式、超链接、公式或复杂表格");
                            }
                        }
                        if hasOdtStyleName(e) {
                            pushUniqueBlocker(&mut blockers, "自定义 ODT 段落或版式样式");
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) if inTextBody => {
                match e.local_name().as_ref() {
                    "frame" | "image" | "object" | "object-ole" | "g" | "custom-shape"
                    | "rect" | "line" | "polygon" => {
                        pushUniqueBlocker(&mut blockers, "插图或图形对象");
                    }
                    "tracked-changes" | "change" | "change-start" | "change-end"
                    | "changed-region" => {
                        pushUniqueBlocker(&mut blockers, "既有修订记录");
                    }
                    "annotation" | "note" => {
                        pushUniqueBlocker(&mut blockers, "批注、脚注或尾注");
                    }
                    "math" | "a" | "section" | "covered-table-cell" => {
                        pushUniqueBlocker(&mut blockers, "富文本样式、超链接、公式或复杂表格");
                    }
                    "span" if inPara => {
                        pushUniqueBlocker(&mut blockers, "富文本样式、超链接、公式或复杂表格");
                    }
                    "list-item" | "table-row" => {
                        if hasOdtStyleName(e) {
                            pushUniqueBlocker(&mut blockers, "自定义 ODT 段落或版式样式");
                        }
                    }
                    "table-cell" => {
                        if tableDepth == 1 {
                            inCell = true;
                            cellParaCount = 0;
                        }
                        for attr in e.attributes().flatten() {
                            if matches!(
                                attr.key.local_name().as_ref(),
                                "number-columns-spanned" | "number-rows-spanned"
                            ) {
                                pushUniqueBlocker(&mut blockers, "富文本样式、超链接、公式或复杂表格");
                            }
                        }
                        if hasOdtStyleName(e) {
                            pushUniqueBlocker(&mut blockers, "自定义 ODT 段落或版式样式");
                        }
                    }
                    "h" | "p" if inCell && tableDepth == 1 => {
                        if hasOdtStyleName(e) {
                            pushUniqueBlocker(&mut blockers, "自定义 ODT 段落或版式样式");
                        }
                        cellParaCount += 1;
                        if cellParaCount > 1 {
                            pushUniqueBlocker(&mut blockers, "包含竖线符号或多段落的复杂表格");
                        }
                    }
                    "h" | "p" | "list" | "table" => {
                        if hasOdtStyleName(e) {
                            pushUniqueBlocker(&mut blockers, "自定义 ODT 段落或版式样式");
                        }
                    }
                    "line-break" if inCell && tableDepth == 1 => {
                        pushUniqueBlocker(&mut blockers, "包含竖线符号或多段落的复杂表格");
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(ref t)) if inPara && inCell => {
                if t.xml10_content().contains('|') {
                    pushUniqueBlocker(&mut blockers, "包含竖线符号或多段落的复杂表格");
                }
            }
            Ok(Event::CData(ref t)) if inPara && inCell => {
                if t.xml10_content().contains('|') {
                    pushUniqueBlocker(&mut blockers, "包含竖线符号或多段落的复杂表格");
                }
            }
            Ok(Event::GeneralRef(ref r)) if inPara && inCell => {
                if decodeXmlEntityRef(r).contains('|') {
                    pushUniqueBlocker(&mut blockers, "包含竖线符号或多段落的复杂表格");
                }
            }
            Ok(Event::End(ref e)) => {
                let localName = e.local_name();
                let local = localName.as_ref();
                if local == "text" && e.name().as_ref().starts_with("office:") {
                    inTextBody = false;
                } else if local == "table-cell" && tableDepth == 1 {
                    inCell = false;
                } else if local == "table" {
                    tableDepth = tableDepth.saturating_sub(1);
                } else if local == "list" {
                    listDepth = listDepth.saturating_sub(1);
                } else if matches!(local, "h" | "p") {
                    inPara = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ScienceError::bad(format!("解析 ODT XML 失败：{err}")));
            }
            _ => {}
        }
    }
    Ok(blockers)
}

fn inspectHtmlRoundtripBlockers(bytes: &[u8]) -> ScienceResult<Vec<&'static str>> {
    let text = decodeTextWithGbFallback(bytes)?;
    static bodyOpenRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<body\b[^>]*>").expect("valid regex"));
    static bodyCloseRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)</body>").expect("valid regex"));
    static mediaRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)<(?:img|svg|canvas|picture|figure|video|audio|iframe|object|embed)\b")
            .expect("valid regex")
    });
    static interactiveRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)<(?:form|input|select|textarea|button|script|math)\b")
            .expect("valid regex")
    });
    static linkRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)<a\b[^>]*\bhref\s*=").expect("valid regex"));
    static spanRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(?:colspan|rowspan)\s*=").expect("valid regex"));
    static insRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)<ins\b").expect("valid regex"));
    static richTagRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)<(?:sup|sub|u|mark|small|big|font|abbr|cite|q|kbd|samp|var|dl|dt|dd|details|summary|ruby|rt|rp|caption|colgroup|col|tfoot|time|address)\b")
            .expect("valid regex")
    });
    static inlineStyleRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\bstyle\s*=").expect("valid regex"));
    static cellRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<t[dh]\b[^>]*>(.*?)</t[dh]>").expect("valid regex"));
    static pipeEntityRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(?:&#124;|&#x7c;)").expect("valid regex"));
    static cellBreakOrParaRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)<\s*(?:br|p)\b").expect("valid regex"));

    let bodySlice = if let Some(open) = bodyOpenRe.find(&text)
        && let Some(close) = bodyCloseRe.find_at(&text, open.end())
    {
        &text[open.end()..close.start()]
    } else {
        text.as_str()
    };

    let mut blockers = Vec::new();
    if mediaRe.is_match(bodySlice) {
        pushUniqueBlocker(&mut blockers, "插图或嵌入式媒体");
    }
    if interactiveRe.is_match(bodySlice) {
        pushUniqueBlocker(&mut blockers, "交互表单、脚本或公式");
    }
    if linkRe.is_match(bodySlice) {
        pushUniqueBlocker(&mut blockers, "超链接");
    }
    if richTagRe.is_match(bodySlice) || inlineStyleRe.is_match(bodySlice) {
        pushUniqueBlocker(&mut blockers, "上下标、内联样式或复杂 HTML 标签");
    }
    if spanRe.is_match(bodySlice) {
        pushUniqueBlocker(&mut blockers, "合并单元格表格");
    }
    for cap in cellRe.captures_iter(bodySlice) {
        let cellHtml = &cap[1];
        if cellHtml.contains('|')
            || pipeEntityRe.is_match(cellHtml)
            || cellBreakOrParaRe.is_match(cellHtml)
        {
            pushUniqueBlocker(&mut blockers, "包含竖线符号或多段落的复杂表格");
            break;
        }
    }
    if insRe.is_match(bodySlice) {
        pushUniqueBlocker(&mut blockers, "既有修订标记");
    }
    Ok(blockers)
}

fn inspectRtfRoundtripBlockers(bytes: &[u8]) -> ScienceResult<Vec<&'static str>> {
    if bytes.len() > maxManuscriptBinaryBytes {
        return Err(ScienceError::bad("RTF 文件大小不能超过 40 MB"));
    }
    static mediaRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\\(?:pict|object|shp)(?:[^A-Za-z]|$)").expect("valid regex"));
    static headerFooterRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\\(?:header[lrf]?|footer[lrf]?)(?:[^A-Za-z]|$)").expect("valid regex")
    });
    static fieldRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\\field(?:[^A-Za-z]|$)").expect("valid regex"));
    static noteRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\\(?:footnote|atnid)(?:[^A-Za-z]|$)").expect("valid regex"));
    static revRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\\(?:revised|deleted)(?:[^A-Za-z]|$)").expect("valid regex"));
    static tableRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\\trowd(?:[^A-Za-z]|$)").expect("valid regex"));
    static richStyleRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\\(?:ul|ulnone|super|sub|strike|highlight|listtext|pntext|qc|qr|qj|tab)(?:[^A-Za-z]|$)")
            .expect("valid regex")
    });
    static skippedDestRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\\(?:bkmkstart|atnauthor|atnref|mmath|mmathPr|shppict|nonshppict)(?:[^A-Za-z]|$)")
            .expect("valid regex")
    });

    let text = String::from_utf8_lossy(bytes);
    let mut blockers = Vec::new();
    if mediaRe.is_match(&text) {
        pushUniqueBlocker(&mut blockers, "插图或嵌入式图形对象");
    }
    if headerFooterRe.is_match(&text) {
        pushUniqueBlocker(&mut blockers, "页眉或页脚");
    }
    if fieldRe.is_match(&text) {
        pushUniqueBlocker(&mut blockers, "RTF 域代码或超链接");
    }
    if noteRe.is_match(&text) {
        pushUniqueBlocker(&mut blockers, "脚注或批注");
    }
    if revRe.is_match(&text) {
        pushUniqueBlocker(&mut blockers, "既有修订记录");
    }
    if tableRe.is_match(&text) {
        pushUniqueBlocker(&mut blockers, "原生表格版式");
    }
    if richStyleRe.is_match(&text) {
        pushUniqueBlocker(&mut blockers, "复杂 RTF 样式、列表或制表位");
    }
    if skippedDestRe.is_match(&text) {
        pushUniqueBlocker(&mut blockers, "书签、公式或嵌入式图形对象");
    }

    let (_, hadUnpairedSurrogate, hadLossyCodepage) = parseRtfToMarkdownTracked(bytes)?;
    if hadUnpairedSurrogate {
        pushUniqueBlocker(&mut blockers, "无法无损转换的 Unicode 代理字符");
    }
    if hadLossyCodepage {
        pushUniqueBlocker(&mut blockers, "非标准或混用代码页的 RTF 字符编码");
    }
    Ok(blockers)
}

/// 检测原生富文本文稿是否包含无法经 Markdown 往返无损保留的原生内容。
pub fn inspectNativeRoundtripBlockers(bytes: &[u8], ext: &str) -> ScienceResult<Vec<&'static str>> {
    if bytes.len() > maxManuscriptBinaryBytes {
        return Err(ScienceError::bad("文稿文件大小不能超过 40 MB"));
    }
    let lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if isDirectTextManuscriptExtension(&lower) {
        return Ok(Vec::new());
    }
    match lower.as_str() {
        "docx" | "docm" => inspectDocxRoundtripBlockers(bytes),
        "odt" => inspectOdtRoundtripBlockers(bytes),
        "html" | "htm" | "xhtml" => inspectHtmlRoundtripBlockers(bytes),
        "rtf" => inspectRtfRoundtripBlockers(bytes),
        "doc" => match detectDocVariant(bytes) {
            DocVariant::DocxZip => inspectDocxRoundtripBlockers(bytes),
            DocVariant::Rtf => inspectRtfRoundtripBlockers(bytes),
            DocVariant::HtmlWord => inspectHtmlRoundtripBlockers(bytes),
            DocVariant::Ole2Binary => Ok(vec!["旧版二进制 .doc 格式"]),
        },
        _ => Ok(vec!["非原生可直编格式"]),
    }
}

// ---------------------------------------------------------------------------
// 基于 Central Directory 的安全 ZIP 读写器
// ---------------------------------------------------------------------------

fn readLe16(data: &[u8], offset: usize) -> Option<u16> {
    let s = data.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn readLe32(data: &[u8], offset: usize) -> Option<u32> {
    let s = data.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

pub fn readZipEntries(bytes: &[u8]) -> ScienceResult<Vec<ZipEntryData>> {
    let last = bytes
        .len()
        .checked_sub(22)
        .ok_or_else(|| ScienceError::bad("文档归档过小或已损坏"))?;
    let searchStart = bytes.len().saturating_sub(65_557);
    let eocdPos = (searchStart..=last)
        .rev()
        .find(|&pos| {
            if readLe32(bytes, pos) != Some(0x0605_4b50) {
                return false;
            }
            readLe16(bytes, pos + 20)
                .is_some_and(|commentLen| pos + 22 + usize::from(commentLen) <= bytes.len())
        })
        .ok_or_else(|| ScienceError::bad("未找到有效的 ZIP 归档目录"))?;

    let count16 = readLe16(bytes, eocdPos + 10).unwrap_or(0);
    let cdSize = readLe32(bytes, eocdPos + 12).unwrap_or(0) as usize;
    let cdOffset = readLe32(bytes, eocdPos + 16).unwrap_or(0) as usize;

    if count16 == u16::MAX || usize::from(count16) > maxZipEntries {
        return Err(ScienceError::bad("文档归档条目数超出安全限制"));
    }
    if cdOffset.saturating_add(cdSize) > eocdPos {
        return Err(ScienceError::bad("文档归档目录偏移越界"));
    }

    let mut entries = Vec::with_capacity(usize::from(count16));
    let mut totalUncompressed = 0usize;
    let mut cursor = cdOffset;
    let cdEnd = cdOffset + cdSize;

    while cursor < cdEnd {
        if readLe32(bytes, cursor) != Some(0x0201_4b50) || cursor + 46 > cdEnd {
            return Err(ScienceError::bad("ZIP 中央目录结构损坏"));
        }
        let flags = readLe16(bytes, cursor + 8).unwrap_or(0);
        if flags & 0x0001 != 0 {
            return Err(ScienceError::bad("暂不支持受密码加密的 Office 文档"));
        }
        let method = readLe16(bytes, cursor + 10).unwrap_or(0);
        let compSize = readLe32(bytes, cursor + 20).unwrap_or(0) as usize;
        let uncompSize = readLe32(bytes, cursor + 24).unwrap_or(0) as usize;
        let nameLen = readLe16(bytes, cursor + 28).unwrap_or(0) as usize;
        let extraLen = readLe16(bytes, cursor + 30).unwrap_or(0) as usize;
        let commentLen = readLe16(bytes, cursor + 32).unwrap_or(0) as usize;
        let localOffset = readLe32(bytes, cursor + 42).unwrap_or(0) as usize;

        let nameStart = cursor + 46;
        let nameEnd = nameStart + nameLen;
        let nextCursor = nameEnd + extraLen + commentLen;
        if nextCursor > cdEnd {
            return Err(ScienceError::bad("ZIP 目录条目越界"));
        }
        let name = String::from_utf8_lossy(&bytes[nameStart..nameEnd]).into_owned();
        cursor = nextCursor;

        if uncompSize > maxZipEntryBytes || compSize > maxZipEntryBytes {
            return Err(ScienceError::bad("单个归档内部组件体积超出安全上限"));
        }

        if readLe32(bytes, localOffset) != Some(0x0403_4b50) || localOffset + 30 > bytes.len() {
            return Err(ScienceError::bad("ZIP 本地文件头损坏"));
        }
        let lfhNameLen = readLe16(bytes, localOffset + 26).unwrap_or(0) as usize;
        let lfhExtraLen = readLe16(bytes, localOffset + 28).unwrap_or(0) as usize;
        let dataStart = localOffset + 30 + lfhNameLen + lfhExtraLen;
        let dataEnd = dataStart
            .checked_add(compSize)
            .ok_or_else(|| ScienceError::bad("ZIP 数据长度溢出"))?;
        if dataEnd > bytes.len() {
            return Err(ScienceError::bad("ZIP 压缩数据越界"));
        }

        let compressed = &bytes[dataStart..dataEnd];
        let decompressed = match method {
            0 => compressed.to_vec(),
            8 => {
                let mut decoder = DeflateDecoder::new(compressed).take((maxZipEntryBytes as u64) + 1);
                let mut buf = Vec::with_capacity(uncompSize.min(1024 * 1024));
                decoder
                    .read_to_end(&mut buf)
                    .map_err(|_| ScienceError::bad(format!("解压归档组件失败：{name}")))?;
                if buf.len() > maxZipEntryBytes {
                    return Err(ScienceError::bad("归档组件解压后体积超出安全上限"));
                }
                buf
            }
            _ => {
                return Err(ScienceError::bad(format!(
                    "不支持的 ZIP 压缩方式 ({method})：{name}"
                )));
            }
        };

        totalUncompressed = totalUncompressed
            .checked_add(decompressed.len())
            .ok_or_else(|| ScienceError::bad("文档解压总大小溢出"))?;
        if totalUncompressed > maxZipTotalBytes {
            return Err(ScienceError::bad("文档解压总大小超出 64 MiB 安全限制"));
        }

        entries.push(ZipEntryData {
            name,
            data: decompressed,
            storeUncompressed: method == 0,
        });
    }

    Ok(entries)
}

pub fn buildZipArchive(entries: &[ZipEntryData]) -> ScienceResult<Vec<u8>> {
    let mut out = Vec::new();
    let mut centralDir = Vec::new();

    for entry in entries {
        let nameBytes = entry.name.as_bytes();
        let crc = crc32fast::hash(&entry.data);
        let (method, payload) = if entry.storeUncompressed {
            (0u16, entry.data.clone())
        } else {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
            encoder
                .write_all(&entry.data)
                .map_err(|_| ScienceError::internal("压缩文稿归档失败"))?;
            let compressed = encoder
                .finish()
                .map_err(|_| ScienceError::internal("完成文稿压缩失败"))?;
            (8u16, compressed)
        };

        let localOffset = u32::try_from(out.len())
            .map_err(|_| ScienceError::bad("生成归档超出 4 GiB 限制"))?;
        let compSize = payload.len() as u32;
        let uncompSize = entry.data.len() as u32;
        let nameLen = nameBytes.len() as u16;
        let flags: u16 = 0x0800;

        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&compSize.to_le_bytes());
        out.extend_from_slice(&uncompSize.to_le_bytes());
        out.extend_from_slice(&nameLen.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(nameBytes);
        out.extend_from_slice(&payload);

        centralDir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        centralDir.extend_from_slice(&20u16.to_le_bytes());
        centralDir.extend_from_slice(&20u16.to_le_bytes());
        centralDir.extend_from_slice(&flags.to_le_bytes());
        centralDir.extend_from_slice(&method.to_le_bytes());
        centralDir.extend_from_slice(&0u16.to_le_bytes());
        centralDir.extend_from_slice(&0u16.to_le_bytes());
        centralDir.extend_from_slice(&crc.to_le_bytes());
        centralDir.extend_from_slice(&compSize.to_le_bytes());
        centralDir.extend_from_slice(&uncompSize.to_le_bytes());
        centralDir.extend_from_slice(&nameLen.to_le_bytes());
        centralDir.extend_from_slice(&0u16.to_le_bytes());
        centralDir.extend_from_slice(&0u16.to_le_bytes());
        centralDir.extend_from_slice(&0u16.to_le_bytes());
        centralDir.extend_from_slice(&0u16.to_le_bytes());
        centralDir.extend_from_slice(&0u32.to_le_bytes());
        centralDir.extend_from_slice(&localOffset.to_le_bytes());
        centralDir.extend_from_slice(nameBytes);
    }

    let cdOffset = out.len() as u32;
    let cdSize = centralDir.len() as u32;
    let entryCount = entries.len() as u16;
    out.extend_from_slice(&centralDir);

    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&entryCount.to_le_bytes());
    out.extend_from_slice(&entryCount.to_le_bytes());
    out.extend_from_slice(&cdSize.to_le_bytes());
    out.extend_from_slice(&cdOffset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

// ---------------------------------------------------------------------------
// 高保真结构化解析：DOCX / ODT / RTF / HTML / TSV -> 规范 Markdown
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct RunStyle {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
}

#[derive(Debug, Clone)]
struct StyledChunk {
    style: RunStyle,
    text: String,
}

fn pushStyledMarkdown(out: &mut String, style: &RunStyle, rawText: &str) {
    if rawText.is_empty() {
        return;
    }
    let trimmed = rawText.trim();
    if trimmed.is_empty() {
        out.push_str(rawText);
        return;
    }
    let leadingWs: String = rawText.chars().take_while(|c| c.is_whitespace()).collect();
    let trailingWs: String = rawText
        .chars()
        .rev()
        .take_while(|c| c.is_whitespace())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();

    out.push_str(&leadingWs);
    if trimmed.starts_with("[@") && trimmed.ends_with(']') {
        out.push_str(trimmed);
    } else if style.code {
        out.push('`');
        out.push_str(trimmed);
        out.push('`');
    } else if style.strike {
        out.push_str("~~");
        out.push_str(trimmed);
        out.push_str("~~");
    } else if style.bold && style.italic {
        out.push_str("***");
        out.push_str(trimmed);
        out.push_str("***");
    } else if style.bold {
        out.push_str("**");
        out.push_str(trimmed);
        out.push_str("**");
    } else if style.italic {
        out.push('*');
        out.push_str(trimmed);
        out.push('*');
    } else {
        out.push_str(trimmed);
    }
    out.push_str(&trailingWs);
}

fn chunksToMarkdown(chunks: Vec<StyledChunk>) -> String {
    let mut merged: Vec<StyledChunk> = Vec::new();
    for ch in chunks {
        if ch.text.is_empty() {
            continue;
        }
        if let Some(last) = merged.last_mut()
            && last.style == ch.style
        {
            last.text.push_str(&ch.text);
        } else {
            merged.push(ch);
        }
    }
    let mut out = String::new();
    for ch in merged {
        pushStyledMarkdown(&mut out, &ch.style, &ch.text);
    }
    out.trim().to_owned()
}

fn chunksToPlainText(chunks: &[StyledChunk]) -> String {
    let mut out = String::new();
    for ch in chunks {
        out.push_str(&ch.text);
    }
    out.trim().to_owned()
}

fn attrVal(e: &quick_xml::events::BytesStart<'_>, target: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.local_name().as_ref() == target
            && let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0)
        {
            return Some(v.into_owned());
        }
    }
    None
}

fn headingLevelFromDocxStyle(style: &str) -> Option<u8> {
    let low = style.trim().to_ascii_lowercase();
    if low == "title" {
        return Some(1);
    }
    if low == "subtitle" {
        return Some(2);
    }
    for n in 1..=6u8 {
        if low == format!("heading{n}") || low == format!("heading {n}") || low == format!("h{n}") {
            return Some(n.min(4));
        }
    }
    if style.contains("标题") {
        for n in 1..=4u8 {
            if style.contains(&n.to_string()) {
                return Some(n);
            }
        }
    }
    None
}

fn isQuoteDocxStyle(style: &str) -> bool {
    let low = style.trim().to_ascii_lowercase();
    low.contains("quote") || style.contains("引用") || style.contains("引文块")
}

pub fn parseDocxToMarkdown(bytes: &[u8]) -> ScienceResult<String> {
    let entries = readZipEntries(bytes)?;
    let docEntry = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("word/document.xml"))
        .ok_or_else(|| ScienceError::bad("DOCX 中缺少正文 word/document.xml"))?;
    let xmlStr = std::str::from_utf8(&docEntry.data)
        .map_err(|_| ScienceError::bad("word/document.xml 不是有效 UTF-8"))?;

    let mut reader = Reader::from_str(xmlStr);
    reader.config_mut().trim_text(false);

    let mut blocks = Vec::new();
    let mut tableDepth = 0usize;
    let mut currentTable: Vec<Vec<String>> = Vec::new();
    let mut currentRow: Vec<String> = Vec::new();
    let mut inCell = false;
    let mut cellParas: Vec<String> = Vec::new();

    let mut inPara = false;
    let mut paraStyle = String::new();
    let mut paraIsList = false;
    let mut paraIsQuote = false;
    let mut paraChunks: Vec<StyledChunk> = Vec::new();

    let mut inRun = false;
    let mut delDepth = 0usize;
    let mut inRpr = false;
    let mut inText = false;
    let mut runStyle = RunStyle {
        bold: false,
        italic: false,
        strike: false,
        code: false,
    };
    let mut runText = String::new();

    let flushRun = |inRun: &mut bool,
                    runText: &mut String,
                    runStyle: &mut RunStyle,
                    paraChunks: &mut Vec<StyledChunk>| {
        if *inRun && !runText.is_empty() {
            paraChunks.push(StyledChunk {
                style: runStyle.clone(),
                text: std::mem::take(runText),
            });
        }
        *inRun = false;
        runText.clear();
        *runStyle = RunStyle {
            bold: false,
            italic: false,
            strike: false,
            code: false,
        };
    };

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let name = e.local_name();
                match name.as_ref() {
                    "tbl" => {
                        tableDepth += 1;
                        if tableDepth == 1 {
                            currentTable.clear();
                        }
                    }
                    "tr" if tableDepth == 1 => {
                        currentRow.clear();
                    }
                    "tc" if tableDepth == 1 => {
                        inCell = true;
                        cellParas.clear();
                    }
                    "p" => {
                        inPara = true;
                        paraStyle.clear();
                        paraIsList = false;
                        paraIsQuote = false;
                        paraChunks.clear();
                    }
                    "pStyle" if inPara => {
                        if let Some(v) = attrVal(e, "val") {
                            paraStyle = v;
                        }
                    }
                    "numPr" if inPara => {
                        paraIsList = true;
                    }
                    "ind" | "pBdr" if inPara && !inRun => {
                        if name.as_ref() == "pBdr" {
                            paraIsQuote = true;
                        }
                    }
                    "del" => {
                        delDepth += 1;
                    }
                    "r" if inPara && delDepth == 0 => {
                        inRun = true;
                        runText.clear();
                        runStyle = RunStyle {
                            bold: false,
                            italic: false,
                            strike: false,
                            code: false,
                        };
                    }
                    "rPr" if inRun => {
                        inRpr = true;
                    }
                    "b" if inRpr => {
                        let off = attrVal(e, "val").is_some_and(|v| matches!(v.as_str(), "0" | "false"));
                        runStyle.bold = !off;
                    }
                    "i" if inRpr => {
                        let off = attrVal(e, "val").is_some_and(|v| matches!(v.as_str(), "0" | "false"));
                        runStyle.italic = !off;
                    }
                    "strike" | "dstrike" if inRpr => {
                        let off = attrVal(e, "val").is_some_and(|v| matches!(v.as_str(), "0" | "false"));
                        runStyle.strike = !off;
                    }
                    "rFonts" if inRpr => {
                        if let Some(font) = attrVal(e, "ascii")
                            && matches!(
                                font.to_ascii_lowercase().as_str(),
                                "consolas" | "courier new" | "menlo" | "monaco" | "jetbrains mono"
                            )
                        {
                            runStyle.code = true;
                        }
                    }
                    "shd" if inRpr => {
                        if attrVal(e, "fill").is_some_and(|f| f.eq_ignore_ascii_case("F3F4F6")) {
                            runStyle.code = true;
                        }
                    }
                    "t" if inRun && delDepth == 0 => {
                        inText = true;
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let name = e.local_name();
                match name.as_ref() {
                    "pStyle" if inPara => {
                        if let Some(v) = attrVal(e, "val") {
                            paraStyle = v;
                        }
                    }
                    "numPr" if inPara => {
                        paraIsList = true;
                    }
                    "b" if inRpr => {
                        let off = attrVal(e, "val").is_some_and(|v| matches!(v.as_str(), "0" | "false"));
                        runStyle.bold = !off;
                    }
                    "i" if inRpr => {
                        let off = attrVal(e, "val").is_some_and(|v| matches!(v.as_str(), "0" | "false"));
                        runStyle.italic = !off;
                    }
                    "strike" | "dstrike" if inRpr => {
                        let off = attrVal(e, "val").is_some_and(|v| matches!(v.as_str(), "0" | "false"));
                        runStyle.strike = !off;
                    }
                    "rFonts" if inRpr => {
                        if let Some(font) = attrVal(e, "ascii")
                            && matches!(
                                font.to_ascii_lowercase().as_str(),
                                "consolas" | "courier new" | "menlo" | "monaco" | "jetbrains mono"
                            )
                        {
                            runStyle.code = true;
                        }
                    }
                    "shd" if inRpr => {
                        if attrVal(e, "fill").is_some_and(|f| f.eq_ignore_ascii_case("F3F4F6")) {
                            runStyle.code = true;
                        }
                    }
                    "br" | "cr" if inPara && delDepth == 0 => {
                        runText.push('\n');
                    }
                    "tab" if inPara && delDepth == 0 => {
                        runText.push(' ');
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(ref t)) if inText && delDepth == 0 => {
                runText.push_str(&t.xml10_content());
            }
            Ok(Event::CData(ref t)) if inText && delDepth == 0 => {
                runText.push_str(&t.xml10_content());
            }
            Ok(Event::GeneralRef(ref r)) if inText && delDepth == 0 => {
                runText.push_str(&decodeXmlEntityRef(r));
            }
            Ok(Event::End(ref e)) => {
                let name = e.local_name();
                match name.as_ref() {
                    "t" => {
                        inText = false;
                    }
                    "rPr" => {
                        inRpr = false;
                    }
                    "r" if inRun => {
                        flushRun(&mut inRun, &mut runText, &mut runStyle, &mut paraChunks);
                    }
                    "del" if delDepth > 0 => {
                        delDepth -= 1;
                    }
                    "p" if inPara => {
                        flushRun(&mut inRun, &mut runText, &mut runStyle, &mut paraChunks);
                        inPara = false;
                        let rendered = chunksToMarkdown(std::mem::take(&mut paraChunks));
                        if inCell {
                            if !rendered.is_empty() {
                                cellParas.push(rendered.replace(['\n', '|'], " "));
                            }
                        } else if !rendered.is_empty() {
                            if let Some(lvl) = headingLevelFromDocxStyle(&paraStyle) {
                                blocks.push(format!("{} {}", "#".repeat(usize::from(lvl)), chunksToPlainText(&[StyledChunk {
                                    style: RunStyle { bold: false, italic: false, strike: false, code: false },
                                    text: rendered.trim_matches('*').to_owned(),
                                }])));
                            } else if paraIsQuote || isQuoteDocxStyle(&paraStyle) {
                                let lines: Vec<String> = rendered
                                    .lines()
                                    .map(|l| format!("> {}", l.trim()))
                                    .collect();
                                blocks.push(lines.join("\n"));
                            } else if paraIsList || rendered.starts_with("• ") || rendered.starts_with("•  ") {
                                let cleaned = rendered
                                    .trim_start_matches('•')
                                    .trim_start()
                                    .to_owned();
                                blocks.push(format!("- {cleaned}"));
                            } else {
                                blocks.push(rendered);
                            }
                        }
                    }
                    "tc" if inCell && tableDepth == 1 => {
                        inCell = false;
                        currentRow.push(cellParas.join(" "));
                        cellParas.clear();
                    }
                    "tr" if tableDepth == 1 => {
                        if !currentRow.is_empty() {
                            currentTable.push(std::mem::take(&mut currentRow));
                        }
                    }
                    "tbl" if tableDepth > 0 => {
                        tableDepth -= 1;
                        if tableDepth == 0 && !currentTable.is_empty() {
                            blocks.push(formatTableRows(&currentTable));
                            currentTable.clear();
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ScienceError::bad(format!("解析 DOCX XML 失败：{err}")));
            }
            _ => {}
        }
    }

    Ok(normalizeExtractedMarkdown(&blocks.join("\n\n")))
}

fn formatTableRows(rows: &[Vec<String>]) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let mut out = String::new();
    let header = &rows[0];
    out.push('|');
    for c in 0..cols {
        let cell = header.get(c).map(String::as_str).unwrap_or("");
        let _ = write!(out, " {cell} |");
    }
    out.push('\n');
    out.push('|');
    for _ in 0..cols {
        out.push_str(" --- |");
    }
    out.push('\n');
    for row in rows.iter().skip(1) {
        out.push('|');
        for c in 0..cols {
            let cell = row.get(c).map(String::as_str).unwrap_or("");
            let _ = write!(out, " {cell} |");
        }
        out.push('\n');
    }
    out.trim_end().to_owned()
}

pub fn parseOdtToMarkdown(bytes: &[u8]) -> ScienceResult<String> {
    let entries = readZipEntries(bytes)?;
    let contentEntry = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("content.xml"))
        .ok_or_else(|| ScienceError::bad("ODT 中缺少正文 content.xml"))?;
    let xmlStr = std::str::from_utf8(&contentEntry.data)
        .map_err(|_| ScienceError::bad("ODT content.xml 不是有效 UTF-8"))?;

    let mut reader = Reader::from_str(xmlStr);
    reader.config_mut().trim_text(false);

    let mut blocks = Vec::new();
    let mut inTextBody = false;
    let mut inPara = false;
    let mut headingLevel: Option<u8> = None;
    let mut listDepth = 0usize;
    let mut tableDepth = 0usize;
    let mut currentTable: Vec<Vec<String>> = Vec::new();
    let mut currentRow: Vec<String> = Vec::new();
    let mut inCell = false;
    let mut cellText = String::new();
    let mut paraText = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    "text" if e.name().as_ref().starts_with("office:") => {
                        inTextBody = true;
                    }
                    "table" if inTextBody => {
                        tableDepth += 1;
                        if tableDepth == 1 {
                            currentTable.clear();
                        }
                    }
                    "table-row" if tableDepth == 1 => {
                        currentRow.clear();
                    }
                    "table-cell" if tableDepth == 1 => {
                        inCell = true;
                        cellText.clear();
                    }
                    "list" if inTextBody => {
                        listDepth += 1;
                    }
                    "h" if inTextBody => {
                        inPara = true;
                        paraText.clear();
                        let lvl = attrVal(e, "outline-level")
                            .and_then(|s| s.parse::<u8>().ok())
                            .unwrap_or(1)
                            .clamp(1, 4);
                        headingLevel = Some(lvl);
                    }
                    "p" if inTextBody => {
                        inPara = true;
                        paraText.clear();
                        headingLevel = None;
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) if inPara => {
                match e.local_name().as_ref() {
                    "s" => paraText.push(' '),
                    "tab" => paraText.push(' '),
                    "line-break" => paraText.push('\n'),
                    _ => {}
                }
            }
            Ok(Event::Text(ref t)) if inPara => {
                paraText.push_str(&t.xml10_content());
            }
            Ok(Event::GeneralRef(ref r)) if inPara => {
                paraText.push_str(&decodeXmlEntityRef(r));
            }
            Ok(Event::End(ref e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    "h" | "p" if inPara => {
                        inPara = false;
                        let trimmed = paraText.trim().to_owned();
                        paraText.clear();
                        if inCell {
                            if !trimmed.is_empty() {
                                if !cellText.is_empty() {
                                    cellText.push(' ');
                                }
                                cellText.push_str(&trimmed.replace(['\n', '|'], " "));
                            }
                        } else if !trimmed.is_empty() {
                            if let Some(lvl) = headingLevel.take() {
                                blocks.push(format!("{} {trimmed}", "#".repeat(usize::from(lvl))));
                            } else if listDepth > 0 {
                                blocks.push(format!("- {trimmed}"));
                            } else {
                                blocks.push(trimmed);
                            }
                        }
                        headingLevel = None;
                    }
                    "list" if listDepth > 0 => {
                        listDepth -= 1;
                    }
                    "table-cell" if inCell && tableDepth == 1 => {
                        inCell = false;
                        currentRow.push(std::mem::take(&mut cellText));
                    }
                    "table-row" if tableDepth == 1 => {
                        if !currentRow.is_empty() {
                            currentTable.push(std::mem::take(&mut currentRow));
                        }
                    }
                    "table" if tableDepth > 0 => {
                        tableDepth -= 1;
                        if tableDepth == 0 && !currentTable.is_empty() {
                            blocks.push(formatTableRows(&currentTable));
                            currentTable.clear();
                        }
                    }
                    "text" if e.name().as_ref().starts_with("office:") => {
                        inTextBody = false;
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ScienceError::bad(format!("解析 ODT XML 失败：{err}")));
            }
            _ => {}
        }
    }

    Ok(normalizeExtractedMarkdown(&blocks.join("\n\n")))
}

fn rtfCodepageEncoding(cpg: u32) -> Option<&'static encoding_rs::Encoding> {
    match cpg {
        65001 => Some(encoding_rs::UTF_8),
        1252 => Some(encoding_rs::WINDOWS_1252),
        1250 => Some(encoding_rs::WINDOWS_1250),
        1251 => Some(encoding_rs::WINDOWS_1251),
        1253 => Some(encoding_rs::WINDOWS_1253),
        1254 => Some(encoding_rs::WINDOWS_1254),
        1255 => Some(encoding_rs::WINDOWS_1255),
        1256 => Some(encoding_rs::WINDOWS_1256),
        1257 => Some(encoding_rs::WINDOWS_1257),
        1258 => Some(encoding_rs::WINDOWS_1258),
        874 => Some(encoding_rs::WINDOWS_874),
        932 => Some(encoding_rs::SHIFT_JIS),
        936 | 54936 => Some(encoding_rs::GB18030),
        949 => Some(encoding_rs::EUC_KR),
        950 => Some(encoding_rs::BIG5),
        _ => None,
    }
}

fn rtfFcharsetToCodepage(charset: i32) -> Option<u32> {
    match charset {
        0 => Some(1252),
        1 => None,
        128 => Some(932),
        129 => Some(949),
        134 => Some(936),
        136 => Some(950),
        161 => Some(1253),
        162 => Some(1254),
        163 => Some(1258),
        177 => Some(1255),
        178 => Some(1256),
        186 => Some(1257),
        204 => Some(1251),
        222 => Some(874),
        238 => Some(1250),
        _ => Some(0),
    }
}

/// 纯 Rust 有界 RTF 解析器：支持 `\uN?` UTF-16 中文与符号、`\'hh` 字节编码、跳过元数据组、`\b`/`\i`/`\par`/`\fsN`。
pub fn parseRtfToMarkdown(bytes: &[u8]) -> ScienceResult<String> {
    Ok(parseRtfToMarkdownTracked(bytes)?.0)
}

fn parseRtfToMarkdownTracked(bytes: &[u8]) -> ScienceResult<(String, bool, bool)> {
    if bytes.len() > maxManuscriptBinaryBytes {
        return Err(ScienceError::bad("RTF 文件大小不能超过 40 MB"));
    }
    let text = String::from_utf8_lossy(bytes);
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut i = 0usize;

    #[derive(Clone)]
    struct RtfState {
        bold: bool,
        italic: bool,
        fs: u16,
        uc: usize,
        fontId: i32,
        inFontTbl: bool,
        skip: bool,
    }

    let mut stack = vec![RtfState {
        bold: false,
        italic: false,
        fs: 24,
        uc: 1,
        fontId: 0,
        inFontTbl: false,
        skip: false,
    }];
    let mut paras: Vec<String> = Vec::new();
    let mut curPara = String::new();
    let mut hexBuf: Vec<u8> = Vec::new();
    let mut pendingIgnorable = false;
    let mut paraStartBold = false;
    let mut paraStartFs = 24u16;
    let mut pendingHighSurrogate: Option<u16> = None;
    let mut hadUnpairedSurrogate = false;
    let mut declaredCpg: Option<u32> = None;
    let mut hadUnsupportedCharset = false;
    let mut hasPerFontCpg = false;
    let mut fontCpgMap: HashMap<i32, u32> = HashMap::new();
    let mut currentFontEntryId: Option<i32> = None;
    let mut hadLossyCodepage = false;

    let clearPendingSurrogate =
        |pendingHighSurrogate: &mut Option<u16>, hadUnpairedSurrogate: &mut bool| {
            if pendingHighSurrogate.take().is_some() {
                *hadUnpairedSurrogate = true;
            }
        };

    let flushHex = |hexBuf: &mut Vec<u8>,
                    curPara: &mut String,
                    skip: bool,
                    activeFontId: i32,
                    fontCpgMap: &HashMap<i32, u32>,
                    declaredCpg: Option<u32>,
                    hadUnsupportedCharset: bool,
                    hasPerFontCpg: bool,
                    hadLossyCodepage: &mut bool| {
        if hexBuf.is_empty() {
            return;
        }
        let raw = std::mem::take(hexBuf);
        if skip {
            return;
        }
        let hasNonAscii = raw.iter().any(|&b| b >= 0x80);
        let activeFontCpg = fontCpgMap.get(&activeFontId).copied();
        let effectiveCpg = activeFontCpg.or(declaredCpg);
        let hasMismatchedFontCharset = fontCpgMap
            .values()
            .any(|&cpg| declaredCpg != Some(cpg));
        if hasNonAscii && (hadUnsupportedCharset || hasPerFontCpg || hasMismatchedFontCharset) {
            *hadLossyCodepage = true;
        }
        if let Some(cpg) = effectiveCpg {
            if let Some(enc) = rtfCodepageEncoding(cpg) {
                if cpg == 1252
                    && raw
                        .iter()
                        .any(|&b| matches!(b, 0x81 | 0x8D | 0x8F | 0x90 | 0x9D))
                {
                    *hadLossyCodepage = true;
                }
                let (decoded, _, hadErrors) = enc.decode(&raw);
                if hadErrors {
                    *hadLossyCodepage = true;
                }
                curPara.push_str(&decoded);
            } else {
                if hasNonAscii {
                    *hadLossyCodepage = true;
                }
                if let Ok(s) = std::str::from_utf8(&raw) {
                    curPara.push_str(s);
                } else {
                    let (decoded, _, _) = encoding_rs::WINDOWS_1252.decode(&raw);
                    curPara.push_str(&decoded);
                }
            }
        } else if let Ok(s) = std::str::from_utf8(&raw) {
            curPara.push_str(s);
        } else {
            *hadLossyCodepage = true;
            let (decoded, _, _) = encoding_rs::GB18030.decode(&raw);
            curPara.push_str(&decoded);
        }
    };

    let flushPara = |curPara: &mut String,
                     paras: &mut Vec<String>,
                     paraStartBold: &mut bool,
                     paraStartFs: &mut u16| {
        let trimmed = curPara.trim().to_owned();
        curPara.clear();
        if !trimmed.is_empty() {
            if *paraStartFs >= 34 && *paraStartBold {
                paras.push(format!("# {trimmed}"));
            } else if *paraStartFs >= 28 && *paraStartBold {
                paras.push(format!("## {trimmed}"));
            } else {
                paras.push(trimmed);
            }
        }
        *paraStartBold = false;
        *paraStartFs = 24;
    };

    while i < len {
        let ch = chars[i];
        let activeFontId = stack.last().map(|s| s.fontId).unwrap_or(0);
        match ch {
            '{' => {
                clearPendingSurrogate(&mut pendingHighSurrogate, &mut hadUnpairedSurrogate);
                let top = stack.last().cloned().unwrap();
                flushHex(
                    &mut hexBuf,
                    &mut curPara,
                    top.skip,
                    activeFontId,
                    &fontCpgMap,
                    declaredCpg,
                    hadUnsupportedCharset,
                    hasPerFontCpg,
                    &mut hadLossyCodepage,
                );
                stack.push(top);
                pendingIgnorable = false;
                i += 1;
            }
            '}' => {
                clearPendingSurrogate(&mut pendingHighSurrogate, &mut hadUnpairedSurrogate);
                let top = stack.last().cloned().unwrap();
                flushHex(
                    &mut hexBuf,
                    &mut curPara,
                    top.skip,
                    activeFontId,
                    &fontCpgMap,
                    declaredCpg,
                    hadUnsupportedCharset,
                    hasPerFontCpg,
                    &mut hadLossyCodepage,
                );
                if top.inFontTbl {
                    currentFontEntryId = None;
                }
                if stack.len() > 1 {
                    stack.pop();
                }
                pendingIgnorable = false;
                i += 1;
            }
            '\r' | '\n' => {
                i += 1;
            }
            '\\' => {
                i += 1;
                if i >= len {
                    break;
                }
                let next = chars[i];
                let skipNow = stack.last().is_some_and(|s| s.skip);
                match next {
                    '*' => {
                        pendingIgnorable = true;
                        i += 1;
                    }
                    '\\' | '{' | '}' => {
                        clearPendingSurrogate(&mut pendingHighSurrogate, &mut hadUnpairedSurrogate);
                        flushHex(
                            &mut hexBuf,
                            &mut curPara,
                            skipNow,
                            activeFontId,
                            &fontCpgMap,
                            declaredCpg,
                            hadUnsupportedCharset,
                            hasPerFontCpg,
                            &mut hadLossyCodepage,
                        );
                        if !skipNow {
                            curPara.push(next);
                        }
                        i += 1;
                    }
                    '~' => {
                        clearPendingSurrogate(&mut pendingHighSurrogate, &mut hadUnpairedSurrogate);
                        flushHex(
                            &mut hexBuf,
                            &mut curPara,
                            skipNow,
                            activeFontId,
                            &fontCpgMap,
                            declaredCpg,
                            hadUnsupportedCharset,
                            hasPerFontCpg,
                            &mut hadLossyCodepage,
                        );
                        if !skipNow {
                            curPara.push(' ');
                        }
                        i += 1;
                    }
                    '-' | '_' => {
                        clearPendingSurrogate(&mut pendingHighSurrogate, &mut hadUnpairedSurrogate);
                        flushHex(
                            &mut hexBuf,
                            &mut curPara,
                            skipNow,
                            activeFontId,
                            &fontCpgMap,
                            declaredCpg,
                            hadUnsupportedCharset,
                            hasPerFontCpg,
                            &mut hadLossyCodepage,
                        );
                        i += 1;
                    }
                    '\'' => {
                        clearPendingSurrogate(&mut pendingHighSurrogate, &mut hadUnpairedSurrogate);
                        if i + 2 < len
                            && let Ok(byteVal) = u8::from_str_radix(
                                &chars[i + 1..i + 3].iter().collect::<String>(),
                                16,
                            )
                        {
                            if !skipNow {
                                hexBuf.push(byteVal);
                            }
                            i += 3;
                        } else {
                            i += 1;
                        }
                    }
                    c if c.is_ascii_alphabetic() => {
                        flushHex(
                            &mut hexBuf,
                            &mut curPara,
                            skipNow,
                            activeFontId,
                            &fontCpgMap,
                            declaredCpg,
                            hadUnsupportedCharset,
                            hasPerFontCpg,
                            &mut hadLossyCodepage,
                        );
                        let wordStart = i;
                        while i < len && chars[i].is_ascii_alphabetic() {
                            i += 1;
                        }
                        let word: String = chars[wordStart..i].iter().collect();
                        let mut sign = 1i32;
                        let mut param: Option<i32> = None;
                        if i < len && chars[i] == '-' {
                            sign = -1;
                            i += 1;
                        }
                        let digStart = i;
                        while i < len && chars[i].is_ascii_digit() {
                            i += 1;
                        }
                        if i > digStart
                            && let Ok(num) = chars[digStart..i].iter().collect::<String>().parse::<i32>()
                        {
                            param = Some(sign * num);
                        }
                        if i < len && chars[i] == ' ' {
                            i += 1;
                        }

                        if pendingIgnorable {
                            pendingIgnorable = false;
                            if let Some(top) = stack.last_mut() {
                                top.skip = true;
                            }
                            continue;
                        }

                        if word == "ansicpg" {
                            declaredCpg = param.and_then(|v| u32::try_from(v).ok());
                            continue;
                        }
                        if matches!(word.as_str(), "mac" | "pc" | "pca") {
                            hadUnsupportedCharset = true;
                            continue;
                        }
                        if word == "deff" && !stack.last().is_some_and(|s| s.inFontTbl) {
                            if let Some(fid) = param {
                                if let Some(rootState) = stack.first_mut() {
                                    rootState.fontId = fid;
                                }
                                if let Some(top) = stack.last_mut() {
                                    top.fontId = fid;
                                }
                            }
                            continue;
                        }
                        if word == "fonttbl" {
                            if let Some(top) = stack.last_mut() {
                                top.skip = true;
                                top.inFontTbl = true;
                            }
                            currentFontEntryId = None;
                            continue;
                        }
                        if stack.last().is_some_and(|s| s.inFontTbl) {
                            if word == "f" {
                                currentFontEntryId = param;
                                continue;
                            }
                            if word == "fcharset" {
                                if let Some(cs) = param
                                    && let Some(cpg) = rtfFcharsetToCodepage(cs)
                                    && let Some(fid) = currentFontEntryId
                                {
                                    fontCpgMap.entry(fid).or_insert(cpg);
                                }
                                continue;
                            }
                            if word == "cpg" {
                                hasPerFontCpg = true;
                                if let Some(cpg) = param.and_then(|v| u32::try_from(v).ok())
                                    && let Some(fid) = currentFontEntryId
                                {
                                    fontCpgMap.insert(fid, cpg);
                                }
                                continue;
                            }
                        } else if word == "cpg" {
                            hasPerFontCpg = true;
                            continue;
                        } else if word == "fcharset" {
                            hadUnsupportedCharset = true;
                            continue;
                        }

                        if matches!(
                            word.as_str(),
                            "colortbl" | "stylesheet" | "info" | "pict" | "object" | "fldinst" | "header" | "footer" | "headerl" | "headerr" | "headerf" | "footerl" | "footerr" | "footerf"
                        ) {
                            if let Some(top) = stack.last_mut() {
                                top.skip = true;
                            }
                            continue;
                        }

                        let stateSkip = stack.last().is_some_and(|s| s.skip);
                        if stateSkip {
                            continue;
                        }

                        if word != "u" {
                            clearPendingSurrogate(&mut pendingHighSurrogate, &mut hadUnpairedSurrogate);
                        }

                        match word.as_str() {
                            "par" => flushPara(&mut curPara, &mut paras, &mut paraStartBold, &mut paraStartFs),
                            "line" => curPara.push('\n'),
                            "tab" => curPara.push(' '),
                            "emdash" => curPara.push('—'),
                            "endash" => curPara.push('–'),
                            "bullet" => curPara.push('•'),
                            "f" => {
                                if let Some(fid) = param
                                    && let Some(top) = stack.last_mut()
                                {
                                    top.fontId = fid;
                                }
                            }
                            "b" => {
                                if let Some(top) = stack.last_mut() {
                                    top.bold = param != Some(0);
                                    if curPara.trim().is_empty() {
                                        paraStartBold = top.bold;
                                    }
                                }
                            }
                            "i" => {
                                if let Some(top) = stack.last_mut() {
                                    top.italic = param != Some(0);
                                }
                            }
                            "fs" => {
                                if let Some(fs) = param.and_then(|v| u16::try_from(v).ok())
                                    && let Some(top) = stack.last_mut()
                                {
                                    top.fs = fs;
                                    if curPara.trim().is_empty() {
                                        paraStartFs = fs;
                                    }
                                }
                            }
                            "uc" => {
                                if let Some(uc) = param.and_then(|v| usize::try_from(v).ok())
                                    && let Some(top) = stack.last_mut()
                                {
                                    top.uc = uc.min(16);
                                }
                            }
                            "u" => {
                                if let Some(val) = param {
                                    let code = if val < 0 {
                                        (val + 65536) as u16
                                    } else {
                                        val as u16
                                    };
                                    if (0xD800..=0xDBFF).contains(&code) {
                                        clearPendingSurrogate(
                                            &mut pendingHighSurrogate,
                                            &mut hadUnpairedSurrogate,
                                        );
                                        pendingHighSurrogate = Some(code);
                                    } else if (0xDC00..=0xDFFF).contains(&code) {
                                        if let Some(hi) = pendingHighSurrogate.take() {
                                            let cp = 0x10000
                                                + ((u32::from(hi) - 0xD800) << 10)
                                                + (u32::from(code) - 0xDC00);
                                            if let Some(c) = char::from_u32(cp) {
                                                curPara.push(c);
                                            }
                                        } else {
                                            hadUnpairedSurrogate = true;
                                        }
                                    } else {
                                        clearPendingSurrogate(
                                            &mut pendingHighSurrogate,
                                            &mut hadUnpairedSurrogate,
                                        );
                                        if let Some(c) = char::from_u32(u32::from(code)) {
                                            curPara.push(c);
                                        }
                                    }
                                    let mut toSkip = stack.last().map(|s| s.uc).unwrap_or(1);
                                    while toSkip > 0 && i < len {
                                        if chars[i] == '\r' || chars[i] == '\n' {
                                            i += 1;
                                            continue;
                                        }
                                        if chars[i] == '}' || chars[i] == '{' {
                                            break;
                                        }
                                        if chars[i] == '\\' {
                                            if i + 1 < len
                                                && (chars[i + 1].is_ascii_alphabetic()
                                                    || chars[i + 1] == '*')
                                            {
                                                break;
                                            }
                                            if i + 3 < len && chars[i + 1] == '\'' {
                                                i += 4;
                                            } else if i + 1 < len {
                                                i += 2;
                                            } else {
                                                i += 1;
                                            }
                                        } else {
                                            i += 1;
                                        }
                                        toSkip -= 1;
                                    }
                                }
                            }
                            _ => {
                                if word == "pard" && curPara.trim().is_empty() {
                                    paraStartBold = false;
                                    paraStartFs = 24;
                                }
                            }
                        }
                    }
                    _ => {
                        i += 1;
                    }
                }
            }
            c => {
                clearPendingSurrogate(&mut pendingHighSurrogate, &mut hadUnpairedSurrogate);
                if c == ';' && stack.last().is_some_and(|s| s.inFontTbl) {
                    currentFontEntryId = None;
                }
                let skipNow = stack.last().is_some_and(|s| s.skip);
                flushHex(
                    &mut hexBuf,
                    &mut curPara,
                    skipNow,
                    activeFontId,
                    &fontCpgMap,
                    declaredCpg,
                    hadUnsupportedCharset,
                    hasPerFontCpg,
                    &mut hadLossyCodepage,
                );
                pendingIgnorable = false;
                if !skipNow {
                    if curPara.trim().is_empty()
                        && let Some(top) = stack.last()
                    {
                        paraStartBold = top.bold;
                        paraStartFs = top.fs;
                    }
                    curPara.push(c);
                }
                i += 1;
            }
        }
    }

    clearPendingSurrogate(&mut pendingHighSurrogate, &mut hadUnpairedSurrogate);
    let skipTail = stack.last().is_some_and(|s| s.skip);
    let tailFontId = stack.last().map(|s| s.fontId).unwrap_or(0);
    flushHex(
        &mut hexBuf,
        &mut curPara,
        skipTail,
        tailFontId,
        &fontCpgMap,
        declaredCpg,
        hadUnsupportedCharset,
        hasPerFontCpg,
        &mut hadLossyCodepage,
    );
    flushPara(&mut curPara, &mut paras, &mut paraStartBold, &mut paraStartFs);
    Ok((
        normalizeExtractedMarkdown(&paras.join("\n\n")),
        hadUnpairedSurrogate,
        hadLossyCodepage,
    ))
}

fn normalizeExtractedMarkdown(raw: &str) -> String {
    let norm = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(norm.len());
    let mut blankRun = 0usize;
    for line in norm.lines() {
        let trimmedEnd = line.trim_end();
        if trimmedEnd.is_empty() {
            blankRun += 1;
            if blankRun <= 2 {
                out.push('\n');
            }
        } else {
            blankRun = 0;
            out.push_str(trimmedEnd);
            out.push('\n');
        }
    }
    let clean = out.trim().to_owned();
    if clean.is_empty() {
        String::new()
    } else {
        clean + "\n"
    }
}

fn decodeHtmlEntities(input: &str) -> String {
    static entityRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"&(#x?[0-9a-fA-F]+|[a-zA-Z]+);").expect("valid regex"));
    entityRe
        .replace_all(input, |caps: &regex::Captures<'_>| {
            let token = &caps[1];
            match token {
                "amp" => "&".to_owned(),
                "lt" => "<".to_owned(),
                "gt" => ">".to_owned(),
                "quot" => "\"".to_owned(),
                "apos" => "'".to_owned(),
                "nbsp" => " ".to_owned(),
                "mdash" => "—".to_owned(),
                "ndash" => "–".to_owned(),
                "hellip" => "…".to_owned(),
                _ if token.starts_with("#x") || token.starts_with("#X") => {
                    u32::from_str_radix(&token[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| caps[0].to_owned())
                }
                _ if token.starts_with('#') => token[1..]
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| caps[0].to_owned()),
                _ => caps[0].to_owned(),
            }
        })
        .into_owned()
}

pub fn htmlToMarkdown(html: &str) -> String {
    static commentRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").expect("valid regex"));
    static dropBlockRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)<(script|style|head|noscript|xml)\b[^>]*>.*?</(script|style|head|noscript|xml)>")
            .expect("valid regex")
    });
    static headingRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<h([1-6])\b[^>]*>(.*?)</h[1-6]>").expect("valid regex"));
    static blockquoteRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<blockquote\b[^>]*>(.*?)</blockquote>").expect("valid regex"));
    static preRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<pre\b[^>]*>(.*?)</pre>").expect("valid regex"));
    static tableRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<table\b[^>]*>(.*?)</table>").expect("valid regex"));
    static trRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<tr\b[^>]*>(.*?)</tr>").expect("valid regex"));
    static tdRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<t[hd]\b[^>]*>(.*?)</t[hd]>").expect("valid regex"));
    static boldRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<(?:strong|b)\b[^>]*>(.*?)</(?:strong|b)>").expect("valid regex"));
    static italicRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<(?:em|i)\b[^>]*>(.*?)</(?:em|i)>").expect("valid regex"));
    static strikeRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<(?:del|s|strike)\b[^>]*>(.*?)</(?:del|s|strike)>").expect("valid regex"));
    static codeRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<code\b[^>]*>(.*?)</code>").expect("valid regex"));
    static brRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").expect("valid regex"));
    static liRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<li\b[^>]*>(.*?)</li>").expect("valid regex"));
    static blockTagRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)</?(?:p|div|section|article|header|footer|ul|ol|hr|tr)\b[^>]*>")
            .expect("valid regex")
    });
    static anyTagRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<[^>]+>").expect("valid regex"));

    let mut s = commentRe.replace_all(html, "").into_owned();
    s = dropBlockRe.replace_all(&s, "").into_owned();
    s = brRe.replace_all(&s, "\n").into_owned();
    s = headingRe
        .replace_all(&s, |caps: &regex::Captures<'_>| {
            let level = caps[1].parse::<usize>().unwrap_or(1).clamp(1, 6);
            let inner = anyTagRe.replace_all(&caps[2], "");
            format!("\n\n{} {}\n\n", "#".repeat(level), inner.trim())
        })
        .into_owned();
    s = preRe
        .replace_all(&s, |caps: &regex::Captures<'_>| {
            let inner = anyTagRe.replace_all(&caps[1], "");
            format!("\n\n```\n{}\n```\n\n", inner.trim())
        })
        .into_owned();
    s = blockquoteRe
        .replace_all(&s, |caps: &regex::Captures<'_>| {
            let inner = anyTagRe.replace_all(&caps[1], "");
            let quoted = inner
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(|l| format!("> {l}"))
                .collect::<Vec<_>>()
                .join("\n");
            format!("\n\n{quoted}\n\n")
        })
        .into_owned();
    s = tableRe
        .replace_all(&s, |caps: &regex::Captures<'_>| {
            let mut rows = Vec::new();
            for rowCap in trRe.captures_iter(&caps[1]) {
                let cells: Vec<String> = tdRe
                    .captures_iter(&rowCap[1])
                    .map(|c| {
                        anyTagRe
                            .replace_all(&c[1], "")
                            .replace('|', "\\|")
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .collect();
                if !cells.is_empty() {
                    rows.push(cells);
                }
            }
            if rows.is_empty() {
                "\n".to_owned()
            } else {
                format!("\n\n{}\n\n", formatTableRows(&rows))
            }
        })
        .into_owned();
    s = liRe
        .replace_all(&s, |caps: &regex::Captures<'_>| {
            let inner = anyTagRe.replace_all(&caps[1], "");
            format!("\n- {}", inner.trim())
        })
        .into_owned();
    s = boldRe.replace_all(&s, "**$1**").into_owned();
    s = italicRe.replace_all(&s, "*$1*").into_owned();
    s = strikeRe.replace_all(&s, "~~$1~~").into_owned();
    s = codeRe.replace_all(&s, "`$1`").into_owned();
    s = blockTagRe.replace_all(&s, "\n").into_owned();
    s = anyTagRe.replace_all(&s, "").into_owned();
    s = decodeHtmlEntities(&s);
    normalizeExtractedMarkdown(&s)
}

pub fn tsvToMarkdown(text: &str) -> String {
    let rows: Vec<Vec<String>> = text
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty())
        .map(|l| l.split('\t').map(|c| c.trim().replace('|', "\\|")).collect())
        .collect();
    formatTableRows(&rows)
}

/// 解析原生可直接编辑文稿为规范 Markdown；真 OLE2 二进制 `.doc` 返回 `Ok(None)` 供隔离 worker 抽取。
pub fn extractNativeEditableBytesToMarkdown(
    bytes: &[u8],
    ext: &str,
) -> ScienceResult<Option<String>> {
    if bytes.len() > maxManuscriptBinaryBytes {
        return Err(ScienceError::bad("文稿文件大小不能超过 40 MB"));
    }
    let lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if isDirectTextManuscriptExtension(&lower) {
        let text = decodeTextWithGbFallback(bytes)?;
        return Ok(Some(text.replace("\r\n", "\n")));
    }
    match lower.as_str() {
        "docx" | "docm" => Ok(Some(parseDocxToMarkdown(bytes)?)),
        "odt" => Ok(Some(parseOdtToMarkdown(bytes)?)),
        "rtf" => Ok(Some(parseRtfToMarkdown(bytes)?)),
        "html" | "htm" | "xhtml" => {
            let text = decodeTextWithGbFallback(bytes)?;
            Ok(Some(htmlToMarkdown(&text)))
        }
        "doc" => match detectDocVariant(bytes) {
            DocVariant::DocxZip => Ok(Some(parseDocxToMarkdown(bytes)?)),
            DocVariant::Rtf => Ok(Some(parseRtfToMarkdown(bytes)?)),
            DocVariant::HtmlWord => {
                let text = decodeTextWithGbFallback(bytes)?;
                Ok(Some(htmlToMarkdown(&text)))
            }
            DocVariant::Ole2Binary => Ok(None),
        },
        _ => Err(ScienceError::bad(format!(".{lower} 不属于原生直接编辑格式"))),
    }
}

/// 供 `coda-science` 内部同步索引路径读取真 OLE2 二进制 `.doc`（限制 20 MiB，经 `coda-docs` 隔离抽取子进程执行）。
pub fn extractOle2DocFallback(bytes: &[u8]) -> ScienceResult<String> {
    if bytes.len() > 20 * 1024 * 1024 {
        return Err(ScienceError::bad("二进制 .doc 文件超出 20 MB 解析上限"));
    }
    coda_docs::extract::extractDocumentTextBlocking(
        "manuscript.doc",
        bytes.to_vec(),
        coda_docs::format::DocFormat::Doc,
    )
    .map(|s| normalizeExtractedMarkdown(&s))
    .map_err(|err| ScienceError::bad(format!("解析二进制 .doc 失败：{}", err.message)))
}

/// 异步版真 OLE2 二进制 `.doc` 抽取（支持取消，不阻塞 Tokio 工作线程）。
pub async fn extractOle2DocFallbackAsync(
    bytes: &[u8],
    cancel: Option<&tokio_util::sync::CancellationToken>,
) -> ScienceResult<String> {
    if bytes.len() > 20 * 1024 * 1024 {
        return Err(ScienceError::bad("二进制 .doc 文件超出 20 MB 解析上限"));
    }
    coda_docs::extract::extractDocumentText(
        "manuscript.doc",
        bytes.to_vec(),
        coda_docs::format::DocFormat::Doc,
        cancel,
    )
    .await
    .map(|s| normalizeExtractedMarkdown(&s))
    .map_err(ScienceError::from)
}

// ---------------------------------------------------------------------------
// Markdown 结构解析、壳层保留写回与 Word Track Changes 注入
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum InlineSpan {
    Text(String),
    Bold(String),
    Italic(String),
    Code(String),
    Strike(String),
    Cite(String),
    TrackChange(usize),
}

#[derive(Debug, Clone)]
enum BlockNode {
    Heading(u8, Vec<InlineSpan>),
    Paragraph(Vec<InlineSpan>),
    Blockquote(Vec<Vec<InlineSpan>>),
    BulletList(Vec<Vec<InlineSpan>>),
    OrderedList(Vec<Vec<InlineSpan>>),
    CodeBlock(String),
    Table(Vec<String>, Vec<Vec<String>>),
    ThematicBreak,
}

fn parseInlinesWithDelimiters(
    input: &str,
    sentinelPrefix: &str,
    sentinelSuffix: &str,
) -> Vec<InlineSpan> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut i = 0usize;
    let prefixChars: Vec<char> = sentinelPrefix.chars().collect();
    let suffixChars: Vec<char> = sentinelSuffix.chars().collect();

    let flushBuf = |buf: &mut String, out: &mut Vec<InlineSpan>| {
        if !buf.is_empty() {
            out.push(InlineSpan::Text(std::mem::take(buf)));
        }
    };

    while i < len {
        if !prefixChars.is_empty()
            && !suffixChars.is_empty()
            && i + prefixChars.len() < len
            && chars[i..].starts_with(&prefixChars)
            && let Some(endRel) = chars[i + prefixChars.len()..]
                .windows(suffixChars.len())
                .position(|w| w == suffixChars.as_slice())
        {
            let idxStr: String = chars[i + prefixChars.len()..i + prefixChars.len() + endRel]
                .iter()
                .collect();
            if !idxStr.is_empty()
                && idxStr.bytes().all(|b| b.is_ascii_digit())
                && let Ok(tcIdx) = idxStr.parse::<usize>()
            {
                flushBuf(&mut buf, &mut out);
                out.push(InlineSpan::TrackChange(tcIdx));
                i += prefixChars.len() + endRel + suffixChars.len();
                continue;
            }
        }
        if chars[i] == '['
            && i + 1 < len
            && chars[i + 1] == '@'
            && let Some(endRel) = chars[i + 2..].iter().position(|&c| c == ']')
        {
            flushBuf(&mut buf, &mut out);
            let inner: String = chars[i + 1..i + 2 + endRel].iter().collect();
            out.push(InlineSpan::Cite(inner));
            i += 3 + endRel;
            continue;
        }
        if chars[i] == '`'
            && let Some(endRel) = chars[i + 1..].iter().position(|&c| c == '`')
        {
            flushBuf(&mut buf, &mut out);
            let inner: String = chars[i + 1..i + 1 + endRel].iter().collect();
            out.push(InlineSpan::Code(inner));
            i += 2 + endRel;
            continue;
        }
        if chars[i] == '*'
            && i + 1 < len
            && chars[i + 1] == '*'
            && let Some(endRel) = chars[i + 2..].windows(2).position(|w| w == ['*', '*'])
        {
            flushBuf(&mut buf, &mut out);
            let inner: String = chars[i + 2..i + 2 + endRel].iter().collect();
            out.push(InlineSpan::Bold(inner));
            i += 4 + endRel;
            continue;
        }
        if chars[i] == '~'
            && i + 1 < len
            && chars[i + 1] == '~'
            && let Some(endRel) = chars[i + 2..].windows(2).position(|w| w == ['~', '~'])
        {
            flushBuf(&mut buf, &mut out);
            let inner: String = chars[i + 2..i + 2 + endRel].iter().collect();
            out.push(InlineSpan::Strike(inner));
            i += 4 + endRel;
            continue;
        }
        if chars[i] == '*'
            && (i + 1 >= len || chars[i + 1] != '*')
            && let Some(endRel) = chars[i + 1..].iter().position(|&c| c == '*')
        {
            let inner: String = chars[i + 1..i + 1 + endRel].iter().collect();
            if !inner.trim().is_empty() {
                flushBuf(&mut buf, &mut out);
                out.push(InlineSpan::Italic(inner));
                i += 2 + endRel;
                continue;
            }
        }
        buf.push(chars[i]);
        i += 1;
    }
    flushBuf(&mut buf, &mut out);
    out
}

fn parseInlines(input: &str) -> Vec<InlineSpan> {
    parseInlinesWithDelimiters(input, "\u{E000}TC:", "\u{E001}")
}

fn isTableSeparatorRow(line: &str) -> bool {
    let t = line.trim();
    if !t.contains('|') || !t.contains('-') {
        return false;
    }
    t.trim_matches('|')
        .split('|')
        .all(|c| !c.trim().is_empty() && c.trim().chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
}

fn parseTableCells(line: &str) -> Vec<String> {
    let mut trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix('|') {
        trimmed = rest;
    }
    if trimmed.ends_with('|') && !trimmed.ends_with("\\|") {
        trimmed = &trimmed[..trimmed.len() - 1];
    }
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = trimmed.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek() == Some(&'|') {
            chars.next();
            current.push('|');
        } else if ch == '|' {
            cells.push(current.trim().to_owned());
            current.clear();
        } else {
            current.push(ch);
        }
    }
    cells.push(current.trim().to_owned());
    cells
}

fn parseOrderedPrefix(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let dotPos = trimmed.find(". ")?;
    let prefix = &trimmed[..dotPos];
    if !prefix.is_empty() && prefix.bytes().all(|b| b.is_ascii_digit()) {
        Some(trimmed[dotPos + 2..].trim())
    } else {
        None
    }
}

fn parseMarkdownBlocks(body: &str) -> Vec<BlockNode> {
    parseMarkdownBlocksWithDelimiters(body, "\u{E000}TC:", "\u{E001}")
}

fn parseMarkdownBlocksWithDelimiters(
    body: &str,
    sentinelPrefix: &str,
    sentinelSuffix: &str,
) -> Vec<BlockNode> {
    let parseSpan = |text: &str| parseInlinesWithDelimiters(text, sentinelPrefix, sentinelSuffix);
    let lines: Vec<&str> = body.lines().collect();
    let mut blocks = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fence = if trimmed.starts_with("```") { "```" } else { "~~~" };
            i += 1;
            let mut codeLines = Vec::new();
            while i < lines.len() && !lines[i].trim().starts_with(fence) {
                codeLines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            blocks.push(BlockNode::CodeBlock(codeLines.join("\n")));
            continue;
        }

        if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            blocks.push(BlockNode::ThematicBreak);
            i += 1;
            continue;
        }

        let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
        if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes).is_some_and(|b| b.is_ascii_whitespace()) {
            let text = trimmed[hashes..].trim();
            blocks.push(BlockNode::Heading(hashes.min(4) as u8, parseSpan(text)));
            i += 1;
            continue;
        }

        if trimmed.contains('|') && i + 1 < lines.len() && isTableSeparatorRow(lines[i + 1]) {
            let headers = parseTableCells(trimmed);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() && lines[i].trim().contains('|') && !lines[i].trim().is_empty() {
                rows.push(parseTableCells(lines[i]));
                i += 1;
            }
            blocks.push(BlockNode::Table(headers, rows));
            continue;
        }

        if trimmed.starts_with('>') {
            let mut quoteParas = Vec::new();
            while i < lines.len() && lines[i].trim().starts_with('>') {
                let inner = lines[i].trim().trim_start_matches('>').trim();
                if !inner.is_empty() {
                    quoteParas.push(parseSpan(inner));
                }
                i += 1;
            }
            if !quoteParas.is_empty() {
                blocks.push(BlockNode::Blockquote(quoteParas));
            }
            continue;
        }

        if let Some(first) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            let mut items = vec![parseSpan(first.trim())];
            i += 1;
            while i < lines.len() {
                let t = lines[i].trim();
                if let Some(nextItem) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
                    items.push(parseSpan(nextItem.trim()));
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(BlockNode::BulletList(items));
            continue;
        }

        if let Some(first) = parseOrderedPrefix(trimmed) {
            let mut items = vec![parseSpan(first)];
            i += 1;
            while i < lines.len() {
                if let Some(nextItem) = parseOrderedPrefix(lines[i].trim()) {
                    items.push(parseSpan(nextItem));
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(BlockNode::OrderedList(items));
            continue;
        }

        let mut paraLines = vec![trimmed];
        i += 1;
        while i < lines.len() {
            let next = lines[i].trim();
            if next.is_empty()
                || next.starts_with('#')
                || next.starts_with('>')
                || next.starts_with("```")
                || next.starts_with("~~~")
                || next.starts_with("- ")
                || next.starts_with("* ")
                || parseOrderedPrefix(next).is_some()
                || next == "---"
                || next == "***"
            {
                break;
            }
            paraLines.push(next);
            i += 1;
        }
        blocks.push(BlockNode::Paragraph(parseSpan(&paraLines.join(" "))));
    }

    blocks
}

fn escapeXml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn formatCitationKeepPandoc(raw: &str) -> String {
    let clean = raw.trim();
    if clean.starts_with('[') && clean.ends_with(']') {
        clean.to_owned()
    } else {
        format!("[{clean}]")
    }
}

fn formatCitationReadable(raw: &str) -> String {
    let clean = raw.trim();
    if let Some(rest) = clean.strip_prefix('@') {
        format!("({rest})")
    } else {
        format!("[{clean}]")
    }
}

fn tailCharsLocal(s: &str, maxChars: usize) -> String {
    let count = s.chars().count();
    if count <= maxChars {
        return s.to_owned();
    }
    s.chars().skip(count - maxChars).collect()
}

fn headCharsLocal(s: &str, maxChars: usize) -> String {
    s.chars().take(maxChars).collect()
}

fn scoreTrackCandidate(
    body: &str,
    start: usize,
    end: usize,
    ctxBefore: Option<&str>,
    ctxAfter: Option<&str>,
) -> usize {
    let mut score = 0usize;
    if let Some(before) = ctxBefore.map(str::trim).filter(|s| !s.is_empty()) {
        let sliceBefore = tailCharsLocal(&body[..start], before.chars().count().saturating_add(16));
        if sliceBefore.ends_with(before) {
            score += 4;
        } else if sliceBefore.contains(before) {
            score += 2;
        }
    }
    if let Some(after) = ctxAfter.map(str::trim).filter(|s| !s.is_empty()) {
        let sliceAfter = headCharsLocal(&body[end..], after.chars().count().saturating_add(16));
        if sliceAfter.starts_with(after) {
            score += 4;
        } else if sliceAfter.contains(after) {
            score += 2;
        }
    }
    score
}

fn chooseTrackChangeDelimiters(body: &str) -> (String, String) {
    let mut seq = 0usize;
    loop {
        let prefix = if seq == 0 {
            "\u{E000}TC:".to_owned()
        } else {
            format!("\u{E000}TC_{seq}:")
        };
        let suffix = if seq == 0 {
            "\u{E001}".to_owned()
        } else {
            format!("_{seq}\u{E001}")
        };
        if !body.contains(&prefix) && !body.contains(&suffix) {
            return (prefix, suffix);
        }
        seq += 1;
    }
}

fn injectTrackChangeSentinels(
    body: &str,
    items: &[TrackChangeItem],
) -> (String, String, String, Vec<TrackChangeItem>) {
    let (sentinelPrefix, sentinelSuffix) = chooseTrackChangeDelimiters(body);
    if items.is_empty() {
        return (body.to_owned(), sentinelPrefix, sentinelSuffix, Vec::new());
    }
    let mut located: Vec<(usize, usize, usize)> = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        let needle = item.originalText.as_str();
        if needle.trim().is_empty()
            || needle.contains('\n')
            || needle.contains('\r')
            || item.replacement.contains('\n')
            || item.replacement.contains('\r')
        {
            continue;
        }
        let mut hits = Vec::new();
        let mut pos = 0usize;
        while let Some(rel) = body[pos..].find(needle) {
            let s = pos + rel;
            let e = s + needle.len();
            hits.push((s, e));
            let step = body[s..].chars().next().map_or(1, char::len_utf8);
            pos = s + step;
        }
        if hits.is_empty() {
            continue;
        }
        let chosen = if hits.len() == 1 {
            hits[0]
        } else {
            let mut scored: Vec<(usize, (usize, usize))> = hits
                .into_iter()
                .map(|(s, e)| {
                    (
                        scoreTrackCandidate(
                            body,
                            s,
                            e,
                            item.contextBefore.as_deref(),
                            item.contextAfter.as_deref(),
                        ),
                        (s, e),
                    )
                })
                .collect();
            scored.sort_by_key(|a| std::cmp::Reverse(a.0));
            if scored[0].0 > scored[1].0 && scored[0].0 > 0 {
                scored[0].1
            } else {
                continue;
            }
        };
        located.push((chosen.0, chosen.1, idx));
    }

    located.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut out = body.to_owned();
    let mut prevStart = usize::MAX;
    for (s, e, idx) in located {
        if e <= prevStart {
            let marker = format!("{sentinelPrefix}{idx}{sentinelSuffix}");
            out.replace_range(s..e, &marker);
            prevStart = s;
        }
    }
    (out, sentinelPrefix, sentinelSuffix, items.to_vec())
}

struct DocxRenderCtx<'a> {
    trackItems: &'a [TrackChangeItem],
    sentinelPrefix: &'a str,
    sentinelSuffix: &'a str,
    nextId: u64,
    comments: Vec<(u64, TrackChangeItem)>,
    renderedIndices: BTreeSet<usize>,
}

impl<'a> DocxRenderCtx<'a> {
    fn allocId(&mut self) -> u64 {
        let id = self.nextId;
        self.nextId += 1;
        id
    }
}

enum SentinelSegment<'a> {
    Text(&'a str),
    TrackChange(usize),
}

fn splitSentinels<'a>(
    text: &'a str,
    sentinelPrefix: &str,
    sentinelSuffix: &str,
) -> Vec<SentinelSegment<'a>> {
    if sentinelPrefix.is_empty() || sentinelSuffix.is_empty() || !text.contains(sentinelPrefix) {
        return if text.is_empty() {
            Vec::new()
        } else {
            vec![SentinelSegment::Text(text)]
        };
    }
    let mut segments = Vec::new();
    let mut cursor = 0usize;
    while cursor < text.len() {
        let Some(relStart) = text[cursor..].find(sentinelPrefix) else {
            let tail = &text[cursor..];
            if !tail.is_empty() {
                segments.push(SentinelSegment::Text(tail));
            }
            break;
        };
        let start = cursor + relStart;
        let numStart = start + sentinelPrefix.len();
        if let Some(relEnd) = text[numStart..].find(sentinelSuffix) {
            let idxStr = &text[numStart..numStart + relEnd];
            if !idxStr.is_empty()
                && idxStr.bytes().all(|b| b.is_ascii_digit())
                && let Ok(idx) = idxStr.parse::<usize>()
            {
                if start > cursor {
                    segments.push(SentinelSegment::Text(&text[cursor..start]));
                }
                segments.push(SentinelSegment::TrackChange(idx));
                cursor = numStart + relEnd + sentinelSuffix.len();
                continue;
            }
        }
        let nextCursor = numStart.min(text.len());
        segments.push(SentinelSegment::Text(&text[cursor..nextCursor]));
        cursor = nextCursor;
    }
    segments
}

fn restoreSentinelsToOriginal(
    text: &str,
    trackItems: &[TrackChangeItem],
    sentinelPrefix: &str,
    sentinelSuffix: &str,
) -> String {
    let mut out = String::with_capacity(text.len());
    for seg in splitSentinels(text, sentinelPrefix, sentinelSuffix) {
        match seg {
            SentinelSegment::Text(t) => out.push_str(t),
            SentinelSegment::TrackChange(idx) => {
                if let Some(item) = trackItems.get(idx) {
                    out.push_str(&item.originalText);
                }
            }
        }
    }
    out
}

fn plainTextOfInlines(
    spans: &[InlineSpan],
    trackItems: &[TrackChangeItem],
    sentinelPrefix: &str,
    sentinelSuffix: &str,
) -> String {
    let mut out = String::new();
    for sp in spans {
        match sp {
            InlineSpan::Text(t)
            | InlineSpan::Bold(t)
            | InlineSpan::Italic(t)
            | InlineSpan::Code(t)
            | InlineSpan::Strike(t) => {
                out.push_str(&restoreSentinelsToOriginal(
                    t,
                    trackItems,
                    sentinelPrefix,
                    sentinelSuffix,
                ));
            }
            InlineSpan::Cite(c) => {
                let clean = restoreSentinelsToOriginal(c, trackItems, sentinelPrefix, sentinelSuffix);
                out.push_str(&formatCitationKeepPandoc(&clean));
            }
            InlineSpan::TrackChange(idx) => {
                if let Some(tc) = trackItems.get(*idx) {
                    out.push_str(&tc.replacement);
                }
            }
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn renderTrackChangeXml(idx: usize, rprXml: &str, ctx: &mut DocxRenderCtx<'_>) -> String {
    let Some(item) = ctx.trackItems.get(idx).cloned() else {
        return String::new();
    };
    if item.originalText.is_empty() && item.replacement.is_empty() {
        return String::new();
    }
    let mut xml = String::new();
    let hasComment = !item.rationale.trim().is_empty();
    let commentId = if hasComment { Some(ctx.allocId()) } else { None };
    if let Some(cid) = commentId {
        let _ = write!(xml, "<w:commentRangeStart w:id=\"{cid}\"/>");
    }
    let mut emittedChange = false;
    if !item.originalText.is_empty() {
        let delId = ctx.allocId();
        let _ = write!(
            xml,
            "<w:del w:id=\"{delId}\" w:author=\"{}\" w:date=\"{}\"><w:r>{rprXml}<w:delText xml:space=\"preserve\">{}</w:delText></w:r></w:del>",
            escapeXml(&item.author),
            escapeXml(&item.dateIso),
            escapeXml(&item.originalText)
        );
        emittedChange = true;
    }
    if !item.replacement.is_empty() {
        let insId = ctx.allocId();
        let _ = write!(
            xml,
            "<w:ins w:id=\"{insId}\" w:author=\"{}\" w:date=\"{}\"><w:r>{rprXml}<w:t xml:space=\"preserve\">{}</w:t></w:r></w:ins>",
            escapeXml(&item.author),
            escapeXml(&item.dateIso),
            escapeXml(&item.replacement)
        );
        emittedChange = true;
    }
    if emittedChange {
        ctx.renderedIndices.insert(idx);
    }
    if let Some(cid) = commentId {
        let _ = write!(
            xml,
            "<w:commentRangeEnd w:id=\"{cid}\"/><w:r><w:commentReference w:id=\"{cid}\"/></w:r>"
        );
        ctx.comments.push((cid, item));
    }
    xml
}

fn renderDocxRunsWithRpr(text: &str, rprXml: &str, ctx: &mut DocxRenderCtx<'_>) -> String {
    let mut xml = String::new();
    for seg in splitSentinels(text, ctx.sentinelPrefix, ctx.sentinelSuffix) {
        match seg {
            SentinelSegment::Text(t) => {
                if !t.is_empty() {
                    let _ = write!(
                        xml,
                        "<w:r>{rprXml}<w:t xml:space=\"preserve\">{}</w:t></w:r>",
                        escapeXml(t)
                    );
                }
            }
            SentinelSegment::TrackChange(idx) => {
                xml.push_str(&renderTrackChangeXml(idx, rprXml, ctx));
            }
        }
    }
    xml
}

fn renderDocxRunWithCtx(span: &InlineSpan, ctx: &mut DocxRenderCtx<'_>, keepPandocCite: bool) -> String {
    match span {
        InlineSpan::Text(t) => renderDocxRunsWithRpr(t, "", ctx),
        InlineSpan::Bold(t) => renderDocxRunsWithRpr(t, "<w:rPr><w:b/></w:rPr>", ctx),
        InlineSpan::Italic(t) => renderDocxRunsWithRpr(t, "<w:rPr><w:i/></w:rPr>", ctx),
        InlineSpan::Strike(t) => renderDocxRunsWithRpr(t, "<w:rPr><w:strike/></w:rPr>", ctx),
        InlineSpan::Code(t) => renderDocxRunsWithRpr(
            t,
            "<w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\"/><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F3F4F6\"/></w:rPr>",
            ctx,
        ),
        InlineSpan::Cite(c) => {
            let restored = restoreSentinelsToOriginal(
                c,
                ctx.trackItems,
                ctx.sentinelPrefix,
                ctx.sentinelSuffix,
            );
            let text = if keepPandocCite {
                formatCitationKeepPandoc(&restored)
            } else {
                format!(" {}", formatCitationReadable(&restored))
            };
            format!(
                "<w:r><w:rPr><w:color w:val=\"1D4ED8\"/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>",
                escapeXml(&text)
            )
        }
        InlineSpan::TrackChange(idx) => renderTrackChangeXml(*idx, "", ctx),
    }
}

fn renderDocxParagraphWithCtx(
    style: Option<&str>,
    preservedPpr: Option<&str>,
    spans: &[InlineSpan],
    extraPpr: &str,
    ctx: &mut DocxRenderCtx<'_>,
    keepPandocCite: bool,
) -> String {
    let mut xml = String::from("<w:p>");
    if let Some(rawPpr) = preservedPpr {
        xml.push_str(rawPpr);
    } else if style.is_some() || !extraPpr.is_empty() {
        xml.push_str("<w:pPr>");
        if let Some(st) = style {
            let _ = write!(xml, "<w:pStyle w:val=\"{st}\"/>");
        }
        xml.push_str(extraPpr);
        xml.push_str("</w:pPr>");
    }
    for sp in spans {
        xml.push_str(&renderDocxRunWithCtx(sp, ctx, keepPandocCite));
    }
    xml.push_str("</w:p>");
    xml
}

struct DocxShellInfo {
    docOpenTag: String,
    sectPrXml: String,
    paraPprByText: HashMap<String, String>,
    paraXmlByMarkdown: HashMap<String, VecDeque<String>>,
    maxExistingId: u64,
}

fn parseSingleDocxParagraphKey(pXml: &str) -> Option<String> {
    let mut reader = Reader::from_str(pXml);
    reader.config_mut().trim_text(false);
    let mut inPara = false;
    let mut paraStyle = String::new();
    let mut paraIsList = false;
    let mut paraIsQuote = false;
    let mut paraChunks: Vec<StyledChunk> = Vec::new();
    let mut inRun = false;
    let mut delDepth = 0usize;
    let mut inRpr = false;
    let mut inText = false;
    let mut runStyle = RunStyle {
        bold: false,
        italic: false,
        strike: false,
        code: false,
    };
    let mut runText = String::new();

    let flushRun = |inRun: &mut bool,
                    runText: &mut String,
                    runStyle: &mut RunStyle,
                    paraChunks: &mut Vec<StyledChunk>| {
        if *inRun && !runText.is_empty() {
            paraChunks.push(StyledChunk {
                style: runStyle.clone(),
                text: std::mem::take(runText),
            });
        }
        *inRun = false;
        runText.clear();
        *runStyle = RunStyle {
            bold: false,
            italic: false,
            strike: false,
            code: false,
        };
    };

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => match e.local_name().as_ref() {
                "p" => inPara = true,
                "pStyle" if inPara => {
                    if let Some(v) = attrVal(e, "val") {
                        paraStyle = v;
                    }
                }
                "numPr" if inPara => paraIsList = true,
                "pBdr" if inPara && !inRun => paraIsQuote = true,
                "del" => delDepth += 1,
                "r" if inPara && delDepth == 0 => {
                    inRun = true;
                    runText.clear();
                    runStyle = RunStyle {
                        bold: false,
                        italic: false,
                        strike: false,
                        code: false,
                    };
                }
                "rPr" if inRun => inRpr = true,
                "b" if inRpr => {
                    let off = attrVal(e, "val").is_some_and(|v| matches!(v.as_str(), "0" | "false"));
                    runStyle.bold = !off;
                }
                "i" if inRpr => {
                    let off = attrVal(e, "val").is_some_and(|v| matches!(v.as_str(), "0" | "false"));
                    runStyle.italic = !off;
                }
                "strike" | "dstrike" if inRpr => {
                    let off = attrVal(e, "val").is_some_and(|v| matches!(v.as_str(), "0" | "false"));
                    runStyle.strike = !off;
                }
                "rFonts" if inRpr => {
                    if let Some(font) = attrVal(e, "ascii")
                        && matches!(
                            font.to_ascii_lowercase().as_str(),
                            "consolas" | "courier new" | "menlo" | "monaco" | "jetbrains mono"
                        )
                    {
                        runStyle.code = true;
                    }
                }
                "shd" if inRpr => {
                    if attrVal(e, "fill").is_some_and(|f| f.eq_ignore_ascii_case("F3F4F6")) {
                        runStyle.code = true;
                    }
                }
                "t" if inRun && delDepth == 0 => inText = true,
                _ => {}
            },
            Ok(Event::Empty(ref e)) => match e.local_name().as_ref() {
                "pStyle" if inPara => {
                    if let Some(v) = attrVal(e, "val") {
                        paraStyle = v;
                    }
                }
                "numPr" if inPara => paraIsList = true,
                "b" if inRpr => {
                    let off = attrVal(e, "val").is_some_and(|v| matches!(v.as_str(), "0" | "false"));
                    runStyle.bold = !off;
                }
                "i" if inRpr => {
                    let off = attrVal(e, "val").is_some_and(|v| matches!(v.as_str(), "0" | "false"));
                    runStyle.italic = !off;
                }
                "strike" | "dstrike" if inRpr => {
                    let off = attrVal(e, "val").is_some_and(|v| matches!(v.as_str(), "0" | "false"));
                    runStyle.strike = !off;
                }
                "rFonts" if inRpr => {
                    if let Some(font) = attrVal(e, "ascii")
                        && matches!(
                            font.to_ascii_lowercase().as_str(),
                            "consolas" | "courier new" | "menlo" | "monaco" | "jetbrains mono"
                        )
                    {
                        runStyle.code = true;
                    }
                }
                "shd" if inRpr => {
                    if attrVal(e, "fill").is_some_and(|f| f.eq_ignore_ascii_case("F3F4F6")) {
                        runStyle.code = true;
                    }
                }
                "br" | "cr" if inPara && delDepth == 0 => runText.push('\n'),
                "tab" if inPara && delDepth == 0 => runText.push(' '),
                _ => {}
            },
            Ok(Event::Text(ref t)) if inText && delDepth == 0 => {
                runText.push_str(&t.xml10_content());
            }
            Ok(Event::CData(ref t)) if inText && delDepth == 0 => {
                runText.push_str(&t.xml10_content());
            }
            Ok(Event::GeneralRef(ref r)) if inText && delDepth == 0 => {
                runText.push_str(&decodeXmlEntityRef(r));
            }
            Ok(Event::End(ref e)) => match e.local_name().as_ref() {
                "t" => inText = false,
                "rPr" => inRpr = false,
                "r" if inRun => flushRun(&mut inRun, &mut runText, &mut runStyle, &mut paraChunks),
                "del" if delDepth > 0 => delDepth -= 1,
                "p" if inPara => {
                    flushRun(&mut inRun, &mut runText, &mut runStyle, &mut paraChunks);
                    break;
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }

    let rendered = chunksToMarkdown(paraChunks);
    if rendered.is_empty() {
        return None;
    }
    if let Some(lvl) = headingLevelFromDocxStyle(&paraStyle) {
        let headingText = chunksToPlainText(&[StyledChunk {
            style: RunStyle {
                bold: false,
                italic: false,
                strike: false,
                code: false,
            },
            text: rendered.trim_matches('*').to_owned(),
        }]);
        return Some(format!("{} {headingText}", "#".repeat(usize::from(lvl))));
    }
    if paraIsQuote
        || isQuoteDocxStyle(&paraStyle)
        || paraIsList
        || rendered.starts_with("• ")
        || rendered.starts_with("•  ")
    {
        return None;
    }
    Some(rendered)
}

fn extractBodyParagraphXmlMap(docXml: &str) -> HashMap<String, VecDeque<String>> {
    let mut map: HashMap<String, VecDeque<String>> = HashMap::new();
    let Some(bodyOpenIdx) = docXml.find("<w:body") else {
        return map;
    };
    let Some(bodyOpenEndRel) = docXml[bodyOpenIdx..].find('>') else {
        return map;
    };
    let bodyStart = bodyOpenIdx + bodyOpenEndRel + 1;
    let Some(bodyEnd) = docXml[bodyStart..].rfind("</w:body>").map(|r| bodyStart + r) else {
        return map;
    };
    let bodySlice = &docXml[bodyStart..bodyEnd];

    let mut reader = Reader::from_str(bodySlice);
    reader.config_mut().trim_text(false);
    let mut depth = 0usize;
    let mut paraStart: Option<usize> = None;

    loop {
        let cursorBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                if depth == 0 && e.local_name().as_ref() == "p" {
                    paraStart = bodySlice[cursorBefore..]
                        .find('<')
                        .map(|rel| cursorBefore + rel);
                }
                depth += 1;
            }
            Ok(Event::End(ref e)) => {
                depth = depth.saturating_sub(1);
                if depth == 0
                    && e.local_name().as_ref() == "p"
                    && let Some(start) = paraStart.take()
                {
                    let endPos = (reader.buffer_position() as usize).min(bodySlice.len());
                    if endPos > start {
                        let pXml = &bodySlice[start..endPos];
                        if let Some(key) = parseSingleDocxParagraphKey(pXml) {
                            map.entry(key).or_default().push_back(pXml.to_owned());
                        }
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    map
}

fn canonicalInlinesMarkdown(spans: &[InlineSpan]) -> String {
    let mut chunks = Vec::with_capacity(spans.len());
    for sp in spans {
        match sp {
            InlineSpan::Text(t) => chunks.push(StyledChunk {
                style: RunStyle {
                    bold: false,
                    italic: false,
                    strike: false,
                    code: false,
                },
                text: t.clone(),
            }),
            InlineSpan::Bold(t) => chunks.push(StyledChunk {
                style: RunStyle {
                    bold: true,
                    italic: false,
                    strike: false,
                    code: false,
                },
                text: t.clone(),
            }),
            InlineSpan::Italic(t) => chunks.push(StyledChunk {
                style: RunStyle {
                    bold: false,
                    italic: true,
                    strike: false,
                    code: false,
                },
                text: t.clone(),
            }),
            InlineSpan::Code(t) => chunks.push(StyledChunk {
                style: RunStyle {
                    bold: false,
                    italic: false,
                    strike: false,
                    code: true,
                },
                text: t.clone(),
            }),
            InlineSpan::Strike(t) => chunks.push(StyledChunk {
                style: RunStyle {
                    bold: false,
                    italic: false,
                    strike: true,
                    code: false,
                },
                text: t.clone(),
            }),
            InlineSpan::Cite(c) => chunks.push(StyledChunk {
                style: RunStyle {
                    bold: false,
                    italic: false,
                    strike: false,
                    code: false,
                },
                text: formatCitationKeepPandoc(c),
            }),
            InlineSpan::TrackChange(_) => {}
        }
    }
    chunksToMarkdown(chunks)
}

fn spansContainTrackOrSentinel(
    spans: &[InlineSpan],
    sentinelPrefix: &str,
    sentinelSuffix: &str,
) -> bool {
    spans.iter().any(|sp| match sp {
        InlineSpan::TrackChange(_) => true,
        InlineSpan::Text(t)
        | InlineSpan::Bold(t)
        | InlineSpan::Italic(t)
        | InlineSpan::Code(t)
        | InlineSpan::Strike(t)
        | InlineSpan::Cite(t) => {
            !sentinelPrefix.is_empty()
                && !sentinelSuffix.is_empty()
                && t.contains(sentinelPrefix)
                && t.contains(sentinelSuffix)
        }
    })
}

fn extractMaxWId(xml: &str) -> u64 {
    static idRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"w:id="(\d+)""#).expect("valid regex"));
    idRe.captures_iter(xml)
        .filter_map(|c| c[1].parse::<u64>().ok())
        .max()
        .unwrap_or(0)
}

fn inspectDocxShell(docXml: &str) -> DocxShellInfo {
    let defaultDocOpen = "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">".to_owned();
    let defaultSectPr = "<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\"/></w:sectPr>".to_owned();

    let docOpenTag = if let Some(start) = docXml.find("<w:document")
        && let Some(endRel) = docXml[start..].find('>')
    {
        docXml[start..=start + endRel].to_owned()
    } else {
        defaultDocOpen
    };

    let sectPrXml = if let Some(bodyEnd) = docXml.rfind("</w:body>")
        && let Some(sectStart) = docXml[..bodyEnd].rfind("<w:sectPr")
    {
        docXml[sectStart..bodyEnd].to_owned()
    } else {
        defaultSectPr
    };

    static paraRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<w:p\b[^>]*>(.*?)</w:p>").expect("valid regex"));
    static pprRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<w:pPr\b[^>]*>.*?</w:pPr>").expect("valid regex"));
    static textTagRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<w:t\b[^>]*>(.*?)</w:t>").expect("valid regex"));

    let mut paraPprByText = HashMap::new();
    for cap in paraRe.captures_iter(docXml) {
        let inner = &cap[1];
        let Some(pprMatch) = pprRe.find(inner) else {
            continue;
        };
        let mut plain = String::new();
        for tCap in textTagRe.captures_iter(inner) {
            plain.push_str(&decodeHtmlEntities(&tCap[1]));
        }
        let normPlain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
        if !normPlain.is_empty() {
            paraPprByText
                .entry(normPlain)
                .or_insert_with(|| pprMatch.as_str().to_owned());
        }
    }

    DocxShellInfo {
        docOpenTag,
        sectPrXml,
        paraPprByText,
        paraXmlByMarkdown: extractBodyParagraphXmlMap(docXml),
        maxExistingId: extractMaxWId(docXml),
    }
}

fn stripMacrosFromDocxEntries(entries: &mut Vec<ZipEntryData>) {
    entries.retain(|entry| {
        let lower = entry.name.to_ascii_lowercase();
        !lower.starts_with("word/vba")
            && !lower.starts_with("word/_rels/vba")
            && !lower.starts_with("word/activex/")
    });

    static macroMainTypeRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)application/vnd\.ms-word\.(?:document|template)\.macroEnabled(?:Template)?\.(?:main\+xml|12)")
            .expect("valid regex")
    });
    static overrideTagRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<Override\b[^>]*/>").expect("valid regex"));
    static defaultTagRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<Default\b[^>]*/>").expect("valid regex"));
    static relTagRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<Relationship\b[^>]*/>").expect("valid regex"));

    if let Some(ctEntry) = entries
        .iter_mut()
        .find(|e| e.name.eq_ignore_ascii_case("[Content_Types].xml"))
    {
        let ct = String::from_utf8_lossy(&ctEntry.data).into_owned();
        let replacedMain = macroMainTypeRe
            .replace_all(
                &ct,
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
            )
            .into_owned();
        let cleanedOverrides = overrideTagRe
            .replace_all(&replacedMain, |caps: &regex::Captures<'_>| {
                let tag = &caps[0];
                let lower = tag.to_ascii_lowercase();
                if lower.contains("/word/vba")
                    || lower.contains("/word/activex")
                    || lower.contains("vbaproject")
                    || lower.contains("vbadata")
                    || lower.contains("macroenabled")
                {
                    String::new()
                } else {
                    tag.to_owned()
                }
            })
            .into_owned();
        let cleanedDefaults = defaultTagRe
            .replace_all(&cleanedOverrides, |caps: &regex::Captures<'_>| {
                let tag = &caps[0];
                let lower = tag.to_ascii_lowercase();
                if lower.contains("vbaproject")
                    || lower.contains("vbadata")
                    || lower.contains("macroenabled")
                {
                    String::new()
                } else {
                    tag.to_owned()
                }
            })
            .into_owned();
        ctEntry.data = cleanedDefaults.into_bytes();
    }

    if let Some(relsEntry) = entries
        .iter_mut()
        .find(|e| e.name.eq_ignore_ascii_case("word/_rels/document.xml.rels"))
    {
        let rels = String::from_utf8_lossy(&relsEntry.data).into_owned();
        let cleaned = relTagRe
            .replace_all(&rels, |caps: &regex::Captures<'_>| {
                let tag = &caps[0];
                let lower = tag.to_ascii_lowercase();
                if lower.contains("vbaproject")
                    || lower.contains("vbadata")
                    || lower.contains("activex")
                {
                    String::new()
                } else {
                    tag.to_owned()
                }
            })
            .into_owned();
        relsEntry.data = cleaned.into_bytes();
    }
}

fn ensureContentTypeOverride(xml: &str, partName: &str, contentType: &str) -> String {
    if xml.contains(partName) {
        return xml.to_owned();
    }
    let tag = format!("<Override PartName=\"{partName}\" ContentType=\"{contentType}\"/>");
    if let Some(pos) = xml.rfind("</Types>") {
        format!("{}\n  {tag}\n</Types>", xml[..pos].trim_end())
    } else {
        xml.to_owned()
    }
}

fn ensureDocRelationship(xml: &str, target: &str, relType: &str) -> String {
    if xml.contains(relType) || xml.contains(&format!("Target=\"{target}\"")) {
        return xml.to_owned();
    }
    static ridRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"Id="rId(\d+)""#).expect("valid regex"));
    let nextRid = ridRe
        .captures_iter(xml)
        .filter_map(|c| c[1].parse::<u64>().ok())
        .max()
        .unwrap_or(1)
        + 1;
    let relTag = format!("<Relationship Id=\"rId{nextRid}\" Type=\"{relType}\" Target=\"{target}\"/>");
    if let Some(pos) = xml.rfind("</Relationships>") {
        format!("{}\n  {relTag}\n</Relationships>", xml[..pos].trim_end())
    } else {
        xml.to_owned()
    }
}

fn mergeOrBuildCommentsXml(
    existingXml: Option<&str>,
    comments: &[(u64, TrackChangeItem)],
) -> String {
    let mut newCommentNodes = String::new();
    for (cid, item) in comments {
        let _ = write!(
            newCommentNodes,
            "  <w:comment w:id=\"{cid}\" w:author=\"{}\" w:date=\"{}\" w:initials=\"Coda\">\n\
             \x20   <w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>\n\
             \x20 </w:comment>\n",
            escapeXml(&item.author),
            escapeXml(&item.dateIso),
            escapeXml(&item.rationale)
        );
    }
    if let Some(orig) = existingXml
        && let Some(endPos) = orig.rfind("</w:comments>")
    {
        return format!("{}\n{newCommentNodes}</w:comments>", orig[..endPos].trim_end());
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <w:comments xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\n\
         {newCommentNodes}</w:comments>"
    )
}

fn injectTrackRevisionsIntoSettings(existingXml: Option<&str>) -> String {
    if let Some(orig) = existingXml {
        if orig.contains("<w:trackRevisions") {
            return orig.to_owned();
        }
        if let Some(start) = orig.find("<w:settings")
            && let Some(endRel) = orig[start..].find('>')
        {
            let tagEnd = start + endRel;
            let tagText = &orig[start..=tagEnd];
            if tagText.trim_end().ends_with("/>")
                && let Some(slashRel) = tagText.rfind('/')
            {
                let slashPos = start + slashRel;
                return format!(
                    "{}>\n  <w:trackRevisions/>\n</w:settings>{}",
                    &orig[..slashPos],
                    &orig[tagEnd + 1..]
                );
            }
            let insertPos = tagEnd + 1;
            return format!(
                "{}<w:trackRevisions/>{}",
                &orig[..insertPos],
                &orig[insertPos..]
            );
        }
        return orig.to_owned();
    }
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
     <w:settings xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\n\
       <w:trackRevisions/>\n\
     </w:settings>"
        .to_owned()
}

/// 壳层保留型 DOCX 写入器：若提供原 `.docx` 字节则保留所有样式、页眉页脚、媒体与页面设置，
/// 同时可选在对应正文区间直接写入 Word 原生 `<w:del>`/`<w:ins>` 修订追踪及 `<w:comment>` 理由批注。
pub fn patchDocxWithMarkdown(
    originalDocx: Option<&[u8]>,
    markdown: &str,
    trackChanges: &[TrackChangeItem],
    keepPandocCite: bool,
    stripMacros: bool,
) -> ScienceResult<TrackChangeApplyReport> {
    const defaultContentTypesXml: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
</Types>"#;

    const defaultRootRelsXml: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

    const defaultDocRelsXml: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

    const defaultStylesXml: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:rPrDefault><w:rPr>
      <w:rFonts w:ascii="Times New Roman" w:eastAsia="SimSun" w:hAnsi="Times New Roman"/>
      <w:sz w:val="22"/><w:szCs w:val="22"/>
    </w:rPr></w:rPrDefault>
    <w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="320" w:lineRule="auto"/></w:pPr></w:pPrDefault>
  </w:docDefaults>
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
  <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="280" w:after="140"/></w:pPr><w:rPr><w:b/><w:sz w:val="36"/></w:rPr></w:style>
  <w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="240" w:after="120"/></w:pPr><w:rPr><w:b/><w:sz w:val="30"/></w:rPr></w:style>
  <w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="200" w:after="100"/></w:pPr><w:rPr><w:b/><w:sz w:val="26"/></w:rPr></w:style>
  <w:style w:type="paragraph" w:styleId="Heading4"><w:name w:val="heading 4"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="160" w:after="80"/></w:pPr><w:rPr><w:b/><w:sz w:val="23"/></w:rPr></w:style>
</w:styles>"#;

    let mut entries = if let Some(raw) = originalDocx {
        readZipEntries(raw)?
    } else {
        vec![
            ZipEntryData {
                name: "[Content_Types].xml".to_owned(),
                data: defaultContentTypesXml.as_bytes().to_vec(),
                storeUncompressed: false,
            },
            ZipEntryData {
                name: "_rels/.rels".to_owned(),
                data: defaultRootRelsXml.as_bytes().to_vec(),
                storeUncompressed: false,
            },
            ZipEntryData {
                name: "word/_rels/document.xml.rels".to_owned(),
                data: defaultDocRelsXml.as_bytes().to_vec(),
                storeUncompressed: false,
            },
            ZipEntryData {
                name: "word/styles.xml".to_owned(),
                data: defaultStylesXml.as_bytes().to_vec(),
                storeUncompressed: false,
            },
        ]
    };

    if stripMacros {
        stripMacrosFromDocxEntries(&mut entries);
    }

    let existingDocXml = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("word/document.xml"))
        .and_then(|e| std::str::from_utf8(&e.data).ok())
        .unwrap_or("");
    let existingCommentsXml = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("word/comments.xml"))
        .and_then(|e| std::str::from_utf8(&e.data).ok())
        .map(str::to_owned);
    let existingSettingsXml = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("word/settings.xml"))
        .and_then(|e| std::str::from_utf8(&e.data).ok())
        .map(str::to_owned);

    let mut shell = inspectDocxShell(existingDocXml);
    let maxCommentId = existingCommentsXml.as_deref().map(extractMaxWId).unwrap_or(0);

    let (_, bodySlice) = splitFrontmatter(markdown);
    let (markedBody, sentinelPrefix, sentinelSuffix, itemsOwned) =
        injectTrackChangeSentinels(bodySlice, trackChanges);
    let blocks = parseMarkdownBlocksWithDelimiters(&markedBody, &sentinelPrefix, &sentinelSuffix);

    let mut ctx = DocxRenderCtx {
        trackItems: &itemsOwned,
        sentinelPrefix: &sentinelPrefix,
        sentinelSuffix: &sentinelSuffix,
        nextId: shell.maxExistingId.max(maxCommentId) + 1,
        comments: Vec::new(),
        renderedIndices: BTreeSet::new(),
    };

    let mut bodyXml = String::new();
    for blk in &blocks {
        match blk {
            BlockNode::Heading(level, spans) => {
                let st = match level {
                    1 => "Heading1",
                    2 => "Heading2",
                    3 => "Heading3",
                    _ => "Heading4",
                };
                let canReuse = (keepPandocCite
                    || !spans.iter().any(|s| matches!(s, InlineSpan::Cite(_))))
                    && !spansContainTrackOrSentinel(spans, ctx.sentinelPrefix, ctx.sentinelSuffix);
                let headingKey = format!(
                    "{} {}",
                    "#".repeat(usize::from(*level)),
                    canonicalInlinesMarkdown(spans)
                );
                if canReuse
                    && let Some(origPara) = shell
                        .paraXmlByMarkdown
                        .get_mut(&headingKey)
                        .and_then(VecDeque::pop_front)
                {
                    bodyXml.push_str(&origPara);
                    continue;
                }
                let plain = plainTextOfInlines(
                    spans,
                    ctx.trackItems,
                    ctx.sentinelPrefix,
                    ctx.sentinelSuffix,
                );
                let matchedPpr = shell
                    .paraPprByText
                    .get(&plain)
                    .filter(|p| p.contains(st) || p.contains("Heading") || p.contains("heading"))
                    .map(String::as_str);
                bodyXml.push_str(&renderDocxParagraphWithCtx(
                    Some(st),
                    matchedPpr,
                    spans,
                    "",
                    &mut ctx,
                    keepPandocCite,
                ));
            }
            BlockNode::Paragraph(spans) => {
                let canReuse = (keepPandocCite
                    || !spans.iter().any(|s| matches!(s, InlineSpan::Cite(_))))
                    && !spansContainTrackOrSentinel(spans, ctx.sentinelPrefix, ctx.sentinelSuffix);
                let paraKey = canonicalInlinesMarkdown(spans);
                if canReuse
                    && let Some(origPara) = shell
                        .paraXmlByMarkdown
                        .get_mut(&paraKey)
                        .and_then(VecDeque::pop_front)
                {
                    bodyXml.push_str(&origPara);
                    continue;
                }
                let plain = plainTextOfInlines(
                    spans,
                    ctx.trackItems,
                    ctx.sentinelPrefix,
                    ctx.sentinelSuffix,
                );
                let matchedPpr = shell
                    .paraPprByText
                    .get(&plain)
                    .filter(|p| !p.contains("Heading") && !p.contains("heading"))
                    .map(String::as_str);
                bodyXml.push_str(&renderDocxParagraphWithCtx(
                    Some("Normal"),
                    matchedPpr,
                    spans,
                    "",
                    &mut ctx,
                    keepPandocCite,
                ));
            }
            BlockNode::Blockquote(paras) => {
                for spans in paras {
                    bodyXml.push_str(&renderDocxParagraphWithCtx(
                        Some("Normal"),
                        None,
                        spans,
                        "<w:ind w:left=\"420\"/><w:pBdr><w:left w:val=\"single\" w:sz=\"12\" w:space=\"8\" w:color=\"9CA3AF\"/></w:pBdr>",
                        &mut ctx,
                        keepPandocCite,
                    ));
                }
            }
            BlockNode::BulletList(items) => {
                for spans in items {
                    let mut all = vec![InlineSpan::Text("•  ".to_owned())];
                    all.extend(spans.iter().cloned());
                    bodyXml.push_str(&renderDocxParagraphWithCtx(
                        Some("Normal"),
                        None,
                        &all,
                        "<w:ind w:left=\"360\" w:hanging=\"180\"/>",
                        &mut ctx,
                        keepPandocCite,
                    ));
                }
            }
            BlockNode::OrderedList(items) => {
                for (idx, spans) in items.iter().enumerate() {
                    let mut all = vec![InlineSpan::Text(format!("{}.  ", idx + 1))];
                    all.extend(spans.iter().cloned());
                    bodyXml.push_str(&renderDocxParagraphWithCtx(
                        Some("Normal"),
                        None,
                        &all,
                        "<w:ind w:left=\"360\" w:hanging=\"180\"/>",
                        &mut ctx,
                        keepPandocCite,
                    ));
                }
            }
            BlockNode::CodeBlock(code) => {
                for line in code.lines() {
                    bodyXml.push_str(&renderDocxParagraphWithCtx(
                        Some("Normal"),
                        None,
                        &[InlineSpan::Code(line.to_owned())],
                        "<w:ind w:left=\"240\"/><w:spacing w:after=\"40\" w:line=\"260\" w:lineRule=\"auto\"/>",
                        &mut ctx,
                        keepPandocCite,
                    ));
                }
            }
            BlockNode::Table(headers, rows) => {
                bodyXml.push_str("<w:tbl><w:tblPr><w:tblBorders><w:top w:val=\"single\" w:sz=\"6\" w:color=\"D1D5DB\"/><w:bottom w:val=\"single\" w:sz=\"6\" w:color=\"D1D5DB\"/><w:insideH w:val=\"single\" w:sz=\"4\" w:color=\"E5E7EB\"/></w:tblBorders></w:tblPr>");
                bodyXml.push_str("<w:tr>");
                for h in headers {
                    let p = renderDocxParagraphWithCtx(
                        Some("Normal"),
                        None,
                        &[InlineSpan::Bold(h.clone())],
                        "",
                        &mut ctx,
                        keepPandocCite,
                    );
                    let _ = write!(
                        bodyXml,
                        "<w:tc><w:tcPr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F3F4F6\"/></w:tcPr>{p}</w:tc>"
                    );
                }
                bodyXml.push_str("</w:tr>");
                for row in rows {
                    bodyXml.push_str("<w:tr>");
                    for c in 0..headers.len() {
                        let cell = row.get(c).map(String::as_str).unwrap_or("");
                        let p = renderDocxParagraphWithCtx(
                            Some("Normal"),
                            None,
                            &parseInlinesWithDelimiters(cell, ctx.sentinelPrefix, ctx.sentinelSuffix),
                            "",
                            &mut ctx,
                            keepPandocCite,
                        );
                        let _ = write!(bodyXml, "<w:tc>{p}</w:tc>");
                    }
                    bodyXml.push_str("</w:tr>");
                }
                bodyXml.push_str("</w:tbl>");
            }
            BlockNode::ThematicBreak => {
                bodyXml.push_str("<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"D1D5DB\"/></w:pBdr></w:pPr></w:p>");
            }
        }
    }

    let appliedIndices: Vec<usize> = ctx.renderedIndices.iter().copied().collect();

    let docXml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n{}\n<w:body>\n{bodyXml}\n{}\n</w:body>\n</w:document>",
        shell.docOpenTag, shell.sectPrXml
    );

    if let Some(entry) = entries.iter_mut().find(|e| e.name.eq_ignore_ascii_case("word/document.xml")) {
        entry.data = docXml.into_bytes();
    } else {
        entries.push(ZipEntryData {
            name: "word/document.xml".to_owned(),
            data: docXml.into_bytes(),
            storeUncompressed: false,
        });
    }

    if !appliedIndices.is_empty() {
        let nextSettings = injectTrackRevisionsIntoSettings(existingSettingsXml.as_deref());
        if let Some(entry) = entries.iter_mut().find(|e| e.name.eq_ignore_ascii_case("word/settings.xml")) {
            entry.data = nextSettings.into_bytes();
        } else {
            entries.push(ZipEntryData {
                name: "word/settings.xml".to_owned(),
                data: nextSettings.into_bytes(),
                storeUncompressed: false,
            });
        }

        if let Some(ctEntry) = entries.iter_mut().find(|e| e.name.eq_ignore_ascii_case("[Content_Types].xml")) {
            let ctStr = String::from_utf8_lossy(&ctEntry.data).into_owned();
            let ct1 = ensureContentTypeOverride(
                &ctStr,
                "/word/settings.xml",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml",
            );
            let ct2 = if !ctx.comments.is_empty() {
                ensureContentTypeOverride(
                    &ct1,
                    "/word/comments.xml",
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml",
                )
            } else {
                ct1
            };
            ctEntry.data = ct2.into_bytes();
        }

        let updatedDocRels = {
            let cur = entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("word/_rels/document.xml.rels"))
                .map(|e| String::from_utf8_lossy(&e.data).into_owned())
                .unwrap_or_else(|| defaultDocRelsXml.to_owned());
            let r1 = ensureDocRelationship(
                &cur,
                "settings.xml",
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings",
            );
            if !ctx.comments.is_empty() {
                ensureDocRelationship(
                    &r1,
                    "comments.xml",
                    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments",
                )
            } else {
                r1
            }
        };
        if let Some(entry) = entries.iter_mut().find(|e| e.name.eq_ignore_ascii_case("word/_rels/document.xml.rels")) {
            entry.data = updatedDocRels.into_bytes();
        } else {
            entries.push(ZipEntryData {
                name: "word/_rels/document.xml.rels".to_owned(),
                data: updatedDocRels.into_bytes(),
                storeUncompressed: false,
            });
        }

        if !ctx.comments.is_empty() {
            let nextComments = mergeOrBuildCommentsXml(existingCommentsXml.as_deref(), &ctx.comments);
            if let Some(entry) = entries.iter_mut().find(|e| e.name.eq_ignore_ascii_case("word/comments.xml")) {
                entry.data = nextComments.into_bytes();
            } else {
                entries.push(ZipEntryData {
                    name: "word/comments.xml".to_owned(),
                    data: nextComments.into_bytes(),
                    storeUncompressed: false,
                });
            }
        }
    }

    let bytes = buildZipArchive(&entries)?;
    Ok(TrackChangeApplyReport {
        bytes,
        appliedCount: appliedIndices.len(),
        appliedIndices,
        backupPath: None,
    })
}

fn renderOdtInlineSpans(spans: &[InlineSpan]) -> String {
    let mut out = String::new();
    for sp in spans {
        match sp {
            InlineSpan::Text(t)
            | InlineSpan::Bold(t)
            | InlineSpan::Italic(t)
            | InlineSpan::Code(t)
            | InlineSpan::Strike(t) => out.push_str(&escapeXml(t)),
            InlineSpan::Cite(c) => out.push_str(&escapeXml(&formatCitationKeepPandoc(c))),
            InlineSpan::TrackChange(_) => {}
        }
    }
    out
}

pub fn patchOdtWithMarkdown(originalOdt: &[u8], markdown: &str) -> ScienceResult<Vec<u8>> {
    let mut entries = readZipEntries(originalOdt)?;
    let (_, body) = splitFrontmatter(markdown);
    let blocks = parseMarkdownBlocks(body);

    let mut bodyXml = String::new();
    for blk in &blocks {
        match blk {
            BlockNode::Heading(level, spans) => {
                let _ = writeln!(
                    bodyXml,
                    "<text:h text:outline-level=\"{level}\">{}</text:h>",
                    renderOdtInlineSpans(spans)
                );
            }
            BlockNode::Paragraph(spans) => {
                let _ = writeln!(bodyXml, "<text:p>{}</text:p>", renderOdtInlineSpans(spans));
            }
            BlockNode::Blockquote(paras) => {
                for p in paras {
                    let _ = writeln!(
                        bodyXml,
                        "<text:p text:style-name=\"Quotations\">{}</text:p>",
                        renderOdtInlineSpans(p)
                    );
                }
            }
            BlockNode::BulletList(items) | BlockNode::OrderedList(items) => {
                bodyXml.push_str("<text:list>");
                for it in items {
                    let _ = writeln!(
                        bodyXml,
                        "<text:list-item><text:p>{}</text:p></text:list-item>",
                        renderOdtInlineSpans(it)
                    );
                }
                bodyXml.push_str("</text:list>");
            }
            BlockNode::CodeBlock(code) => {
                for line in code.lines() {
                    let _ = writeln!(bodyXml, "<text:p>{}</text:p>", escapeXml(line));
                }
            }
            BlockNode::Table(headers, rows) => {
                bodyXml.push_str("<table:table>");
                for _ in 0..headers.len().max(1) {
                    bodyXml.push_str("<table:table-column/>");
                }
                bodyXml.push_str("<table:table-row>");
                for h in headers {
                    let _ = write!(
                        bodyXml,
                        "<table:table-cell><text:p>{}</text:p></table:table-cell>",
                        escapeXml(h)
                    );
                }
                bodyXml.push_str("</table:table-row>");
                for r in rows {
                    bodyXml.push_str("<table:table-row>");
                    for c in 0..headers.len() {
                        let cell = r.get(c).map(String::as_str).unwrap_or("");
                        let _ = write!(
                            bodyXml,
                            "<table:table-cell><text:p>{}</text:p></table:table-cell>",
                            escapeXml(cell)
                        );
                    }
                    bodyXml.push_str("</table:table-row>");
                }
                bodyXml.push_str("</table:table>");
            }
            BlockNode::ThematicBreak => bodyXml.push_str("<text:p>---</text:p>"),
        }
    }

    let contentEntry = entries
        .iter_mut()
        .find(|e| e.name.eq_ignore_ascii_case("content.xml"))
        .ok_or_else(|| ScienceError::bad("ODT 缺少正文 content.xml"))?;
    let origXml = String::from_utf8_lossy(&contentEntry.data).into_owned();
    let openStart = origXml
        .find("<office:text")
        .ok_or_else(|| ScienceError::bad("ODT content.xml 缺少 <office:text>"))?;
    let openEndRel = origXml[openStart..]
        .find('>')
        .ok_or_else(|| ScienceError::bad("ODT <office:text> 标签未闭合"))?;
    let bodyStart = openStart + openEndRel + 1;
    let bodyEnd = origXml[bodyStart..]
        .rfind("</office:text>")
        .map(|rel| bodyStart + rel)
        .ok_or_else(|| ScienceError::bad("ODT 缺少 </office:text>"))?;

    let newContentXml = format!(
        "{}\n{bodyXml}\n{}",
        &origXml[..bodyStart],
        &origXml[bodyEnd..]
    );
    contentEntry.data = newContentXml.into_bytes();

    // ODF 规范要求 mimetype 居首且 Method 0 不压缩。
    if let Some(pos) = entries.iter().position(|e| e.name == "mimetype") {
        let mut mimeEntry = entries.remove(pos);
        mimeEntry.storeUncompressed = true;
        entries.insert(0, mimeEntry);
    }

    buildZipArchive(&entries)
}

fn renderHtmlInlines(spans: &[InlineSpan], keepPandocCite: bool) -> String {
    let mut out = String::new();
    for sp in spans {
        match sp {
            InlineSpan::Text(t) => out.push_str(&escapeXml(t)),
            InlineSpan::Bold(t) => {
                let _ = write!(out, "<strong>{}</strong>", escapeXml(t));
            }
            InlineSpan::Italic(t) => {
                let _ = write!(out, "<em>{}</em>", escapeXml(t));
            }
            InlineSpan::Code(t) => {
                let _ = write!(out, "<code>{}</code>", escapeXml(t));
            }
            InlineSpan::Strike(t) => {
                let _ = write!(out, "<del>{}</del>", escapeXml(t));
            }
            InlineSpan::Cite(c) => {
                let text = if keepPandocCite {
                    formatCitationKeepPandoc(c)
                } else {
                    format!(" {}", formatCitationReadable(c))
                };
                let _ = write!(out, "<span class=\"cite\">{}</span>", escapeXml(&text));
            }
            InlineSpan::TrackChange(_) => {}
        }
    }
    out
}

fn renderBodyHtml(blocks: &[BlockNode], keepPandocCite: bool) -> String {
    let mut bodyHtml = String::new();
    for blk in blocks {
        match blk {
            BlockNode::Heading(level, spans) => {
                let _ = writeln!(
                    bodyHtml,
                    "<h{level}>{}</h{level}>",
                    renderHtmlInlines(spans, keepPandocCite)
                );
            }
            BlockNode::Paragraph(spans) => {
                let _ = writeln!(bodyHtml, "<p>{}</p>", renderHtmlInlines(spans, keepPandocCite));
            }
            BlockNode::Blockquote(paras) => {
                bodyHtml.push_str("<blockquote>\n");
                for p in paras {
                    let _ = writeln!(bodyHtml, "<p>{}</p>", renderHtmlInlines(p, keepPandocCite));
                }
                bodyHtml.push_str("</blockquote>\n");
            }
            BlockNode::BulletList(items) => {
                bodyHtml.push_str("<ul>\n");
                for it in items {
                    let _ = writeln!(bodyHtml, "<li>{}</li>", renderHtmlInlines(it, keepPandocCite));
                }
                bodyHtml.push_str("</ul>\n");
            }
            BlockNode::OrderedList(items) => {
                bodyHtml.push_str("<ol>\n");
                for it in items {
                    let _ = writeln!(bodyHtml, "<li>{}</li>", renderHtmlInlines(it, keepPandocCite));
                }
                bodyHtml.push_str("</ol>\n");
            }
            BlockNode::CodeBlock(code) => {
                let _ = writeln!(bodyHtml, "<pre><code>{}</code></pre>", escapeXml(code));
            }
            BlockNode::Table(headers, rows) => {
                bodyHtml.push_str("<table><thead><tr>");
                for h in headers {
                    let _ = write!(bodyHtml, "<th>{}</th>", escapeXml(h));
                }
                bodyHtml.push_str("</tr></thead><tbody>\n");
                for r in rows {
                    bodyHtml.push_str("<tr>");
                    for c in 0..headers.len() {
                        let cell = r.get(c).map(String::as_str).unwrap_or("");
                        let _ = write!(
                            bodyHtml,
                            "<td>{}</td>",
                            renderHtmlInlines(&parseInlines(cell), keepPandocCite)
                        );
                    }
                    bodyHtml.push_str("</tr>\n");
                }
                bodyHtml.push_str("</tbody></table>\n");
            }
            BlockNode::ThematicBreak => bodyHtml.push_str("<hr />\n"),
        }
    }
    bodyHtml
}

fn buildHtmlDocument(title: &str, blocks: &[BlockNode], wordCompat: bool, keepPandocCite: bool) -> String {
    let bodyHtml = renderBodyHtml(blocks, keepPandocCite);
    let htmlTag = if wordCompat {
        "<html xmlns:o=\"urn:schemas-microsoft-com:office:office\" xmlns:w=\"urn:schemas-microsoft-com:office:word\" xmlns=\"http://www.w3.org/TR/REC-html40\">"
    } else {
        "<html lang=\"zh-CN\">"
    };
    let wordMeta = if wordCompat {
        "<meta name=\"ProgId\" content=\"Word.Document\" /><!--[if gte mso 9]><xml><w:WordDocument><w:View>Print</w:View></w:WordDocument></xml><![endif]-->"
    } else {
        ""
    };

    format!(
        "<!DOCTYPE html>\n{htmlTag}\n<head>\n<meta charset=\"utf-8\" />\n{wordMeta}\n<title>{}</title>\n\
        <style>\n\
        @page {{ size: A4; margin: 2.54cm; }}\n\
        body {{ font-family: \"Times New Roman\", \"SimSun\", \"PingFang SC\", serif; color: #111827; max-width: 780px; margin: 36px auto; padding: 0 24px; line-height: 1.75; font-size: 11.5pt; }}\n\
        h1, h2, h3, h4 {{ font-family: \"Times New Roman\", \"SimHei\", sans-serif; color: #0f172a; margin-top: 1.4em; margin-bottom: 0.5em; }}\n\
        blockquote {{ margin: 1em 0; padding: 0.4em 1em; border-left: 3px solid #9ca3af; color: #374151; background: #f9fafb; }}\n\
        pre {{ padding: 12px 14px; background: #f3f4f6; border-radius: 6px; font-family: Consolas, monospace; font-size: 9.5pt; white-space: pre-wrap; }}\n\
        code {{ font-family: Consolas, monospace; background: #f3f4f6; padding: 1px 4px; border-radius: 3px; }}\n\
        table {{ border-collapse: collapse; width: 100%; margin: 1em 0; font-size: 10.5pt; }}\n\
        th, td {{ border: 1px solid #d1d5db; padding: 6px 10px; text-align: left; }}\n\
        th {{ background: #f3f4f6; }}\n\
        .cite {{ color: #1d4ed8; font-weight: 500; }}\n\
        </style>\n</head>\n<body>\n{bodyHtml}\n</body>\n</html>\n",
        escapeXml(title)
    )
}

pub fn patchHtmlWithMarkdown(
    originalHtml: Option<&[u8]>,
    title: &str,
    markdown: &str,
    wordCompat: bool,
) -> Vec<u8> {
    let (_, body) = splitFrontmatter(markdown);
    let blocks = parseMarkdownBlocks(body);

    static bodyOpenRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<body\b[^>]*>").expect("valid regex"));
    static bodyCloseRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)</body>").expect("valid regex"));

    if let Some(raw) = originalHtml
        && let Ok(origText) = decodeTextWithGbFallback(raw)
        && let Some(openMatch) = bodyOpenRe.find(&origText)
        && let Some(closeMatch) = bodyCloseRe.find_at(&origText, openMatch.end())
    {
        let bodyHtml = renderBodyHtml(&blocks, true);
        let patched = format!(
            "{}\n{}\n{}",
            &origText[..openMatch.end()],
            bodyHtml.trim_end(),
            &origText[closeMatch.start()..]
        );
        let mut out = if wordCompat || raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
            vec![0xEF, 0xBB, 0xBF]
        } else {
            Vec::new()
        };
        out.extend_from_slice(patched.as_bytes());
        return out;
    }

    let html = buildHtmlDocument(title, &blocks, wordCompat, true);
    let mut out = if wordCompat {
        vec![0xEF, 0xBB, 0xBF]
    } else {
        Vec::new()
    };
    out.extend_from_slice(html.as_bytes());
    out
}

fn pushRtfEscaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '\n' => out.push_str("\\line "),
            c if c.is_ascii() => out.push(c),
            c => {
                let mut utf16 = [0u16; 2];
                for unit in c.encode_utf16(&mut utf16) {
                    let signed = *unit as i16;
                    let _ = write!(out, "\\u{signed}?");
                }
            }
        }
    }
}

fn renderRtfInlines(out: &mut String, spans: &[InlineSpan], keepPandocCite: bool) {
    for sp in spans {
        match sp {
            InlineSpan::Text(t) => pushRtfEscaped(out, t),
            InlineSpan::Bold(t) => {
                out.push_str("{\\b ");
                pushRtfEscaped(out, t);
                out.push('}');
            }
            InlineSpan::Italic(t) => {
                out.push_str("{\\i ");
                pushRtfEscaped(out, t);
                out.push('}');
            }
            InlineSpan::Strike(t) => {
                out.push_str("{\\strike ");
                pushRtfEscaped(out, t);
                out.push('}');
            }
            InlineSpan::Code(t) => {
                out.push_str("{\\f1 ");
                pushRtfEscaped(out, t);
                out.push('}');
            }
            InlineSpan::Cite(c) => {
                out.push_str("{\\cf1 ");
                let text = if keepPandocCite {
                    formatCitationKeepPandoc(c)
                } else {
                    format!(" {}", formatCitationReadable(c))
                };
                pushRtfEscaped(out, &text);
                out.push('}');
            }
            InlineSpan::TrackChange(_) => {}
        }
    }
}

fn buildRtfDocument(blocks: &[BlockNode], keepPandocCite: bool) -> String {
    let mut rtf = String::from(
        "{\\rtf1\\ansi\\ansicpg65001\\deff0\n\
         {\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}{\\f2\\fnil SimSun;}}\n\
         {\\colortbl;\\red29\\green78\\blue216;\\red107\\green114\\blue128;}\n\
         \\viewkind4\\uc1\\pard\\f0\\fs24\\sl360\\slmult1\n",
    );
    for blk in blocks {
        match blk {
            BlockNode::Heading(level, spans) => {
                let fs = match level {
                    1 => 36,
                    2 => 30,
                    3 => 26,
                    _ => 24,
                };
                let _ = write!(rtf, "\\pard\\sb240\\sa120\\b\\fs{fs} ");
                renderRtfInlines(&mut rtf, spans, keepPandocCite);
                rtf.push_str("\\b0\\fs24\\par\n");
            }
            BlockNode::Paragraph(spans) => {
                rtf.push_str("\\pard\\sa140 ");
                renderRtfInlines(&mut rtf, spans, keepPandocCite);
                rtf.push_str("\\par\n");
            }
            BlockNode::Blockquote(paras) => {
                for p in paras {
                    rtf.push_str("\\pard\\li420\\sa100{\\cf2 ");
                    renderRtfInlines(&mut rtf, p, keepPandocCite);
                    rtf.push_str("}\\par\n");
                }
            }
            BlockNode::BulletList(items) => {
                for it in items {
                    rtf.push_str("\\pard\\li360\\fi-180\\sa80 ");
                    pushRtfEscaped(&mut rtf, "•  ");
                    renderRtfInlines(&mut rtf, it, keepPandocCite);
                    rtf.push_str("\\par\n");
                }
            }
            BlockNode::OrderedList(items) => {
                for (idx, it) in items.iter().enumerate() {
                    rtf.push_str("\\pard\\li360\\fi-180\\sa80 ");
                    pushRtfEscaped(&mut rtf, &format!("{}.  ", idx + 1));
                    renderRtfInlines(&mut rtf, it, keepPandocCite);
                    rtf.push_str("\\par\n");
                }
            }
            BlockNode::CodeBlock(code) => {
                rtf.push_str("\\pard\\li240\\sa120{\\f1\\fs20 ");
                pushRtfEscaped(&mut rtf, code);
                rtf.push_str("}\\fs24\\par\n");
            }
            BlockNode::Table(headers, rows) => {
                rtf.push_str("\\pard\\sa100{\\b ");
                pushRtfEscaped(&mut rtf, &headers.join("  |  "));
                rtf.push_str("}\\par\n");
                for row in rows {
                    rtf.push_str("\\pard\\sa80 ");
                    pushRtfEscaped(&mut rtf, &row.join("  |  "));
                    rtf.push_str("\\par\n");
                }
            }
            BlockNode::ThematicBreak => rtf.push_str("\\pard\\sa120 ---\\par\n"),
        }
    }
    rtf.push('}');
    rtf
}

fn escapeLatex(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut inMath = false;
    for ch in text.chars() {
        if ch == '$' {
            inMath = !inMath;
            out.push('$');
            continue;
        }
        if inMath {
            out.push(ch);
            continue;
        }
        match ch {
            '\\' => out.push_str("\\textbackslash{}"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '&' => out.push_str("\\&"),
            '%' => out.push_str("\\%"),
            '#' => out.push_str("\\#"),
            '_' => out.push_str("\\_"),
            '~' => out.push_str("\\textasciitilde{}"),
            '^' => out.push_str("\\textasciicircum{}"),
            _ => out.push(ch),
        }
    }
    out
}

fn convertCiteToLatex(raw: &str) -> String {
    let entries: Vec<&str> = raw.split(';').map(str::trim).filter(|s| !s.is_empty()).collect();
    if entries.len() == 1
        && let Some((keyPart, locPart)) = entries[0].split_once(',')
    {
        let key = keyPart.trim().trim_start_matches('@');
        let loc = locPart.trim();
        return format!("\\cite[{loc}]{{{key}}}");
    }
    let keys: Vec<String> = entries
        .into_iter()
        .map(|part| {
            part.split(',')
                .next()
                .unwrap_or("")
                .trim()
                .trim_start_matches('@')
                .to_owned()
        })
        .filter(|k| !k.is_empty())
        .collect();
    if keys.is_empty() {
        format!("[{raw}]")
    } else {
        format!("\\cite{{{}}}", keys.join(", "))
    }
}

fn renderLatexInlines(spans: &[InlineSpan]) -> String {
    let mut out = String::new();
    for sp in spans {
        match sp {
            InlineSpan::Text(t) => out.push_str(&escapeLatex(t)),
            InlineSpan::Bold(t) => {
                let _ = write!(out, "\\textbf{{{}}}", escapeLatex(t));
            }
            InlineSpan::Italic(t) => {
                let _ = write!(out, "\\textit{{{}}}", escapeLatex(t));
            }
            InlineSpan::Code(t) => {
                let _ = write!(out, "\\texttt{{{}}}", escapeLatex(t));
            }
            InlineSpan::Strike(t) => {
                let _ = write!(out, "\\sout{{{}}}", escapeLatex(t));
            }
            InlineSpan::Cite(c) => out.push_str(&convertCiteToLatex(c)),
            InlineSpan::TrackChange(_) => {}
        }
    }
    out
}

fn buildLatexDocument(title: &str, blocks: &[BlockNode]) -> String {
    let mut out = format!(
        "\\documentclass[12pt]{{article}}\n\
         \\usepackage{{xeCJK}}\n\
         \\usepackage{{amsmath,amssymb}}\n\
         \\usepackage[normalem]{{ulem}}\n\
         \\usepackage{{hyperref}}\n\
         \\title{{{}}}\n\
         \\begin{{document}}\n\
         \\maketitle\n\n",
        escapeLatex(title)
    );
    let mut hasCitations = false;
    for blk in blocks {
        match blk {
            BlockNode::Heading(level, spans) => {
                let cmd = match level {
                    1 => "section",
                    2 => "subsection",
                    3 => "subsubsection",
                    _ => "paragraph",
                };
                if spans.iter().any(|s| matches!(s, InlineSpan::Cite(_))) {
                    hasCitations = true;
                }
                let _ = writeln!(out, "\\{cmd}{{{}}}\n", renderLatexInlines(spans));
            }
            BlockNode::Paragraph(spans) => {
                if spans.iter().any(|s| matches!(s, InlineSpan::Cite(_))) {
                    hasCitations = true;
                }
                let _ = writeln!(out, "{}\n", renderLatexInlines(spans));
            }
            BlockNode::Blockquote(paras) => {
                out.push_str("\\begin{quote}\n");
                for p in paras {
                    if p.iter().any(|s| matches!(s, InlineSpan::Cite(_))) {
                        hasCitations = true;
                    }
                    let _ = writeln!(out, "{}\n", renderLatexInlines(p));
                }
                out.push_str("\\end{quote}\n\n");
            }
            BlockNode::BulletList(items) => {
                out.push_str("\\begin{itemize}\n");
                for it in items {
                    let _ = writeln!(out, "  \\item {}", renderLatexInlines(it));
                }
                out.push_str("\\end{itemize}\n\n");
            }
            BlockNode::OrderedList(items) => {
                out.push_str("\\begin{enumerate}\n");
                for it in items {
                    let _ = writeln!(out, "  \\item {}", renderLatexInlines(it));
                }
                out.push_str("\\end{enumerate}\n\n");
            }
            BlockNode::CodeBlock(code) => {
                let _ = writeln!(out, "\\begin{{verbatim}}\n{code}\n\\end{{verbatim}}\n");
            }
            BlockNode::Table(headers, rows) => {
                let cols = "l".repeat(headers.len().max(1));
                let _ = writeln!(out, "\\begin{{tabular}}{{{cols}}}\n\\hline");
                let _ = writeln!(
                    out,
                    "{} \\\\",
                    headers.iter().map(|h| escapeLatex(h)).collect::<Vec<_>>().join(" & ")
                );
                out.push_str("\\hline\n");
                for r in rows {
                    let rowCells: Vec<String> = (0..headers.len())
                        .map(|c| escapeLatex(r.get(c).map(String::as_str).unwrap_or("")))
                        .collect();
                    let _ = writeln!(out, "{} \\\\", rowCells.join(" & "));
                }
                out.push_str("\\hline\n\\end{tabular}\n\n");
            }
            BlockNode::ThematicBreak => out.push_str("\\medskip\\hrule\\medskip\n\n"),
        }
    }
    if hasCitations {
        out.push_str("\\bibliographystyle{plain}\n\\bibliography{../literature/references}\n\n");
    }
    out.push_str("\\end{document}\n");
    out
}

fn flattenInlinesPlain(spans: &[InlineSpan]) -> String {
    let mut out = String::new();
    for sp in spans {
        match sp {
            InlineSpan::Text(t)
            | InlineSpan::Bold(t)
            | InlineSpan::Italic(t)
            | InlineSpan::Code(t)
            | InlineSpan::Strike(t) => out.push_str(t),
            InlineSpan::Cite(c) => out.push_str(&formatCitationReadable(c)),
            InlineSpan::TrackChange(_) => {}
        }
    }
    out
}

fn buildPlainText(blocks: &[BlockNode]) -> String {
    let mut out = String::new();
    for blk in blocks {
        match blk {
            BlockNode::Heading(_, spans) => {
                out.push_str(&flattenInlinesPlain(spans));
                out.push_str("\n\n");
            }
            BlockNode::Paragraph(spans) => {
                out.push_str(&flattenInlinesPlain(spans));
                out.push_str("\n\n");
            }
            BlockNode::Blockquote(paras) => {
                for p in paras {
                    let _ = writeln!(out, "  {}", flattenInlinesPlain(p));
                }
                out.push('\n');
            }
            BlockNode::BulletList(items) => {
                for it in items {
                    let _ = writeln!(out, "- {}", flattenInlinesPlain(it));
                }
                out.push('\n');
            }
            BlockNode::OrderedList(items) => {
                for (idx, it) in items.iter().enumerate() {
                    let _ = writeln!(out, "{}. {}", idx + 1, flattenInlinesPlain(it));
                }
                out.push('\n');
            }
            BlockNode::CodeBlock(code) => {
                out.push_str(code);
                out.push_str("\n\n");
            }
            BlockNode::Table(headers, rows) => {
                out.push_str(&headers.join("\t"));
                out.push('\n');
                for row in rows {
                    out.push_str(&row.join("\t"));
                    out.push('\n');
                }
                out.push('\n');
            }
            BlockNode::ThematicBreak => out.push_str("---\n\n"),
        }
    }
    out
}

pub fn sanitizeDownloadStem(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '-'
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .trim_matches('.')
        .chars()
        .take(80)
        .collect();
    if clean.is_empty() {
        "manuscript".to_owned()
    } else {
        clean
    }
}

/// 统一原位保存编码入口（纯文本或壳层保留的 `.docx`/`.odt`/`.rtf`/`.html`/`.doc`）。
pub fn saveNativeManuscriptBytes(
    originalBytes: Option<&[u8]>,
    ext: &str,
    title: &str,
    markdown: &str,
) -> ScienceResult<Vec<u8>> {
    let lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if isDirectTextManuscriptExtension(&lower) {
        return Ok(markdown.as_bytes().to_vec());
    }
    if let Some(orig) = originalBytes {
        let blockers = inspectNativeRoundtripBlockers(orig, &lower)?;
        if !blockers.is_empty() {
            return Err(ScienceError::conflict(
                "LOSSY_ROUNDTRIP_BLOCKED",
                format!(
                    "原稿包含{}，原位保存会丢失这些原生内容，请另存为 .md 或 .docx 副本",
                    blockers.join("、")
                ),
            ));
        }
    }
    match lower.as_str() {
        "docx" => {
            Ok(patchDocxWithMarkdown(originalBytes, markdown, &[], true, true)?.bytes)
        }
        "docm" => {
            Ok(patchDocxWithMarkdown(originalBytes, markdown, &[], true, false)?.bytes)
        }
        "odt" => {
            if let Some(orig) = originalBytes {
                patchOdtWithMarkdown(orig, markdown)
            } else {
                Err(ScienceError::bad("缺少现有 ODT 归档，无法新建空白 ODT"))
            }
        }
        "rtf" => {
            let (_, body) = splitFrontmatter(markdown);
            let blocks = parseMarkdownBlocks(body);
            Ok(buildRtfDocument(&blocks, true).into_bytes())
        }
        "html" | "htm" | "xhtml" => {
            Ok(patchHtmlWithMarkdown(originalBytes, title, markdown, false))
        }
        "doc" => {
            let variant = originalBytes.map(detectDocVariant).unwrap_or(DocVariant::HtmlWord);
            match variant {
                DocVariant::DocxZip => {
                    Ok(patchDocxWithMarkdown(originalBytes, markdown, &[], true, false)?.bytes)
                }
                DocVariant::Rtf => {
                    let (_, body) = splitFrontmatter(markdown);
                    let blocks = parseMarkdownBlocks(body);
                    Ok(buildRtfDocument(&blocks, true).into_bytes())
                }
                DocVariant::HtmlWord | DocVariant::Ole2Binary => {
                    Ok(patchHtmlWithMarkdown(originalBytes, title, markdown, true))
                }
            }
        }
        _ => Err(ScienceError::bad(format!("暂不支持原位保存 .{lower} 格式"))),
    }
}

/// 统一导出入口：支持 8 种格式（含 `docxTrackChanges` 修订追踪版 Word）。
pub fn exportManuscriptDocument(
    title: &str,
    stem: &str,
    rawContent: &str,
    format: &str,
    originalDocx: Option<&[u8]>,
    trackChanges: &[TrackChangeItem],
) -> ScienceResult<ExportedDocument> {
    let fmt = format.trim().to_ascii_lowercase();
    let (fmOpt, body) = splitFrontmatter(rawContent);
    let fmTitle = fmOpt
        .and_then(|y| serde_yaml_ng::from_str::<serde_json::Value>(y).ok())
        .and_then(|v| v.get("title").and_then(serde_json::Value::as_str).map(str::to_owned));
    let resolvedTitle = fmTitle
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| if title.trim().is_empty() { stem.to_owned() } else { title.trim().to_owned() });
    let safeStem = sanitizeDownloadStem(stem);

    match fmt.as_str() {
        "md" => Ok(ExportedDocument {
            filename: format!("{safeStem}.md"),
            mimeType: "text/markdown; charset=utf-8",
            bytes: rawContent.as_bytes().to_vec(),
            appliedTrackChanges: 0,
        }),
        "txt" => {
            let blocks = parseMarkdownBlocks(body);
            Ok(ExportedDocument {
                filename: format!("{safeStem}.txt"),
                mimeType: "text/plain; charset=utf-8",
                bytes: buildPlainText(&blocks).into_bytes(),
                appliedTrackChanges: 0,
            })
        }
        "html" => {
            let blocks = parseMarkdownBlocks(body);
            Ok(ExportedDocument {
                filename: format!("{safeStem}.html"),
                mimeType: "text/html; charset=utf-8",
                bytes: buildHtmlDocument(&resolvedTitle, &blocks, false, false).into_bytes(),
                appliedTrackChanges: 0,
            })
        }
        "doc" => {
            let blocks = parseMarkdownBlocks(body);
            let mut bytes = vec![0xEF, 0xBB, 0xBF];
            bytes.extend_from_slice(
                buildHtmlDocument(&resolvedTitle, &blocks, true, false).as_bytes(),
            );
            Ok(ExportedDocument {
                filename: format!("{safeStem}.doc"),
                mimeType: "application/msword",
                bytes,
                appliedTrackChanges: 0,
            })
        }
        "docx" => {
            let report = patchDocxWithMarkdown(originalDocx, rawContent, &[], false, true)?;
            Ok(ExportedDocument {
                filename: format!("{safeStem}.docx"),
                mimeType: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                bytes: report.bytes,
                appliedTrackChanges: 0,
            })
        }
        "docxtrackchanges" => {
            let report = patchDocxWithMarkdown(originalDocx, rawContent, trackChanges, false, true)?;
            Ok(ExportedDocument {
                filename: format!("{safeStem}-修订版.docx"),
                mimeType: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                bytes: report.bytes,
                appliedTrackChanges: report.appliedCount,
            })
        }
        "rtf" => {
            let blocks = parseMarkdownBlocks(body);
            Ok(ExportedDocument {
                filename: format!("{safeStem}.rtf"),
                mimeType: "application/rtf",
                bytes: buildRtfDocument(&blocks, false).into_bytes(),
                appliedTrackChanges: 0,
            })
        }
        "tex" => {
            let blocks = parseMarkdownBlocks(body);
            Ok(ExportedDocument {
                filename: format!("{safeStem}.tex"),
                mimeType: "application/x-tex",
                bytes: buildLatexDocument(&resolvedTitle, &blocks).into_bytes(),
                appliedTrackChanges: 0,
            })
        }
        _ => Err(ScienceError::bad("不支持的文稿导出格式")),
    }
}
