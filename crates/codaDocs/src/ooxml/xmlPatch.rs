//! OOXML 字节区间局部写回、跨块结构配对检查与属性三方合并（`CDC-D2`）。
//!
//! 供 Word（`w:p` / `w:tbl`）、Excel（`<row>`）、PPT（`p:sp` / `p:pic` / `p:graphicFrame`）及文档属性
//! 共用：只替换发生改动的字节区间，未触碰的注释、命名空间前缀、`mc:AlternateContent` 与未知元素逐字节保留。

use crate::error::DocError;
use quick_xml::{Reader, events::Event};
use std::collections::{BTreeMap, BTreeSet};

/// 目标容器内单个顶层可编辑块的原字节区间。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockSpan {
    pub index: usize,
    pub tagName: String,
    pub byteStart: usize,
    pub byteEnd: usize,
}

/// 跨越多个块的结构标记（如 Word 书签、批注范围、多段域代码、块级 `w:sdt`、`moveFrom` / `moveTo`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrossBlockMarker {
    pub id: String,
    pub kind: String,
    pub startTag: String,
    pub endTag: String,
    pub startBlock: usize,
    pub endBlock: usize,
}

/// 删除或拆分块导致的跨块配对冲突说明（可交给格式模块修正或降级为只读 `roundtripBlockers`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrossBlockConflict {
    pub markerId: String,
    pub kind: String,
    pub reason: String,
}

/// 单次字节区间替换指令（半开区间 `[start, end)`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ByteReplacement {
    pub start: usize,
    pub end: usize,
    pub replacement: Vec<u8>,
}

/// 扫描容器元素（如 `w:body`、`sheetData`、`p:spTree`、`cp:coreProperties`）的直接子元素字节区间。
/// 若 `targetTags` 非空，则仅记录名称在列表中的子元素（按完整标签名或局部名匹配）。
pub fn scanChildBlockSpans(
    xml: &[u8],
    containerTag: &str,
    targetTags: &[&str],
) -> Result<Vec<BlockSpan>, DocError> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().check_end_names = true;

    let mut depth = 0usize;
    let mut containerDepth: Option<usize> = None;
    let mut activeBlock: Option<(String, usize)> = None;
    let mut spans = Vec::new();
    let mut blockIndex = 0usize;

    loop {
        let posBefore = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let rawName = e.name().as_ref().to_owned();
                depth += 1;
                if containerDepth.is_none() && tagMatches(&rawName, containerTag) {
                    containerDepth = Some(depth);
                } else if let Some(cd) = containerDepth
                    && depth == cd + 1
                    && tagAllowed(&rawName, targetTags)
                {
                    let start = findTagStart(xml, posBefore);
                    activeBlock = Some((rawName, start));
                }
            }
            Ok(Event::Empty(ref e)) => {
                let rawName = e.name().as_ref().to_owned();
                if let Some(cd) = containerDepth
                    && depth == cd
                    && tagAllowed(&rawName, targetTags)
                {
                    let start = findTagStart(xml, posBefore);
                    let end = reader.buffer_position() as usize;
                    spans.push(BlockSpan {
                        index: blockIndex,
                        tagName: rawName,
                        byteStart: start,
                        byteEnd: end,
                    });
                    blockIndex += 1;
                }
            }
            Ok(Event::End(_)) => {
                let posAfter = reader.buffer_position() as usize;
                if let Some(cd) = containerDepth {
                    if depth == cd + 1
                        && let Some((tagName, byteStart)) = activeBlock.take()
                    {
                        spans.push(BlockSpan {
                            index: blockIndex,
                            tagName,
                            byteStart,
                            byteEnd: posAfter,
                        });
                        blockIndex += 1;
                    } else if depth == cd {
                        containerDepth = None;
                    }
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => {
                return Err(DocError::new(400, "MALFORMED", "扫描 XML 块区间失败"));
            }
        }
    }
    Ok(spans)
}

fn findTagStart(xml: &[u8], approxPos: usize) -> usize {
    let slice = &xml[approxPos.min(xml.len())..];
    match slice.iter().position(|&b| b == b'<') {
        Some(rel) => approxPos + rel,
        None => approxPos.min(xml.len()),
    }
}

