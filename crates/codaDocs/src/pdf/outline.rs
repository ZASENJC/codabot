//! PDF 书签大纲（`/Outlines`）、页标签（`/PageLabels`）、文档信息（`/Info`）与内嵌附件清单（`/EmbeddedFiles`）。
//!
//! 所有对象图遍历均带循环检测与深度上限（≤ 64）与节点上限（≤ 4096），防恶意环引用。

use hayro_syntax::{
    Pdf,
    object::{Array, Dict, Name, Object, ObjectIdentifier, String as PdfString},
    xref::XRef,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const maxOutlineDepth: usize = 64;
const maxOutlineNodes: usize = 4096;
const maxEmbeddedFiles: usize = 256;

/// PDF `/Info` 文档基础元数据。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfDocInfo {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
}

/// 书签大纲节点。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfOutlineNode {
    pub title: String,
    pub page: Option<u32>,
    #[serde(default)]
    pub children: Vec<PdfOutlineNode>,
}

/// `/Outlines` 与 `/PageLabels` 汇总返回。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfOutlineResult {
    pub items: Vec<PdfOutlineNode>,
    pub pageLabels: Vec<String>,
}

/// PDF 内嵌附件元信息（只读列出名称与体积，绝不自动导出或打开）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfEmbeddedFile {
    pub name: String,
    pub sizeBytes: Option<u64>,
    pub description: Option<String>,
}

/// 解码 PDF 字符串（支持 UTF-16BE BOM、UTF-8 BOM 与 PDFDocEncoding 回退）。
pub fn decodePdfString(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let u16s: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_be_bytes(*pair))
            .collect();
        return String::from_utf16_lossy(&u16s).trim_matches('\0').to_owned();
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let u16s: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        return String::from_utf16_lossy(&u16s).trim_matches('\0').to_owned();
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&bytes[3..])
            .trim_matches('\0')
            .to_owned();
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.trim_matches('\0').to_owned();
    }
    // PDFDocEncoding / Latin-1 兜底
    bytes
        .iter()
        .map(|&b| match b {
            0x80 => '\u{2022}',
            0x81 => '\u{2020}',
            0x82 => '\u{2021}',
            0x83 => '\u{2026}',
            0x84 => '\u{2014}',
            0x85 => '\u{2013}',
            0x8A => '\u{201E}',
            0x8B => '\u{201C}',
            0x8C => '\u{201D}',
            0x8D => '\u{2018}',
            0x8E => '\u{2019}',
            0x92 => '\u{2122}',
            _ => b as char,
        })
        .collect::<String>()
        .trim_matches('\0')
        .to_owned()
}

pub fn dictString(dict: &Dict<'_>, key: &[u8]) -> Option<String> {
    let raw = dict.get::<PdfString<'_>>(key)?;
    let decoded = decodePdfString(raw.as_bytes());
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// 构建 `ObjectIdentifier -> 1-based page number` 映射表，供大纲与链接跳转解析目标页码。
pub fn buildPageIdMap(pdf: &Pdf) -> HashMap<ObjectIdentifier, u32> {
    let mut map = HashMap::new();
    for (idx, page) in pdf.pages().iter().enumerate() {
        if let Some(id) = page.raw().obj_id() {
            map.insert(id, (idx as u32) + 1);
        }
    }
    map
}

/// 从 `/Dest` 或 `/A /GoTo` 解析目标 1-based 页码。
pub fn resolveDestPage(
    dict: &Dict<'_>,
    xref: &XRef,
    pageMap: &HashMap<ObjectIdentifier, u32>,
    namedDests: &HashMap<String, u32>,
) -> Option<u32> {
    if let Some(destObj) = dict.get::<Object<'_>>(b"Dest")
        && let Some(p) = resolveDestObject(&destObj, pageMap, namedDests)
    {
        return Some(p);
    }
    if let Some(action) = dict.get::<Dict<'_>>(b"A") {
        let actionType = action
            .get::<Name<'_>>(b"S")
            .map(|n| n.as_str().to_owned())
            .unwrap_or_default();
        if actionType == "GoTo"
            && let Some(destObj) = action.get::<Object<'_>>(b"D")
        {
            return resolveDestObject(&destObj, pageMap, namedDests);
        }
    }
    let _ = xref;
    None
}

