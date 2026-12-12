//! Word 样式与编号解析 + ECMA-376 样式级联（`docs/codaDocsWordDesign.md` §3.5）。
//!
//! 级联优先级：直接格式（`rPr` / `pPr`）→ 字符样式 → 段落样式（沿 `basedOn` 递归并防环）→ 文档默认（`rPrDefault` / `pPrDefault`）。

use crate::{
    error::DocError,
    ooxml::opc::validateSafeXml,
    word::ir::{
        ListBinding, NumberingDef, NumberingLevel, ParagraphIndent, ParagraphSpacing,
        ParagraphStyleProps, RunStyle, StyleDef, StyleKind, TextAlign,
    },
};
use quick_xml::{Reader, XmlVersion, events::Event};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Default)]
pub struct StyleRegistry {
    pub styles: Vec<StyleDef>,
    pub byId: HashMap<String, usize>,
    pub defaultParagraphStyleId: Option<String>,
    pub docDefaultsRun: RunStyle,
    pub docDefaultsPara: ParagraphStyleProps,
    pub numbering: Vec<NumberingDef>,
    pub numberingById: HashMap<u32, usize>,
}

impl StyleRegistry {
    pub fn parseStylesXml(&mut self, bytes: &[u8]) -> Result<(), DocError> {
        validateSafeXml(bytes)?;
        let xml = std::str::from_utf8(bytes)
            .map_err(|_| DocError::new(400, "MALFORMED", "word/styles.xml 不是有效的 UTF-8"))?;
        let mut reader = Reader::from_str(xml);
        reader.config_mut().trim_text(false);

        let mut inDocDefaults = false;
        let mut inRPrDefault = false;
        let mut inPPrDefault = false;
        let mut curStyle: Option<StyleDef> = None;
        let mut inRPr = false;
        let mut inPPr = false;

        loop {
            match reader.read_event() {
                Ok(Event::Start(ref e)) => {
                    let local = e.local_name();
                    match local.as_ref() {
                        "docDefaults" => inDocDefaults = true,
                        "rPrDefault" if inDocDefaults => inRPrDefault = true,
                        "pPrDefault" if inDocDefaults => inPPrDefault = true,
                        "style" => {
                            let kind = match attrVal(e, "type").as_deref() {
                                Some("character") => StyleKind::Character,
                                Some("table") => StyleKind::Table,
                                Some("numbering") => StyleKind::Numbering,
                                _ => StyleKind::Paragraph,
                            };
                            let styleId = attrVal(e, "styleId").unwrap_or_default();
                            let isDefault = attrBool(e, "default").unwrap_or(false);
                            if !styleId.is_empty() {
                                curStyle = Some(StyleDef {
                                    styleId,
                                    name: String::new(),
                                    kind,
                                    basedOn: None,
                                    nextStyle: None,
                                    headingLevel: None,
                                    runStyle: RunStyle::default(),
                                    paragraphStyle: ParagraphStyleProps::default(),
                                    isDefault,
                                });
                            }
                        }
                        "rPr" => inRPr = true,
                        "pPr" => inPPr = true,
                        _ => {
                            if inRPr {
                                if let Some(st) = curStyle.as_mut() {
                                    applyRunPropTag(local.as_ref(), e, &mut st.runStyle);
                                } else if inDocDefaults && inRPrDefault {
                                    applyRunPropTag(local.as_ref(), e, &mut self.docDefaultsRun);
                                }
                            } else if inPPr {
                                if let Some(st) = curStyle.as_mut() {
                                    applyParaPropTag(local.as_ref(), e, &mut st.paragraphStyle);
                                } else if inDocDefaults && inPPrDefault {
                                    applyParaPropTag(local.as_ref(), e, &mut self.docDefaultsPara);
                                }
                            } else if let Some(st) = curStyle.as_mut() {
                                applyStyleMetaTag(local.as_ref(), e, st);
                            }
                        }
                    }
                }
                Ok(Event::Empty(ref e)) => {
                    let local = e.local_name();
                    if inRPr {
                        if let Some(st) = curStyle.as_mut() {
                            applyRunPropTag(local.as_ref(), e, &mut st.runStyle);
                        } else if inDocDefaults && inRPrDefault {
                            applyRunPropTag(local.as_ref(), e, &mut self.docDefaultsRun);
                        }
                    } else if inPPr {
                        if let Some(st) = curStyle.as_mut() {
                            applyParaPropTag(local.as_ref(), e, &mut st.paragraphStyle);
                        } else if inDocDefaults && inPPrDefault {
                            applyParaPropTag(local.as_ref(), e, &mut self.docDefaultsPara);
                        }
                    } else if let Some(st) = curStyle.as_mut() {
                        applyStyleMetaTag(local.as_ref(), e, st);
                    }
                }
                Ok(Event::End(ref e)) => {
                    let local = e.local_name();
                    match local.as_ref() {
                        "docDefaults" => {
                            inDocDefaults = false;
                            inRPrDefault = false;
                            inPPrDefault = false;
                        }
                        "rPrDefault" => inRPrDefault = false,
                        "pPrDefault" => inPPrDefault = false,
                        "rPr" => inRPr = false,
                        "pPr" => inPPr = false,
                        "style" => {
                            if let Some(mut st) = curStyle.take() {
                                if st.name.is_empty() {
                                    st.name = st.styleId.clone();
                                }
                                if st.headingLevel.is_none() {
                                    st.headingLevel = st
                                        .paragraphStyle
                                        .outlineLevel
                                        .map(|o| (o + 1).clamp(1, 6))
                                        .or_else(|| inferHeadingLevel(&st.styleId, &st.name));
                                }
                                if st.isDefault && st.kind == StyleKind::Paragraph {
                                    self.defaultParagraphStyleId = Some(st.styleId.clone());
                                }
                                let idx = self.styles.len();
                                self.byId.insert(st.styleId.clone(), idx);
                                self.styles.push(st);
                            }
                        }
                        _ => {}
                    }
                }
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(_) => {
                    return Err(DocError::new(
                        400,
                        "MALFORMED",
                        "解析 word/styles.xml 失败",
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn parseNumberingXml(&mut self, bytes: &[u8]) -> Result<(), DocError> {
        validateSafeXml(bytes)?;
        let xml = std::str::from_utf8(bytes)
            .map_err(|_| DocError::new(400, "MALFORMED", "word/numbering.xml 不是有效的 UTF-8"))?;
        let mut reader = Reader::from_str(xml);
        reader.config_mut().trim_text(false);

        let mut abstractLevels: HashMap<u32, Vec<NumberingLevel>> = HashMap::new();
        let mut curAbstractId: Option<u32> = None;
        let mut curLevel: Option<NumberingLevel> = None;
        let mut curNumId: Option<u32> = None;
        let mut numMappings: Vec<(u32, u32)> = Vec::new();

        loop {
            match reader.read_event() {
                Ok(Event::Start(ref e)) => {
                    let local = e.local_name();
                    match local.as_ref() {
                        "abstractNum" => {
                            curAbstractId = attrVal(e, "abstractNumId").and_then(|v| v.parse().ok());
                        }
                        "lvl" if curAbstractId.is_some() => {
                            if let Some(ilvl) = attrVal(e, "ilvl").and_then(|v| v.parse::<u8>().ok()) {
                                curLevel = Some(NumberingLevel {
                                    ilvl,
                                    numFmt: "decimal".to_owned(),
                                    levelText: String::new(),
                                    start: 1,
                                });
                            }
                        }
                        "num" => {
                            curNumId = attrVal(e, "numId").and_then(|v| v.parse().ok());
                        }
                        "numFmt" => {
                            if let Some(lvl) = curLevel.as_mut()
                                && let Some(v) = attrVal(e, "val")
                            {
                                lvl.numFmt = v;
                            }
                        }
                        "lvlText" => {
                            if let Some(lvl) = curLevel.as_mut()
                                && let Some(v) = attrVal(e, "val")
                            {
                                lvl.levelText = v;
                            }
                        }
                        "start" => {
                            if let Some(lvl) = curLevel.as_mut()
                                && let Some(v) = attrVal(e, "val").and_then(|s| s.parse().ok())
                            {
                                lvl.start = v;
                            }
                        }
                        "abstractNumId" => {
                            if let Some(numId) = curNumId
                                && let Some(absId) = attrVal(e, "val").and_then(|s| s.parse().ok())
                            {
                                numMappings.push((numId, absId));
                            }
                        }
                        _ => {}
                    }
                }
                Ok(Event::Empty(ref e)) => {
                    let local = e.local_name();
                    match local.as_ref() {
                        "numFmt" => {
                            if let Some(lvl) = curLevel.as_mut()
                                && let Some(v) = attrVal(e, "val")
                            {
                                lvl.numFmt = v;
                            }
                        }
                        "lvlText" => {
                            if let Some(lvl) = curLevel.as_mut()
                                && let Some(v) = attrVal(e, "val")
                            {
                                lvl.levelText = v;
                            }
                        }
                        "start" => {
                            if let Some(lvl) = curLevel.as_mut()
                                && let Some(v) = attrVal(e, "val").and_then(|s| s.parse().ok())
                            {
                                lvl.start = v;
                            }
                        }
                        "abstractNumId" => {
                            if let Some(numId) = curNumId
                                && let Some(absId) = attrVal(e, "val").and_then(|s| s.parse().ok())
                            {
                                numMappings.push((numId, absId));
                            }
                        }
                        _ => {}
                    }
                }
                Ok(Event::End(ref e)) => {
                    let local = e.local_name();
                    match local.as_ref() {
                        "lvl" => {
                            if let (Some(absId), Some(lvl)) = (curAbstractId, curLevel.take()) {
                                abstractLevels.entry(absId).or_default().push(lvl);
                            }
                        }
                        "abstractNum" => curAbstractId = None,
                        "num" => curNumId = None,
                        _ => {}
                    }
                }
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(_) => {
                    return Err(DocError::new(
                        400,
                        "MALFORMED",
                        "解析 word/numbering.xml 失败",
                    ));
                }
            }
        }

        for (numId, abstractNumId) in numMappings {
            let levels = abstractLevels
                .get(&abstractNumId)
                .cloned()
                .unwrap_or_default();
            let idx = self.numbering.len();
            self.numberingById.insert(numId, idx);
            self.numbering.push(NumberingDef {
                numId,
                abstractNumId,
                levels,
            });
        }
        Ok(())
    }

    /// 沿 `basedOn` 链计算段落样式的有效段落属性与标题级别（带防环保护）。
    pub fn resolveParagraphStyle(
        &self,
        styleId: Option<&str>,
    ) -> (ParagraphStyleProps, RunStyle, Option<u8>) {
        let chain = self.walkStyleChain(styleId.or(self.defaultParagraphStyleId.as_deref()));
        let mut para = self.docDefaultsPara.clone();
        let mut run = self.docDefaultsRun.clone();
        let mut heading = None;

        // 从最远祖先向具体样式依次覆盖
        for st in chain.into_iter().rev() {
            if let Some(a) = st.paragraphStyle.align {
                para.align = Some(a);
            }
            if let Some(ind) = st.paragraphStyle.indent.as_ref() {
                para.indent = Some(ind.clone());
            }
            if let Some(sp) = st.paragraphStyle.spacing.as_ref() {
                para.spacing = Some(sp.clone());
            }
            if let Some(ol) = st.paragraphStyle.outlineLevel {
                para.outlineLevel = Some(ol);
            }
            run = st.runStyle.mergeOver(&run);
            if let Some(h) = st.headingLevel {
                heading = Some(h);
            }
        }
        if heading.is_none()
            && let Some(id) = styleId
        {
            heading = inferHeadingLevel(id, id);
        }
        (para, run, heading)
    }

    /// 计算单个 Run 的最终有效样式：直接 `rPr` → 字符样式 → 段落样式 → 文档默认。
    pub fn resolveRunStyle(
        &self,
        paraStyleId: Option<&str>,
        directRun: &RunStyle,
    ) -> RunStyle {
        let (_, paraRun, _) = self.resolveParagraphStyle(paraStyleId);
        let withChar = if let Some(charId) = directRun.charStyleId.as_deref() {
            let mut acc = paraRun;
            for st in self.walkStyleChain(Some(charId)).into_iter().rev() {
                acc = st.runStyle.mergeOver(&acc);
            }
            acc
        } else {
            paraRun
        };
        directRun.mergeOver(&withChar)
    }

    /// 解析 `w:numPr` 绑定的列表类型（有序 / 无序与格式名）。
    pub fn resolveListBinding(&self, numId: u32, ilvl: u8) -> ListBinding {
        let levelFmt = self
            .numberingById
            .get(&numId)
            .and_then(|&idx| self.numbering.get(idx))
            .and_then(|def| {
                def.levels
                    .iter()
                    .find(|l| l.ilvl == ilvl)
                    .or_else(|| def.levels.first())
            })
            .map(|l| l.numFmt.clone());
        let ordered = !matches!(
            levelFmt.as_deref(),
            Some("bullet" | "none") | None
        );
        ListBinding {
            numId,
            ilvl,
            ordered,
            format: levelFmt,
        }
    }

    fn walkStyleChain(&self, startId: Option<&str>) -> Vec<&StyleDef> {
        let mut out = Vec::new();
        let mut visited = HashSet::new();
        let mut cursor = startId;
        while let Some(id) = cursor {
            if !visited.insert(id.to_owned()) || out.len() >= 32 {
                break;
            }
            let Some(&idx) = self.byId.get(id) else {
                break;
            };
            let st = &self.styles[idx];
            out.push(st);
            cursor = st.basedOn.as_deref();
        }
        out
    }
}

fn applyStyleMetaTag(local: &str, e: &quick_xml::events::BytesStart<'_>, st: &mut StyleDef) {
    match local {
        "name" => {
            if let Some(v) = attrVal(e, "val") {
                st.name = v;
            }
        }
        "basedOn" => st.basedOn = attrVal(e, "val"),
        "next" => st.nextStyle = attrVal(e, "val"),
        _ => {}
    }
}

pub(crate) fn applyRunPropTag(
    local: &str,
    e: &quick_xml::events::BytesStart<'_>,
    style: &mut RunStyle,
) {
    match local {
        "rStyle" => style.charStyleId = attrVal(e, "val"),
        "rFonts" => {
            let font = attrVal(e, "eastAsia")
                .or_else(|| attrVal(e, "ascii"))
                .or_else(|| attrVal(e, "hAnsi"))
                .or_else(|| attrVal(e, "cs"));
            if let Some(f) = font
                && !f.trim().is_empty()
            {
                style.fontFamily = Some(f);
            }
        }
        "sz" => {
            if let Some(v) = attrVal(e, "val").and_then(|s| s.parse::<u32>().ok()) {
                style.fontSizeHalfPt = Some(v);
            }
        }
        "b" => style.bold = Some(attrBool(e, "val").unwrap_or(true)),
        "i" => style.italic = Some(attrBool(e, "val").unwrap_or(true)),
        "u" => {
            let val = attrVal(e, "val").unwrap_or_else(|| "single".to_owned());
            style.underline = Some(!val.eq_ignore_ascii_case("none"));
        }
        "strike" | "dstrike" => style.strike = Some(attrBool(e, "val").unwrap_or(true)),
        "color" => {
            if let Some(v) = attrVal(e, "val")
                && !v.eq_ignore_ascii_case("auto")
                && !v.is_empty()
            {
                style.color = Some(v.to_ascii_uppercase());
            }
        }
        "highlight" => {
            if let Some(v) = attrVal(e, "val")
                && !v.eq_ignore_ascii_case("none")
            {
                style.highlight = Some(v);
            }
        }
        "vertAlign" => match attrVal(e, "val").as_deref() {
            Some("superscript") => {
                style.superscript = Some(true);
                style.subscript = Some(false);
            }
            Some("subscript") => {
                style.subscript = Some(true);
                style.superscript = Some(false);
            }
            Some("baseline") => {
                style.superscript = Some(false);
                style.subscript = Some(false);
            }
            _ => {}
        },
        _ => {}
    }
}

pub(crate) fn applyParaPropTag(
    local: &str,
    e: &quick_xml::events::BytesStart<'_>,
    props: &mut ParagraphStyleProps,
) {
    match local {
        "jc" => {
            if let Some(v) = attrVal(e, "val") {
                props.align = Some(match v.as_str() {
                    "center" => TextAlign::Center,
                    "right" | "end" => TextAlign::Right,
                    "both" | "distribute" => TextAlign::Justify,
                    _ => TextAlign::Left,
                });
            }
        }
        "ind" => {
            let indent = props.indent.get_or_insert_with(ParagraphIndent::default);
            if let Some(v) = attrVal(e, "left")
                .or_else(|| attrVal(e, "start"))
                .and_then(|s| s.parse::<i32>().ok())
            {
                indent.leftTwips = v;
            }
            if let Some(v) = attrVal(e, "right")
                .or_else(|| attrVal(e, "end"))
                .and_then(|s| s.parse::<i32>().ok())
            {
                indent.rightTwips = v;
            }
            if let Some(v) = attrVal(e, "firstLine").and_then(|s| s.parse::<i32>().ok()) {
                indent.firstLineTwips = v;
            }
            if let Some(v) = attrVal(e, "hanging").and_then(|s| s.parse::<i32>().ok()) {
                indent.hangingTwips = v;
            }
        }
        "spacing" => {
            let sp = props.spacing.get_or_insert_with(ParagraphSpacing::default);
            if let Some(v) = attrVal(e, "before").and_then(|s| s.parse::<u32>().ok()) {
                sp.beforeTwips = Some(v);
            }
            if let Some(v) = attrVal(e, "after").and_then(|s| s.parse::<u32>().ok()) {
                sp.afterTwips = Some(v);
            }
            if let Some(v) = attrVal(e, "line").and_then(|s| s.parse::<u32>().ok()) {
                sp.lineTwips = Some(v);
            }
            if let Some(v) = attrVal(e, "lineRule") {
                sp.lineRule = Some(v);
            }
        }
        "outlineLvl" => {
            if let Some(v) = attrVal(e, "val").and_then(|s| s.parse::<u8>().ok())
                && v < 6
            {
                props.outlineLevel = Some(v);
            }
        }
        _ => {}
    }
}

pub(crate) fn inferHeadingLevel(styleId: &str, name: &str) -> Option<u8> {
    for candidate in [styleId, name] {
        let lower = candidate.trim().to_ascii_lowercase();
        if lower == "title" || lower == "标题" {
            return Some(1);
        }
        if lower == "subtitle" || lower == "副标题" {
            return Some(2);
        }
        for prefix in ["heading ", "heading", "标题 ", "标题"] {
            if let Some(rest) = lower.strip_prefix(prefix)
                && let Ok(n) = rest.trim().parse::<u8>()
                && (1..=6).contains(&n)
            {
                return Some(n);
            }
        }
        // 兼容 WPS / 中文 Word 常见数字 ID（如 "1".."6" 且 name 为 "heading N" 时上方已匹配）
    }
    None
}

pub(crate) fn attrVal(e: &quick_xml::events::BytesStart<'_>, localName: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        let key = attr.key.local_name();
        if key.as_ref() == localName
            && let Ok(decoded) = attr.normalized_value(XmlVersion::Implicit1_0)
        {
            return Some(decoded.into_owned());
        }
    }
    None
}

pub(crate) fn attrBool(e: &quick_xml::events::BytesStart<'_>, localName: &str) -> Option<bool> {
    let val = attrVal(e, localName)?;
    Some(!matches!(
        val.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "off" | "none"
    ))
}
