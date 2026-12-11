//! Word 兼容格式编解码、`.doc` 变体嗅探、编码探测与 `.docm` 宏剥离（`docs/codaDocsWordDesign.md` §1.1、§2）。
//!
//! 统一承接原 `codaScience::manuscriptFormat` 的通用资产：
//! - UTF-8 / UTF-16LE / UTF-16BE / GB18030 文本解码；
//! - `.doc` 四种变体嗅探（`DocxZip` / `Rtf` / `HtmlWord` / `Ole2Binary`）；
//! - `.rtf`、`.odt`、HTML-Word 解析为 `WordDocumentIr` 与 Markdown；
//! - 旧版 OLE2 `.doc` 经 `codaDocs::container::CfbfPackage` 只读抽取（并支持升级为 `.docx`）；
//! - `.docm → .docx` 宏剥离（删除 `vbaProject.bin` / `vbaData.xml` 并重写 `[Content_Types].xml` 与 `.rels`）。

use crate::{
    container::{PatchPlan, ZipPackage},
    error::DocError,
    ooxml::opc::{ContentTypes, Relationships, relsPathForPart, resolveOpcTarget, validateSafeXml},
    word::{
        docxReader::decodeGeneralEntity,
        ir::{
            BlockId, PageSetup, ParagraphIndent, ParagraphSpacing, RunStyle, TextAlign,
            WordBlock, WordDocumentIr, WordInline, WordTableCell, WordTableRow, docIrToMarkdown,
        },
        styles::attrVal,
    },
};
use quick_xml::{Reader, events::Event};
use std::{
    collections::{BTreeMap, HashMap},
    io::{Cursor, Read},
};

pub const maxCompatWordBytes: usize = 40 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocVariant {
    HtmlWord,
    Rtf,
    DocxZip,
    Ole2Binary,
}