fn resolveDestObject(
    obj: &Object<'_>,
    pageMap: &HashMap<ObjectIdentifier, u32>,
    namedDests: &HashMap<String, u32>,
) -> Option<u32> {
    match obj {
        Object::Array(arr) => resolveDestArray(arr, pageMap),
        Object::String(s) => {
            let name = decodePdfString(s.as_bytes());
            namedDests.get(&name).copied()
        }
        Object::Name(n) => namedDests.get(n.as_str()).copied(),
        Object::Dict(d) => {
            if let Some(arr) = d.get::<Array<'_>>(b"D") {
                resolveDestArray(&arr, pageMap)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn resolveDestArray(arr: &Array<'_>, pageMap: &HashMap<ObjectIdentifier, u32>) -> Option<u32> {
    let mut rawIter = arr.raw_iter();
    if let Some(first) = rawIter.next() {
        match first {
            hayro_syntax::object::MaybeRef::Ref(r) => {
                let objId: ObjectIdentifier = r.into();
                if let Some(&page) = pageMap.get(&objId) {
                    return Some(page);
                }
            }
            hayro_syntax::object::MaybeRef::NotRef(Object::Number(n)) => {
                let idx = n.as_i64();
                if idx >= 0 {
                    return Some((idx as u32) + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// 提取 `/Info` 文档基础信息（优先从 `hayro-syntax` 已解析的 PDF trailer `/Info` 元数据读取）。
pub fn extractDocInfo(pdf: &Pdf) -> PdfDocInfo {
    let meta = pdf.metadata();
    let decodeOpt = |raw: &Option<Box<[u8]>>| -> Option<String> {
        raw.as_deref().and_then(|bytes| {
            let s = decodePdfString(bytes);
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_owned())
            }
        })
    };
    let mut info = PdfDocInfo {
        title: decodeOpt(&meta.title),
        author: decodeOpt(&meta.author),
        subject: decodeOpt(&meta.subject),
        keywords: decodeOpt(&meta.keywords),
        creator: decodeOpt(&meta.creator),
        producer: decodeOpt(&meta.producer),
    };
    let xref = pdf.xref();
    if let Some(root) = xref.get::<Dict<'_>>(xref.root_id())
        && let Some(infoDict) = root.get::<Dict<'_>>(b"Info")
    {
        fillDocInfo(&infoDict, &mut info);
    }
    info
}

fn fillDocInfo(dict: &Dict<'_>, out: &mut PdfDocInfo) {
    if out.title.is_none() {
        out.title = dictString(dict, b"Title");
    }
    if out.author.is_none() {
        out.author = dictString(dict, b"Author");
    }
    if out.subject.is_none() {
        out.subject = dictString(dict, b"Subject");
    }
    if out.keywords.is_none() {
        out.keywords = dictString(dict, b"Keywords");
    }
    if out.creator.is_none() {
        out.creator = dictString(dict, b"Creator");
    }
    if out.producer.is_none() {
        out.producer = dictString(dict, b"Producer");
    }
}

/// 解析 `/Names /Dests` 名称树，用于命名目的地跳转。
pub fn extractNamedDests(
    pdf: &Pdf,
    pageMap: &HashMap<ObjectIdentifier, u32>,
) -> HashMap<String, u32> {
    let mut out = HashMap::new();
    let xref = pdf.xref();
    let Some(root) = xref.get::<Dict<'_>>(xref.root_id()) else {
        return out;
    };
    if let Some(names) = root.get::<Dict<'_>>(b"Names")
        && let Some(destsTree) = names.get::<Dict<'_>>(b"Dests")
    {
        let mut visited = HashSet::new();
        walkNameTree(&destsTree, 0, &mut visited, &mut |name, val| {
            if out.len() >= maxOutlineNodes {
                return;
            }
            if let Some(page) = resolveDestObject(&val, pageMap, &HashMap::new()) {
                out.insert(name, page);
            }
        });
    }
    out
}

fn walkNameTree<'a, F>(
    node: &Dict<'a>,
    depth: usize,
    visited: &mut HashSet<ObjectIdentifier>,
    cb: &mut F,
) where
    F: FnMut(String, Object<'a>),
{
    if depth >= maxOutlineDepth {
        return;
    }
    if let Some(id) = node.obj_id()
        && !visited.insert(id)
    {
        return;
    }
    if let Some(names) = node.get::<Array<'a>>(b"Names") {
        let items: Vec<Object<'a>> = names.iter::<Object<'a>>().collect();
        for pair in items.as_chunks::<2>().0 {
            if let Object::String(k) = &pair[0] {
                cb(decodePdfString(k.as_bytes()), pair[1].clone());
            }
        }
    }
    if let Some(kids) = node.get::<Array<'a>>(b"Kids") {
        for kid in kids.iter::<Dict<'a>>() {
            walkNameTree(&kid, depth + 1, visited, cb);
        }
    }
}

/// 提取 `/Outlines` 书签树与 `/PageLabels` 页标签列表。
pub fn extractOutlineAndLabels(pdf: &Pdf) -> PdfOutlineResult {
    let xref = pdf.xref();
    let pageCount = pdf.pages().len();
    let pageMap = buildPageIdMap(pdf);
    let namedDests = extractNamedDests(pdf, &pageMap);
    let Some(root) = xref.get::<Dict<'_>>(xref.root_id()) else {
        return PdfOutlineResult {
            items: Vec::new(),
            pageLabels: (1..=pageCount).map(|i| i.to_string()).collect(),
        };
    };

    let mut items = Vec::new();
    if let Some(outlines) = root.get::<Dict<'_>>(b"Outlines")
        && let Some(first) = outlines.get::<Dict<'_>>(b"First")
    {
        let mut visited = HashSet::new();
        let mut count = 0usize;
        items = walkOutlineSiblings(&first, xref, &pageMap, &namedDests, 0, &mut visited, &mut count);
    }

    let pageLabels = extractPageLabels(&root, pageCount);
    PdfOutlineResult { items, pageLabels }
}

#[allow(clippy::too_many_arguments)]
fn walkOutlineSiblings(
    start: &Dict<'_>,
    xref: &XRef,
    pageMap: &HashMap<ObjectIdentifier, u32>,
    namedDests: &HashMap<String, u32>,
    depth: usize,
    visited: &mut HashSet<ObjectIdentifier>,
    nodeCount: &mut usize,
) -> Vec<PdfOutlineNode> {
    if depth >= maxOutlineDepth {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut current = Some(start.clone());
    while let Some(dict) = current {
        if *nodeCount >= maxOutlineNodes {
            break;
        }
        if let Some(id) = dict.obj_id()
            && !visited.insert(id)
        {
            break;
        }
        *nodeCount += 1;
        let title = dictString(&dict, b"Title").unwrap_or_else(|| "未命名书签".to_owned());
        let page = resolveDestPage(&dict, xref, pageMap, namedDests);
        let children = if let Some(firstChild) = dict.get::<Dict<'_>>(b"First") {
            walkOutlineSiblings(
                &firstChild,
                xref,
                pageMap,
                namedDests,
                depth + 1,
                visited,
                nodeCount,
            )
        } else {
            Vec::new()
        };
        out.push(PdfOutlineNode {
            title,
            page,
            children,
        });
        current = dict.get::<Dict<'_>>(b"Next");
    }
    out
}

#[derive(Clone)]
struct PageLabelRule {
    startPageIdx: usize,
    style: Option<String>,
    prefix: String,
    startNum: u32,
}

fn extractPageLabels(root: &Dict<'_>, pageCount: usize) -> Vec<String> {
    let mut rules: Vec<PageLabelRule> = Vec::new();
    if let Some(tree) = root.get::<Dict<'_>>(b"PageLabels") {
        let mut visited = HashSet::new();
        walkNumberTree(&tree, 0, &mut visited, &mut rules);
    }
    if rules.is_empty() {
        return (1..=pageCount).map(|i| i.to_string()).collect();
    }
    rules.sort_by_key(|r| r.startPageIdx);

    let mut labels = Vec::with_capacity(pageCount);
    for pageIdx in 0..pageCount {
        let activeRule = rules.iter().rfind(|r| r.startPageIdx <= pageIdx);
        if let Some(rule) = activeRule {
            let num = rule
                .startNum
                .saturating_add((pageIdx - rule.startPageIdx) as u32);
            let suffix = match rule.style.as_deref() {
                Some("D") => num.to_string(),
                Some("R") => formatRoman(num, true),
                Some("r") => formatRoman(num, false),
                Some("A") => formatAlpha(num, true),
                Some("a") => formatAlpha(num, false),
                _ => String::new(),
            };
            let label = format!("{}{}", rule.prefix, suffix);
            if label.is_empty() {
                labels.push((pageIdx + 1).to_string());
            } else {
                labels.push(label);
            }
        } else {
            labels.push((pageIdx + 1).to_string());
        }
    }
    labels
}

fn walkNumberTree(
    node: &Dict<'_>,
    depth: usize,
    visited: &mut HashSet<ObjectIdentifier>,
    rules: &mut Vec<PageLabelRule>,
) {
    if depth >= maxOutlineDepth || rules.len() >= 1024 {
        return;
    }
    if let Some(id) = node.obj_id()
        && !visited.insert(id)
    {
        return;
    }
    if let Some(nums) = node.get::<Array<'_>>(b"Nums") {
        let items: Vec<Object<'_>> = nums.iter::<Object<'_>>().collect();
        for pair in items.as_chunks::<2>().0 {
            if let (Object::Number(n), Object::Dict(d)) = (&pair[0], &pair[1]) {
                let idx = n.as_i64().max(0) as usize;
                let style = d.get::<Name<'_>>(b"S").map(|s| s.as_str().to_owned());
                let prefix = dictString(d, b"P").unwrap_or_default();
                let startNum = d.get::<i64>(b"St").unwrap_or(1).max(1) as u32;
                rules.push(PageLabelRule {
                    startPageIdx: idx,
                    style,
                    prefix,
                    startNum,
                });
            }
        }
    }
    if let Some(kids) = node.get::<Array<'_>>(b"Kids") {
        for kid in kids.iter::<Dict<'_>>() {
            walkNumberTree(&kid, depth + 1, visited, rules);
        }
    }
}