fn tagMatches(raw: &str, expected: &str) -> bool {
    if raw == expected {
        return true;
    }
    if !expected.contains(':') {
        let local = raw.rsplit_once(':').map_or(raw, |(_, l)| l);
        return local == expected;
    }
    false
}

fn tagAllowed(raw: &str, allowed: &[&str]) -> bool {
    allowed.is_empty() || allowed.iter().any(|candidate| tagMatches(raw, candidate))
}

/// 校验拟删除的块索引集合是否会破坏已登记的跨块结构配对（起止标记只有一端被删）。
pub fn checkSafeBlockDeletion(
    markers: &[CrossBlockMarker],
    removedBlocks: &BTreeSet<usize>,
) -> Vec<CrossBlockConflict> {
    let mut conflicts = Vec::new();
    for m in markers {
        let startRemoved = removedBlocks.contains(&m.startBlock);
        let endRemoved = removedBlocks.contains(&m.endBlock);
        if startRemoved != endRemoved {
            conflicts.push(CrossBlockConflict {
                markerId: m.id.clone(),
                kind: m.kind.clone(),
                reason: format!(
                    "删除操作只移除了跨块结构 {}（{}..{}）的{}标记",
                    m.kind,
                    m.startTag,
                    m.endTag,
                    if startRemoved { "起始" } else { "结束" }
                ),
            });
        }
    }
    conflicts
}

/// 按原字节区间应用局部替换，校验区间合法且互不重叠，未修改字节逐字原样保留。
pub fn applyBytePatches(
    original: &[u8],
    patches: &[ByteReplacement],
) -> Result<Vec<u8>, DocError> {
    if patches.is_empty() {
        return Ok(original.to_vec());
    }
    let mut sorted: Vec<&ByteReplacement> = patches.iter().collect();
    sorted.sort_by_key(|p| (p.start, p.end));

    let mut prevEnd = 0usize;
    let mut outLen = original.len();
    for p in &sorted {
        if p.start > p.end || p.end > original.len() {
            return Err(DocError::bad("XML 局部写回字节区间越界"));
        }
        if p.start < prevEnd {
            return Err(DocError::bad("XML 局部写回字节区间存在重叠"));
        }
        prevEnd = p.end;
        outLen = outLen - (p.end - p.start) + p.replacement.len();
    }

    let mut out = Vec::with_capacity(outLen);
    let mut cursor = 0usize;
    for p in sorted {
        out.extend_from_slice(&original[cursor..p.start]);
        out.extend_from_slice(&p.replacement);
        cursor = p.end;
    }
    out.extend_from_slice(&original[cursor..]);
    Ok(out)
}

/// 属性三方合并：以 `(原 XML 属性列表, 解析出的基线 IR 属性, 编辑后 IR 属性)` 合并，
/// 仅修改发生变化的属性，IR 不认识的原始属性按原顺序原样保留。
pub fn mergeAttributesThreeWay(
    original: &[(String, String)],
    parsedBase: &BTreeMap<String, String>,
    edited: &BTreeMap<String, String>,
) -> Vec<(String, String)> {
    let mut result = Vec::with_capacity(original.len() + edited.len());
    let mut handled = BTreeSet::new();

    for (name, origVal) in original {
        handled.insert(name.clone());
        match (parsedBase.get(name), edited.get(name)) {
            // IR 未曾接管该属性：原样保留
            (None, None) => result.push((name.clone(), origVal.clone())),
            // IR 新增了覆盖值
            (None, Some(newVal)) => result.push((name.clone(), newVal.clone())),
            // IR 显式删除了它认识的属性
            (Some(_), None) => {}
            // IR 未改值：保留原始字面值；改了值：写新值
            (Some(baseVal), Some(newVal)) => {
                if baseVal == newVal {
                    result.push((name.clone(), origVal.clone()));
                } else {
                    result.push((name.clone(), newVal.clone()));
                }
            }
        }
    }

    // 追加原 XML 中不存在、但 edited 中新增的属性
    for (name, newVal) in edited {
        if !handled.contains(name) {
            result.push((name.clone(), newVal.clone()));
        }
    }
    result
}

/// 转义 XML 文本节点内容。
pub fn escapeXmlText(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 转义 XML 双引号属性值。
pub fn escapeXmlAttr(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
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