/// 严格解码文本字节：支持 UTF-16LE/BE（带 BOM）、UTF-8（可选 BOM）与 GB18030 回退，拒绝 NUL 字节。
pub fn decodeTextWithGbFallback(bytes: &[u8]) -> Result<String, DocError> {
    if bytes.len() > maxCompatWordBytes {
        return Err(DocError::bad("文档大小超过 40 MB 上限"));
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let (decoded, _, hadErr) = encoding_rs::UTF_16LE.decode(&bytes[2..]);
        if !hadErr && !decoded.contains('\0') {
            return Ok(decoded.into_owned());
        }
        return Err(DocError::bad("UTF-16LE 文本编码无效"));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (decoded, _, hadErr) = encoding_rs::UTF_16BE.decode(&bytes[2..]);
        if !hadErr && !decoded.contains('\0') {
            return Ok(decoded.into_owned());
        }
        return Err(DocError::bad("UTF-16BE 文本编码无效"));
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
    Err(DocError::bad(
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

/// 嗅探 `.doc` 真实底层格式：ZIP（误命名 DOCX）、RTF、HTML-Word 或传统 OLE2 二进制。
pub fn detectDocVariant(bytes: &[u8]) -> DocVariant {
    if bytes.starts_with(b"PK\x03\x04") {
        return DocVariant::DocxZip;
    }
    if stripLeadingBomAndWs(bytes).starts_with(b"{\\rtf") {
        return DocVariant::Rtf;
    }
    if looksLikeHtmlOrXmlDoc(bytes) {
        return DocVariant::HtmlWord;
    }
    DocVariant::Ole2Binary
}

/// `.docm`/`.dotx` → `.docx` 宏剥离与主部件类型规范化：
/// 删除 `vbaProject.bin` / `vbaData.xml` / `vbaProjectSignature.bin` / `vbaProject.bin.rels` 等宏部件，
/// 清理 `[Content_Types].xml` 中的宏覆盖与 `vbaProject` 默认类型并重写主部件为标准 `document`，
/// 同时清理主文档 `.rels` 中的所有宏关系。
pub fn stripDocmMacros(bytes: &[u8]) -> Result<Vec<u8>, DocError> {
    let mut pkg = ZipPackage::open(Cursor::new(bytes))?;
    let mut plan = PatchPlan::new();

    // 按 _rels/.rels 解析真实主文档路径（不写死 word/document.xml）
    let mainDocPath = pkg
        .readEntry("_rels/.rels")?
        .and_then(|b| Relationships::parse(&b).ok())
        .and_then(|rels| {
            rels.items
                .into_iter()
                .find(|r| {
                    !r.external
                        && (r.relType.ends_with("/officeDocument")
                            || r.relType.contains("officeDocument"))
                })
                .and_then(|r| resolveOpcTarget("", &r.target).ok())
        })
        .unwrap_or_else(|| "word/document.xml".to_owned());

    let toRemove: Vec<String> = pkg
        .entries()
        .iter()
        .filter(|entry| {
            let lower = entry.originalName.to_ascii_lowercase();
            lower.contains("vbaproject")
                || lower.contains("vbadata")
                || lower.contains("vbasignature")
                || (lower.ends_with(".bin") && lower.contains("vba"))
        })
        .map(|entry| entry.originalName.clone())
        .collect();
    for name in &toRemove {
        plan.removePart(name)?;
    }

    // 重写 [Content_Types].xml（大小写不敏感匹配 macroEnabled / template，删除所有已移除部件的 Override 及 bin vbaProject Default）
    if let Some(ctBytes) = pkg.readEntry("[Content_Types].xml")? {
        let mut ct = ContentTypes::parse(&ctBytes)?;
        for name in &toRemove {
            ct.removeOverride(name);
        }
        ct.defaults.retain(|ext, contentType| {
            !(ext.eq_ignore_ascii_case("bin")
                && contentType.to_ascii_lowercase().contains("vbaproject"))
        });
        for (_partName, contentType) in ct.overrides.values_mut() {
            let low = contentType.to_ascii_lowercase();
            let isMacroOrTemplate = (low.contains("wordprocessingml")
                && (low.contains("macroenabled") || low.contains("template")))
                || low.contains("ms-word.document.macroenabled")
                || low.contains("ms-word.template.macroenabled");
            if isMacroOrTemplate {
                *contentType =
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"
                        .to_owned();
            }
        }
        plan.setPart("[Content_Types].xml", ct.toXmlBytes())?;
    }

    // 清理真实主文档 .rels 中的 vbaProject / vbaData 关系
    let docRelsPath = relsPathForPart(&mainDocPath);
    if let Some(relsBytes) = pkg.readEntry(&docRelsPath)? {
        let mut rels = Relationships::parse(&relsBytes)?;
        let removedLower: std::collections::BTreeSet<String> = toRemove
            .iter()
            .map(|n| n.to_ascii_lowercase())
            .collect();
        let removeIds: Vec<String> = rels
            .items
            .iter()
            .filter(|r| {
                let lowType = r.relType.to_ascii_lowercase();
                let lowTarget = r.target.to_ascii_lowercase();
                if lowType.contains("vbaproject")
                    || lowType.contains("vbadata")
                    || lowTarget.contains("vbaproject")
                    || lowTarget.contains("vbadata")
                {
                    return true;
                }
                if !r.external
                    && let Ok(resolved) = resolveOpcTarget(&mainDocPath, &r.target)
                    && removedLower.contains(&resolved.to_ascii_lowercase())
                {
                    return true;
                }
                false
            })
            .map(|r| r.id.clone())
            .collect();
        for id in removeIds {
            rels.removeById(&id);
        }
        plan.setPart(&docRelsPath, rels.toXmlBytes())?;
    }

    let cursor = pkg.writePatchedTo(&plan, Cursor::new(Vec::new()))?;
    Ok(cursor.into_inner())
}

// ---------------------------------------------------------------------------
// RTF 解析（含代码页、GB18030、UTF-16 代理对与 \ucN 跳过）
// ---------------------------------------------------------------------------

fn rtfCodepageEncoding(cpg: u32) -> Option<&'static encoding_rs::Encoding> {
    match cpg {
        936 | 54936 => Some(encoding_rs::GB18030),
        950 => Some(encoding_rs::BIG5),
        932 => Some(encoding_rs::SHIFT_JIS),
        949 => Some(encoding_rs::EUC_KR),
        1250 => Some(encoding_rs::WINDOWS_1250),
        1251 => Some(encoding_rs::WINDOWS_1251),
        1252 => Some(encoding_rs::WINDOWS_1252),
        1253 => Some(encoding_rs::WINDOWS_1253),
        1254 => Some(encoding_rs::WINDOWS_1254),
        1255 => Some(encoding_rs::WINDOWS_1255),
        1256 => Some(encoding_rs::WINDOWS_1256),
        1257 => Some(encoding_rs::WINDOWS_1257),
        1258 => Some(encoding_rs::WINDOWS_1258),
        65001 => Some(encoding_rs::UTF_8),
        _ => None,
    }
}

fn rtfCharsetToCodepage(fcharset: i32) -> Option<u32> {
    match fcharset {
        0 => Some(1252),
        128 => Some(932),
        129 => Some(949),
        134 => Some(936),
        136 => Some(950),
        161 => Some(1253),
        162 => Some(1254),
        177 => Some(1255),
        178 => Some(1256),
        186 => Some(1257),
        204 => Some(1251),
        238 => Some(1250),
        _ => None,
    }
}

pub struct RtfParseReport {
    pub ir: WordDocumentIr,
    pub hadUnpairedSurrogate: bool,
    pub hadLossyCodepage: bool,
}

/// 将 RTF 字节流解析为 `WordDocumentIr`（同步跟踪代理对与代码页无损状态）。
pub fn parseRtfToIrTracked(bytes: &[u8]) -> Result<RtfParseReport, DocError> {
    if bytes.len() > maxCompatWordBytes {
        return Err(DocError::bad("RTF 文件大小超过 40 MB 上限"));
    }
    let text = String::from_utf8_lossy(bytes);
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut i = 0usize;

    #[derive(Clone)]
    struct RtfState {
        bold: bool,
        italic: bool,
        underline: bool,
        fs: u16,
        uc: usize,
        fontId: i32,
        inFontTbl: bool,
        skip: bool,
    }

    let mut stack = vec![RtfState {
        bold: false,
        italic: false,
        underline: false,
        fs: 24,
        uc: 1,
        fontId: 0,
        inFontTbl: false,
        skip: false,
    }];
    let mut blocks: Vec<WordBlock> = Vec::new();
    let mut curInlines: Vec<WordInline> = Vec::new();
    let mut curText = String::new();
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

    let flushRun = |curText: &mut String, curInlines: &mut Vec<WordInline>, st: &RtfState| {
        if curText.is_empty() {
            return;
        }
        let text = std::mem::take(curText);
        let style = RunStyle {
            bold: if st.bold { Some(true) } else { None },
            italic: if st.italic { Some(true) } else { None },
            underline: if st.underline { Some(true) } else { None },
            fontSizeHalfPt: if st.fs != 24 { Some(st.fs as u32) } else { None },
            ..RunStyle::default()
        };
        curInlines.push(WordInline::Run { text, style });
    };

    let flushHex = |hexBuf: &mut Vec<u8>,
                    curText: &mut String,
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
                curText.push_str(&decoded);
            } else {
                if hasNonAscii {
                    *hadLossyCodepage = true;
                }
                let (decoded, _, _) = encoding_rs::WINDOWS_1252.decode(&raw);
                curText.push_str(&decoded);
            }
        } else if let Ok(s) = std::str::from_utf8(&raw) {
            curText.push_str(s);
        } else {
            *hadLossyCodepage = true;
            let (decoded, _, _) = encoding_rs::GB18030.decode(&raw);
            curText.push_str(&decoded);
        }
    };

    let flushPara = |curText: &mut String,
                     curInlines: &mut Vec<WordInline>,
                     st: &RtfState,
                     blocks: &mut Vec<WordBlock>,
                     paraStartBold: &mut bool,
                     paraStartFs: &mut u16| {
        flushRun(curText, curInlines, st);
        let inlines = std::mem::take(curInlines);
        let hasText = inlines.iter().any(|inl| match inl {
            WordInline::Run { text, .. } => !text.trim().is_empty(),
            _ => true,
        });
        if hasText {
            let headingLevel = if *paraStartFs >= 34 && *paraStartBold {
                Some(1)
            } else if *paraStartFs >= 28 && *paraStartBold {
                Some(2)
            } else {
                None
            };
            let idx = blocks.len();
            blocks.push(WordBlock::Paragraph {
                id: BlockId(format!("o:{idx}")),
                styleId: None,
                headingLevel,
                listInfo: None,
                align: TextAlign::Left,
                indent: ParagraphIndent::default(),
                spacing: ParagraphSpacing::default(),
                sectionBreak: false,
                inlines,
            });
        }
        *paraStartBold = false;
        *paraStartFs = 24;
    };

    while i < len {
        let ch = chars[i];
        let activeFontId = stack.last().map(|s| s.fontId).unwrap_or(0);
        match ch {
            '{' => {
                if pendingHighSurrogate.take().is_some() {
                    hadUnpairedSurrogate = true;
                }
                let top = stack.last().cloned().unwrap();
                flushHex(
                    &mut hexBuf,
                    &mut curText,
                    top.skip,
                    activeFontId,
                    &fontCpgMap,
                    declaredCpg,
                    hadUnsupportedCharset,
                    hasPerFontCpg,
                    &mut hadLossyCodepage,
                );
                flushRun(&mut curText, &mut curInlines, &top);
                stack.push(top);
                pendingIgnorable = false;
                i += 1;
            }
            '}' => {
                if pendingHighSurrogate.take().is_some() {
                    hadUnpairedSurrogate = true;
                }
                let top = stack.last().cloned().unwrap();
                flushHex(
                    &mut hexBuf,
                    &mut curText,
                    top.skip,
                    activeFontId,
                    &fontCpgMap,
                    declaredCpg,
                    hadUnsupportedCharset,
                    hasPerFontCpg,
                    &mut hadLossyCodepage,
                );
                flushRun(&mut curText, &mut curInlines, &top);
                if top.inFontTbl {
                    currentFontEntryId = None;
                }
                if stack.len() > 1 {
                    stack.pop();
                }
                pendingIgnorable = false;
                i += 1;
            }
            '\r' | '\n' => i += 1,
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
                        if pendingHighSurrogate.take().is_some() {
                            hadUnpairedSurrogate = true;
                        }
                        flushHex(
                            &mut hexBuf,
                            &mut curText,
                            skipNow,
                            activeFontId,
                            &fontCpgMap,
                            declaredCpg,
                            hadUnsupportedCharset,
                            hasPerFontCpg,
                            &mut hadLossyCodepage,
                        );
                        if !skipNow {
                            curText.push(next);
                        }
                        i += 1;
                    }
                    '~' => {
                        if !skipNow {
                            curText.push(' ');
                        }
                        i += 1;
                    }
                    '\'' => {
                        if pendingHighSurrogate.take().is_some() {
                            hadUnpairedSurrogate = true;
                        }
                        if i + 2 < len {
                            let h1 = chars[i + 1].to_digit(16);
                            let h2 = chars[i + 2].to_digit(16);
                            if let (Some(a), Some(b)) = (h1, h2) {
                                hexBuf.push(((a << 4) | b) as u8);
                                i += 3;
                                continue;
                            }
                        }
                        i += 1;
                    }
                    '\r' | '\n' => {
                        let st = stack.last().cloned().unwrap();
                        flushHex(
                            &mut hexBuf,
                            &mut curText,
                            skipNow,
                            activeFontId,
                            &fontCpgMap,
                            declaredCpg,
                            hadUnsupportedCharset,
                            hasPerFontCpg,
                            &mut hadLossyCodepage,
                        );
                        flushPara(
                            &mut curText,
                            &mut curInlines,
                            &st,
                            &mut blocks,
                            &mut paraStartBold,
                            &mut paraStartFs,
                        );
                        i += 1;
                    }
                    c if c.is_ascii_alphabetic() => {
                        let startWord = i;
                        while i < len && chars[i].is_ascii_alphabetic() {
                            i += 1;
                        }
                        let word: String = chars[startWord..i].iter().collect();
                        let mut sign = 1i32;
                        if i < len && chars[i] == '-' {
                            sign = -1;
                            i += 1;
                        }
                        let startNum = i;
                        while i < len && chars[i].is_ascii_digit() {
                            i += 1;
                        }
                        let param: Option<i32> = if i > startNum {
                            chars[startNum..i]
                                .iter()
                                .collect::<String>()
                                .parse::<i32>()
                                .ok()
                                .map(|n| n.saturating_mul(sign))
                        } else {
                            None
                        };
                        if i < len && chars[i] == ' ' {
                            i += 1;
                        }

                        if word != "u" && pendingHighSurrogate.take().is_some() {
                            hadUnpairedSurrogate = true;
                        }
                        flushHex(
                            &mut hexBuf,
                            &mut curText,
                            skipNow,
                            activeFontId,
                            &fontCpgMap,
                            declaredCpg,
                            hadUnsupportedCharset,
                            hasPerFontCpg,
                            &mut hadLossyCodepage,
                        );

                        if pendingIgnorable {
                            if let Some(st) = stack.last_mut() {
                                st.skip = true;
                            }
                            pendingIgnorable = false;
                            continue;
                        }

                        match word.as_str() {
                            "fonttbl" => {
                                if let Some(st) = stack.last_mut() {
                                    st.skip = true;
                                    st.inFontTbl = true;
                                }
                            }
                            "colortbl" | "stylesheet" | "info" | "pict" | "object" | "header"
                            | "footer" | "headerl" | "headerr" | "headerf" | "footerl"
                            | "footerr" | "footerf" | "fldinst" | "listtable"
                            | "listoverridetable" => {
                                if let Some(st) = stack.last_mut() {
                                    st.skip = true;
                                }
                            }
                            "ansicpg" => {
                                if let Some(p) = param
                                    && p > 0
                                {
                                    declaredCpg = Some(p as u32);
                                }
                            }
                            "f" => {
                                if let Some(fid) = param {
                                    if stack.last().is_some_and(|s| s.inFontTbl) {
                                        currentFontEntryId = Some(fid);
                                    } else if let Some(st) = stack.last_mut() {
                                        st.fontId = fid;
                                    }
                                }
                            }
                            "fcharset" => {
                                if stack.last().is_some_and(|s| s.inFontTbl)
                                    && let (Some(fid), Some(cs)) = (currentFontEntryId, param)
                                {
                                    if let Some(cpg) = rtfCharsetToCodepage(cs) {
                                        fontCpgMap.insert(fid, cpg);
                                    } else {
                                        hadUnsupportedCharset = true;
                                    }
                                }
                            }
                            "cpg" => {
                                if stack.last().is_some_and(|s| s.inFontTbl)
                                    && let (Some(fid), Some(p)) = (currentFontEntryId, param)
                                    && p > 0
                                {
                                    fontCpgMap.insert(fid, p as u32);
                                    hasPerFontCpg = true;
                                }
                            }
                            "uc" => {
                                if let (Some(st), Some(p)) = (stack.last_mut(), param) {
                                    st.uc = p.clamp(0, 8) as usize;
                                }
                            }
                            "u" => {
                                if let Some(rawCode) = param {
                                    let unit = (rawCode as i64).rem_euclid(65536) as u16;
                                    if !skipNow {
                                        if (0xD800..=0xDBFF).contains(&unit) {
                                            if pendingHighSurrogate.is_some() {
                                                hadUnpairedSurrogate = true;
                                            }
                                            pendingHighSurrogate = Some(unit);
                                        } else if (0xDC00..=0xDFFF).contains(&unit) {
                                            if let Some(hi) = pendingHighSurrogate.take() {
                                                let cp = 0x10000
                                                    + (((hi as u32 - 0xD800) << 10)
                                                        | (unit as u32 - 0xDC00));
                                                if let Some(ch) = char::from_u32(cp) {
                                                    curText.push(ch);
                                                }
                                            } else {
                                                hadUnpairedSurrogate = true;
                                            }
                                        } else {
                                            if pendingHighSurrogate.take().is_some() {
                                                hadUnpairedSurrogate = true;
                                            }
                                            if let Some(ch) = char::from_u32(unit as u32) {
                                                curText.push(ch);
                                            }
                                        }
                                    }
                                    // 跳过 \ucN 个回退字符
                                    let mut toSkip = stack.last().map(|s| s.uc).unwrap_or(1);
                                    while toSkip > 0 && i < len {
                                        if chars[i] == '\\' && i + 3 < len && chars[i + 1] == '\'' {
                                            i += 4;
                                        } else if chars[i] == '{' || chars[i] == '}' {
                                            break;
                                        } else {
                                            i += 1;
                                        }
                                        toSkip -= 1;
                                    }
                                }
                            }
                            "b" => {
                                let prev = stack.last().cloned().unwrap();
                                flushRun(&mut curText, &mut curInlines, &prev);
                                if let Some(st) = stack.last_mut() {
                                    st.bold = param != Some(0);
                                    if curText.is_empty() && curInlines.is_empty() {
                                        paraStartBold = st.bold;
                                    }
                                }
                            }
                            "i" => {
                                let prev = stack.last().cloned().unwrap();
                                flushRun(&mut curText, &mut curInlines, &prev);
                                if let Some(st) = stack.last_mut() {
                                    st.italic = param != Some(0);
                                }
                            }
                            "ul" => {
                                let prev = stack.last().cloned().unwrap();
                                flushRun(&mut curText, &mut curInlines, &prev);
                                if let Some(st) = stack.last_mut() {
                                    st.underline = param != Some(0);
                                }
                            }
                            "ulnone" => {
                                let prev = stack.last().cloned().unwrap();
                                flushRun(&mut curText, &mut curInlines, &prev);
                                if let Some(st) = stack.last_mut() {
                                    st.underline = false;
                                }
                            }
                            "fs" => {
                                let prev = stack.last().cloned().unwrap();
                                flushRun(&mut curText, &mut curInlines, &prev);
                                if let (Some(st), Some(p)) = (stack.last_mut(), param)
                                    && p > 0
                                {
                                    st.fs = (p as u16).clamp(8, 160);
                                    if curText.is_empty() && curInlines.is_empty() {
                                        paraStartFs = st.fs;
                                    }
                                }
                            }
                            "pard" => {
                                let prev = stack.last().cloned().unwrap();
                                flushRun(&mut curText, &mut curInlines, &prev);
                                if let Some(st) = stack.last_mut() {
                                    st.bold = false;
                                    st.italic = false;
                                    st.underline = false;
                                    st.fs = 24;
                                }
                            }
                            "par" | "row" => {
                                if !skipNow {
                                    let st = stack.last().cloned().unwrap();
                                    flushPara(
                                        &mut curText,
                                        &mut curInlines,
                                        &st,
                                        &mut blocks,
                                        &mut paraStartBold,
                                        &mut paraStartFs,
                                    );
                                }
                            }
                            "line" => {
                                if !skipNow {
                                    let st = stack.last().cloned().unwrap();
                                    flushRun(&mut curText, &mut curInlines, &st);
                                    curInlines.push(WordInline::LineBreak);
                                }
                            }
                            "tab" if !skipNow => {
                                let st = stack.last().cloned().unwrap();
                                flushRun(&mut curText, &mut curInlines, &st);
                                curInlines.push(WordInline::Tab);
                            }
                            _ => {}
                        }
                    }
                    _ => i += 1,
                }
            }
            _ => {
                if pendingHighSurrogate.take().is_some() {
                    hadUnpairedSurrogate = true;
                }
                let skipNow = stack.last().is_some_and(|s| s.skip);
                flushHex(
                    &mut hexBuf,
                    &mut curText,
                    skipNow,
                    activeFontId,
                    &fontCpgMap,
                    declaredCpg,
                    hadUnsupportedCharset,
                    hasPerFontCpg,
                    &mut hadLossyCodepage,
                );
                if !skipNow {
                    if curText.is_empty()
                        && curInlines.is_empty()
                        && let Some(st) = stack.last()
                    {
                        paraStartBold = st.bold;
                        paraStartFs = st.fs;
                    }
                    curText.push(ch);
                }
                i += 1;
            }
        }
    }

    if pendingHighSurrogate.take().is_some() {
        hadUnpairedSurrogate = true;
    }
    let finalSt = stack.last().cloned().unwrap();
    flushHex(
        &mut hexBuf,
        &mut curText,
        finalSt.skip,
        finalSt.fontId,
        &fontCpgMap,
        declaredCpg,
        hadUnsupportedCharset,
        hasPerFontCpg,
        &mut hadLossyCodepage,
    );
    flushPara(
        &mut curText,
        &mut curInlines,
        &finalSt,
        &mut blocks,
        &mut paraStartBold,
        &mut paraStartFs,
    );

    Ok(RtfParseReport {
        ir: WordDocumentIr {
            pageSetup: PageSetup::default(),
            blocks,
            ..WordDocumentIr::default()
        },
        hadUnpairedSurrogate,
        hadLossyCodepage,
    })
}