fn formatRoman(mut num: u32, upper: bool) -> String {
    if num == 0 || num > 3999 {
        return num.to_string();
    }
    const table: &[(u32, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for &(v, sym) in table {
        while num >= v {
            out.push_str(sym);
            num -= v;
        }
    }
    if upper {
        out
    } else {
        out.to_ascii_lowercase()
    }
}

fn formatAlpha(num: u32, upper: bool) -> String {
    if num == 0 {
        return String::new();
    }
    let idx = (num - 1) % 26;
    let repeat = ((num - 1) / 26) + 1;
    let base = if upper { b'A' } else { b'a' };
    let ch = (base + idx as u8) as char;
    std::iter::repeat_n(ch, (repeat as usize).min(8)).collect()
}

/// 只读列出 `/Names /EmbeddedFiles` 附件名称与体积，绝不自动导出或执行。
pub fn extractEmbeddedFiles(pdf: &Pdf) -> Vec<PdfEmbeddedFile> {
    let mut out = Vec::new();
    let xref = pdf.xref();
    let Some(root) = xref.get::<Dict<'_>>(xref.root_id()) else {
        return out;
    };
    let Some(names) = root.get::<Dict<'_>>(b"Names") else {
        return out;
    };
    let Some(embedded) = names.get::<Dict<'_>>(b"EmbeddedFiles") else {
        return out;
    };
    let mut visited = HashSet::new();
    walkNameTree(&embedded, 0, &mut visited, &mut |fallbackName, val| {
        if out.len() >= maxEmbeddedFiles {
            return;
        }
        if let Object::Dict(fileSpec) = val {
            let name = dictString(&fileSpec, b"UF")
                .or_else(|| dictString(&fileSpec, b"F"))
                .unwrap_or(fallbackName);
            let description = dictString(&fileSpec, b"Desc");
            let sizeBytes = fileSpec.get::<Dict<'_>>(b"EF").and_then(|ef| {
                ef.get::<hayro_syntax::object::Stream<'_>>(b"UF")
                    .or_else(|| ef.get::<hayro_syntax::object::Stream<'_>>(b"F"))
                    .and_then(|st| {
                        st.dict()
                            .get::<Dict<'_>>(b"Params")
                            .and_then(|p| p.get::<i64>(b"Size"))
                            .or_else(|| st.dict().get::<i64>(b"Length"))
                            .filter(|&n| n >= 0)
                            .map(|n| n as u64)
                    })
            });
            out.push(PdfEmbeddedFile {
                name,
                sizeBytes,
                description,
            });
        }
    });
    out
}