pub fn parseRtfToMarkdown(bytes: &[u8]) -> Result<String, DocError> {
    let report = parseRtfToIrTracked(bytes)?;
    Ok(docIrToMarkdown(&report.ir, &BTreeMap::new()))
}

// ---------------------------------------------------------------------------
// ODT 解析（经 ZipPackage + validateSafeXml）
// ---------------------------------------------------------------------------

pub fn parseOdtToIr(bytes: &[u8]) -> Result<WordDocumentIr, DocError> {
    let mut pkg = ZipPackage::open(Cursor::new(bytes))?;
    let contentBytes = pkg
        .readEntry("content.xml")?
        .ok_or_else(|| DocError::new(400, "MALFORMED", "ODT 归档缺少 content.xml"))?;
    validateSafeXml(&contentBytes)?;
    let xml = std::str::from_utf8(&contentBytes)
        .map_err(|_| DocError::new(400, "MALFORMED", "ODT content.xml 不是有效 UTF-8"))?;

    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut blocks: Vec<WordBlock> = Vec::new();
    let mut inBody = false;
    let mut inTextPara = false;
    let mut curHeading: Option<u8> = None;
    let mut curText = String::new();
    let mut inTable = false;
    let mut curRows: Vec<WordTableRow> = Vec::new();
    let mut curCells: Vec<WordTableCell> = Vec::new();
    let mut curCellParas: Vec<WordBlock> = Vec::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    "text" => inBody = true,
                    "table" if inBody => {
                        inTable = true;
                        curRows.clear();
                    }
                    "table-row" if inTable => {
                        curCells.clear();
                    }
                    "table-cell" if inTable => {
                        curCellParas.clear();
                    }
                    "h" if inBody => {
                        inTextPara = true;
                        curHeading = attrVal(e, "outline-level")
                            .and_then(|v| v.parse::<u8>().ok())
                            .map(|n| n.clamp(1, 6))
                            .or(Some(1));
                        curText.clear();
                    }
                    "p" if inBody => {
                        inTextPara = true;
                        curHeading = None;
                        curText.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) if inTextPara => match e.local_name().as_ref() {
                "s" => {
                    let count = attrVal(e, "c")
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(1)
                        .min(64);
                    for _ in 0..count {
                        curText.push(' ');
                    }
                }
                "tab" => curText.push('\t'),
                "line-break" => curText.push('\n'),
                _ => {}
            },
            Ok(Event::Text(ref t)) if inTextPara => {
                curText.push_str(&t.xml10_content());
            }
            Ok(Event::GeneralRef(ref r)) if inTextPara => {
                if let Some(s) = decodeGeneralEntity(r) {
                    curText.push_str(&s);
                }
            }
            Ok(Event::End(ref e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    "p" | "h" if inTextPara => {
                        inTextPara = false;
                        let text = std::mem::take(&mut curText);
                        if inTable {
                            let id = BlockId(format!("o:cell:{}", curCellParas.len()));
                            curCellParas.push(WordBlock::Paragraph {
                                id,
                                styleId: None,
                                headingLevel: curHeading.take(),
                                listInfo: None,
                                align: TextAlign::Left,
                                indent: ParagraphIndent::default(),
                                spacing: ParagraphSpacing::default(),
                                sectionBreak: false,
                                inlines: if text.is_empty() {
                                    Vec::new()
                                } else {
                                    vec![WordInline::Run {
                                        text,
                                        style: RunStyle::default(),
                                    }]
                                },
                            });
                        } else if !text.trim().is_empty() {
                            let idx = blocks.len();
                            blocks.push(WordBlock::Paragraph {
                                id: BlockId(format!("o:{idx}")),
                                styleId: None,
                                headingLevel: curHeading.take(),
                                listInfo: None,
                                align: TextAlign::Left,
                                indent: ParagraphIndent::default(),
                                spacing: ParagraphSpacing::default(),
                                sectionBreak: false,
                                inlines: vec![WordInline::Run {
                                    text,
                                    style: RunStyle::default(),
                                }],
                            });
                        }
                    }
                    "table-cell" if inTable => {
                        curCells.push(WordTableCell {
                            blocks: std::mem::take(&mut curCellParas),
                            gridSpan: 1,
                            vMerge: crate::word::ir::VMergeState::None,
                            widthTwips: None,
                            shading: None,
                        });
                    }
                    "table-row" if inTable => {
                        if !curCells.is_empty() {
                            curRows.push(WordTableRow {
                                cells: std::mem::take(&mut curCells),
                                isHeader: curRows.is_empty(),
                            });
                        }
                    }
                    "table" if inTable => {
                        inTable = false;
                        if !curRows.is_empty() {
                            let idx = blocks.len();
                            blocks.push(WordBlock::Table {
                                id: BlockId(format!("o:{idx}")),
                                colWidthsTwips: Vec::new(),
                                rows: std::mem::take(&mut curRows),
                                borders: Default::default(),
                            });
                        }
                    }
                    "text" => inBody = false,
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => {
                return Err(DocError::new(400, "MALFORMED", "解析 ODT content.xml 失败"));
            }
        }
    }

    Ok(WordDocumentIr {
        pageSetup: PageSetup::default(),
        blocks,
        ..WordDocumentIr::default()
    })
}

pub fn parseOdtToMarkdown(bytes: &[u8]) -> Result<String, DocError> {
    let ir = parseOdtToIr(bytes)?;
    Ok(docIrToMarkdown(&ir, &BTreeMap::new()))
}

// ---------------------------------------------------------------------------
// HTML-Word 解析
// ---------------------------------------------------------------------------

pub fn parseHtmlToIr(html: &str) -> WordDocumentIr {
    let mut blocks: Vec<WordBlock> = Vec::new();
    let lower = html.to_ascii_lowercase();
    let bodyStart = lower
        .find("<body")
        .and_then(|pos| lower[pos..].find('>').map(|off| pos + off + 1))
        .unwrap_or(0);
    let bodyEnd = lower.rfind("</body>").unwrap_or(html.len());
    let body = &html[bodyStart.min(bodyEnd)..bodyEnd];

    // 简单稳健的块级抽取（跳过 script / style）
    let mut cleaned = stripHtmlTagBlock(body, "script");
    cleaned = stripHtmlTagBlock(&cleaned, "style");

    let mut curText = String::new();
    let mut curHeading: Option<u8> = None;
    let mut chars = cleaned.chars().peekable();

    let pushPara = |blocks: &mut Vec<WordBlock>, curText: &mut String, heading: &mut Option<u8>| {
        let decoded = decodeHtmlEntities(curText.trim());
        curText.clear();
        let h = heading.take();
        if !decoded.is_empty() {
            let idx = blocks.len();
            blocks.push(WordBlock::Paragraph {
                id: BlockId(format!("o:{idx}")),
                styleId: None,
                headingLevel: h,
                listInfo: None,
                align: TextAlign::Left,
                indent: ParagraphIndent::default(),
                spacing: ParagraphSpacing::default(),
                sectionBreak: false,
                inlines: vec![WordInline::Run {
                    text: decoded,
                    style: RunStyle::default(),
                }],
            });
        }
    };

    while let Some(ch) = chars.next() {
        if ch == '<' {
            let mut tag = String::new();
            for next in chars.by_ref() {
                if next == '>' {
                    break;
                }
                tag.push(next);
            }
            let trimmed = tag.trim();
            let isClose = trimmed.starts_with('/');
            let name = trimmed
                .trim_start_matches('/')
                .split(|c: char| c.is_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            match name.as_str() {
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    pushPara(&mut blocks, &mut curText, &mut curHeading);
                    if !isClose {
                        curHeading = name[1..].parse::<u8>().ok();
                    }
                }
                "p" | "div" | "li" | "tr" | "blockquote" | "pre" => {
                    pushPara(&mut blocks, &mut curText, &mut curHeading);
                }
                "br" => curText.push('\n'),
                _ => {}
            }
        } else {
            curText.push(ch);
        }
    }
    pushPara(&mut blocks, &mut curText, &mut curHeading);

    WordDocumentIr {
        pageSetup: PageSetup::default(),
        blocks,
        ..WordDocumentIr::default()
    }
}

fn stripHtmlTagBlock(input: &str, tag: &str) -> String {
    let openPat = format!("<{tag}");
    let closePat = format!("</{tag}>");
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    loop {
        let lower = rest.to_ascii_lowercase();
        let Some(start) = lower.find(&openPat) else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let afterLower = &lower[start..];
        if let Some(end) = afterLower.find(&closePat) {
            rest = &after[end + closePat.len()..];
        } else {
            break;
        }
    }
    out
}

fn decodeHtmlEntities(input: &str) -> String {
    input
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

// ---------------------------------------------------------------------------
// 旧版 OLE2 二进制 `.doc` 经 CFBF 只读抽取（支持升级生成 .docx）
// ---------------------------------------------------------------------------

/// 经 `cfb::CompoundFile` 读取旧版 OLE2 `.doc` 的 `WordDocument` 流并抽取只读文本块。
pub fn parseOle2DocToIr(bytes: &[u8]) -> Result<WordDocumentIr, DocError> {
    if bytes.len() > maxCompatWordBytes {
        return Err(DocError::tooLarge("旧版 .doc 文件超过 40 MB 上限"));
    }
    let mut comp = cfb::CompoundFile::open(Cursor::new(bytes))
        .map_err(|_| DocError::new(400, "MALFORMED", "OLE2 .doc 容器损坏或无法解析"))?;
    let wordDoc = readCfbfStreamBounded(&mut comp, "/WordDocument", 32 * 1024 * 1024)
        .or_else(|| readCfbfStreamBounded(&mut comp, "WordDocument", 32 * 1024 * 1024))
        .ok_or_else(|| {
            DocError::new(
                400,
                "MALFORMED",
                "旧版 .doc 文件缺少 WordDocument 数据流或已损坏",
            )
        })?;

    // 检查 FIB 加密标记（offset 0x000A flags bit 0x0100 = fEncrypted）
    if wordDoc.len() >= 12 {
        let flags = u16::from_le_bytes([wordDoc[10], wordDoc[11]]);
        if (flags & 0x0100) != 0 {
            return Err(DocError::new(
                403,
                "ENCRYPTED",
                "此旧版 .doc 文档受密码加密保护，暂不支持直接预览",
            ));
        }
    }

    // 尝试解析 FIB 中的 ccpText 与 CLX / Piece Table；若结构复杂则回退安全文本扫描
    let extractedText = extractOle2TextFromFib(&mut comp, &wordDoc)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| extractPrintableRunsFromOle2(&wordDoc));

    let mut blocks = Vec::new();
    for line in extractedText.split(['\r', '\n']) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let idx = blocks.len();
        blocks.push(WordBlock::Paragraph {
            id: BlockId(format!("o:{idx}")),
            styleId: None,
            headingLevel: None,
            listInfo: None,
            align: TextAlign::Left,
            indent: ParagraphIndent::default(),
            spacing: ParagraphSpacing::default(),
            sectionBreak: false,
            inlines: vec![WordInline::Run {
                text: trimmed.to_owned(),
                style: RunStyle::default(),
            }],
        });
    }

    Ok(WordDocumentIr {
        pageSetup: PageSetup::default(),
        blocks,
        roundtripBlockers: vec!["旧版二进制 .doc 仅支持只读预览，请升级另存为 .docx 后编辑".to_owned()],
        ..WordDocumentIr::default()
    })
}

fn readCfbfStreamBounded(
    comp: &mut cfb::CompoundFile<Cursor<&[u8]>>,
    name: &str,
    limit: usize,
) -> Option<Vec<u8>> {
    let stream = comp.open_stream(name).ok()?;
    let mut buf = Vec::new();
    stream.take((limit + 1) as u64).read_to_end(&mut buf).ok()?;
    if buf.len() > limit {
        return None;
    }
    Some(buf)
}

fn extractOle2TextFromFib(
    comp: &mut cfb::CompoundFile<Cursor<&[u8]>>,
    wordDoc: &[u8],
) -> Option<String> {
    if wordDoc.len() < 0x1AA {
        return None;
    }
    let flags = u16::from_le_bytes([wordDoc[10], wordDoc[11]]);
    let tableName = if (flags & 0x0200) != 0 {
        "/1Table"
    } else {
        "/0Table"
    };
    let tableStream = readCfbfStreamBounded(comp, tableName, 16 * 1024 * 1024)?;
    // Word97+ FibRgFcLcb: fcClx @ 0x01A2, lcbClx @ 0x01A6
    let fcClx = u32::from_le_bytes(wordDoc[0x01A2..0x01A6].try_into().ok()?) as usize;
    let lcbClx = u32::from_le_bytes(wordDoc[0x01A6..0x01AA].try_into().ok()?) as usize;
    if fcClx.checked_add(lcbClx)? > tableStream.len() || lcbClx < 5 {
        return None;
    }
    let clx = &tableStream[fcClx..fcClx + lcbClx];
    // 跳过所有 Grpprl (0x01) 直至 Pcdt (0x02)
    let mut pos = 0usize;
    while pos < clx.len() {
        let clxt = clx[pos];
        pos += 1;
        if clxt == 0x01 {
            if pos + 2 > clx.len() {
                return None;
            }
            let cb = u16::from_le_bytes([clx[pos], clx[pos + 1]]) as usize;
            pos = pos.checked_add(2 + cb)?;
        } else if clxt == 0x02 {
            if pos + 4 > clx.len() {
                return None;
            }
            let lcbPcdt = u32::from_le_bytes(clx[pos..pos + 4].try_into().ok()?) as usize;
            pos += 4;
            if pos + lcbPcdt > clx.len() || lcbPcdt < 12 {
                return None;
            }
            let plcPcd = &clx[pos..pos + lcbPcdt];
            // (n + 1) * 4 + n * 8 = lcbPcdt  =>  n = (lcbPcdt - 4) / 12
            let n = (lcbPcdt.checked_sub(4)?) / 12;
            if n == 0 || n > 100_000 {
                return None;
            }
            let mut out = String::new();
            for idx in 0..n {
                let cpStart =
                    u32::from_le_bytes(plcPcd[idx * 4..idx * 4 + 4].try_into().ok()?) as usize;
                let cpEnd = u32::from_le_bytes(
                    plcPcd[(idx + 1) * 4..(idx + 1) * 4 + 4].try_into().ok()?,
                ) as usize;
                if cpEnd <= cpStart {
                    continue;
                }
                let charCount = (cpEnd - cpStart).min(1_000_000);
                let pcdOff = (n + 1) * 4 + idx * 8;
                if pcdOff + 8 > plcPcd.len() {
                    break;
                }
                let fcCompressed =
                    u32::from_le_bytes(plcPcd[pcdOff + 2..pcdOff + 6].try_into().ok()?);
                let isCompressed = (fcCompressed & 0x4000_0000) != 0;
                let fcRaw = (fcCompressed & 0x3FFF_FFFF) as usize;
                if isCompressed {
                    let byteStart = fcRaw / 2;
                    let byteEnd = byteStart.saturating_add(charCount).min(wordDoc.len());
                    if byteStart < byteEnd {
                        let (decoded, _, _) =
                            encoding_rs::WINDOWS_1252.decode(&wordDoc[byteStart..byteEnd]);
                        pushSanitizedWordText(&mut out, &decoded);
                    }
                } else {
                    let byteStart = fcRaw;
                    let byteEnd = byteStart
                        .saturating_add(charCount.saturating_mul(2))
                        .min(wordDoc.len());
                    if byteStart + 2 <= byteEnd {
                        let (decoded, _, _) =
                            encoding_rs::UTF_16LE.decode(&wordDoc[byteStart..byteEnd]);
                        pushSanitizedWordText(&mut out, &decoded);
                    }
                }
                if out.len() > 2 * 1024 * 1024 {
                    break;
                }
            }
            return Some(out);
        } else {
            break;
        }
    }
    None
}

fn pushSanitizedWordText(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '\r' | '\x0B' | '\x0C' => out.push('\n'),
            '\x07' => out.push('\t'),
            c if c < ' ' && c != '\t' && c != '\n' => {}
            c => out.push(c),
        }
    }
}

fn extractPrintableRunsFromOle2(wordDoc: &[u8]) -> String {
    let mut out = String::new();
    let mut run = String::new();
    let (chunks, _) = wordDoc.as_chunks::<2>();
    for pair in chunks {
        let code = u16::from_le_bytes(*pair);
        if let Some(ch) = char::from_u32(code as u32)
            && ((0x20..=0x7E).contains(&code)
                || (0x4E00..=0x9FFF).contains(&code)
                || (0x3000..=0x303F).contains(&code)
                || (0xFF00..=0xFFEF).contains(&code)
                || code == 0x000D
                || code == 0x000A)
        {
            if ch == '\r' {
                run.push('\n');
            } else {
                run.push(ch);
            }
        } else {
            if run.chars().count() >= 4 {
                out.push_str(&run);
                out.push('\n');
            }
            run.clear();
        }
        if out.len() > 512 * 1024 {
            break;
        }
    }
    if run.chars().count() >= 4 {
        out.push_str(&run);
    }
    out
}

/// 将 `WordDocumentIr` 渲染为最小合法 RTF 字符串（支持 Unicode `\uN?`，用于 `.rtf` 保存或导出）。
pub fn buildRtfFromIr(ir: &WordDocumentIr) -> String {
    let mut out = String::from(
        "{\\rtf1\\ansi\\ansicpg65001\\deff0{\\fonttbl{\\f0\\fnil\\fcharset134 SimSun;}}\\uc1\n",
    );
    for block in &ir.blocks {
        match block {
            WordBlock::Paragraph {
                headingLevel,
                inlines,
                ..
            } => {
                out.push_str("\\pard");
                if let Some(level) = headingLevel {
                    let fs = match level {
                        1 => 36,
                        2 => 30,
                        _ => 26,
                    };
                    out.push_str(&format!("\\b\\fs{fs} "));
                    writeRtfInlines(&mut out, inlines);
                    out.push_str("\\b0\\fs24\\par\n");
                } else {
                    out.push_str("\\fs24 ");
                    writeRtfInlines(&mut out, inlines);
                    out.push_str("\\par\n");
                }
            }
            WordBlock::PageBreak { .. } => {
                out.push_str("\\page\n");
            }
            _ => {
                let txt = crate::word::ir::blockPlainText(block);
                if !txt.trim().is_empty() {
                    out.push_str("\\pard\\fs24 ");
                    pushRtfEscaped(&mut out, &txt);
                    out.push_str("\\par\n");
                }
            }
        }
    }
    out.push('}');
    out
}

fn writeRtfInlines(out: &mut String, inlines: &[WordInline]) {
    for inl in inlines {
        match inl {
            WordInline::Run { text, style } => {
                if style.bold == Some(true) {
                    out.push_str("\\b ");
                }
                if style.italic == Some(true) {
                    out.push_str("\\i ");
                }
                pushRtfEscaped(out, text);
                if style.italic == Some(true) {
                    out.push_str("\\i0 ");
                }
                if style.bold == Some(true) {
                    out.push_str("\\b0 ");
                }
            }
            WordInline::Hyperlink { children, .. } | WordInline::RevisionIns { children, .. } => {
                writeRtfInlines(out, children);
            }
            WordInline::Tab => out.push_str("\\tab "),
            WordInline::LineBreak => out.push_str("\\line "),
            _ => {}
        }
    }
}

fn pushRtfEscaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '\n' => out.push_str("\\line "),
            c if (c as u32) < 128 => out.push(c),
            c => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    let signed = *unit as i16;
                    out.push_str(&format!("\\u{signed}?"));
                }
            }
        }
    }
}
