//! Excel 样式去重表（`xl/styles.xml` 解析与补丁、`StyleId` 分配与前端 DTO）。

use super::grid::StyleId;
use super::numFmt::builtinNumFmtCode;
use crate::{
    error::DocError,
    ooxml::{
        opc::{localName, validateSafeXml},
        theme::{ColorTransform, Rgba, Theme},
    },
};
use quick_xml::{Reader, XmlVersion, events::Event};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FontStyle {
    pub name: String,
    /// 字号 × 10（如 11pt → 110），避免 `f32` 影响 Eq/Hash 去重。
    pub sizeDeciPt: u16,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// `#RRGGBB` 十六进制色值（默认文本色为 `None`）。
    pub colorRgb: Option<String>,
}

impl Default for FontStyle {
    fn default() -> Self {
        Self {
            name: "Calibri".to_owned(),
            sizeDeciPt: 110,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            colorRgb: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FillStyle {
    pub bgRgb: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BorderEdge {
    pub style: String,
    pub colorRgb: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BorderStyle {
    pub left: Option<BorderEdge>,
    pub right: Option<BorderEdge>,
    pub top: Option<BorderEdge>,
    pub bottom: Option<BorderEdge>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AlignStyle {
    /// `general` | `left` | `center` | `right` | `justify`
    pub horizontal: Option<String>,
    /// `top` | `center` | `bottom`
    pub vertical: Option<String>,
    pub wrapText: bool,
    pub indent: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CellStyle {
    pub numFmtId: u32,
    pub numFmtCode: String,
    pub font: FontStyle,
    pub fill: FillStyle,
    pub border: BorderStyle,
    pub align: AlignStyle,
}

impl Default for CellStyle {
    fn default() -> Self {
        Self {
            numFmtId: 0,
            numFmtCode: "General".to_owned(),
            font: FontStyle::default(),
            fill: FillStyle::default(),
            border: BorderStyle::default(),
            align: AlignStyle::default(),
        }
    }
}

fn deserializeDoubleOption<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

/// 前端 `excel.setStyle` 增量样式补丁。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StylePatch {
    pub fontName: Option<String>,
    pub fontSizePt: Option<f32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    #[serde(default, deserialize_with = "deserializeDoubleOption")]
    pub colorRgb: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserializeDoubleOption")]
    pub bgRgb: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserializeDoubleOption")]
    pub horizontal: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserializeDoubleOption")]
    pub vertical: Option<Option<String>>,
    pub wrapText: Option<bool>,
    pub numFmtCode: Option<String>,
    pub border: Option<BorderStyle>,
}

/// 供 `POST /api/docs/readRange` (`kind: "excelStyles"`) 下发前端的紧凑样式表 DTO。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StyleDto {
    pub id: StyleId,
    pub numFmtId: u32,
    pub numFmtCode: String,
    pub fontName: String,
    pub fontSizePt: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub colorRgb: Option<String>,
    pub bgRgb: Option<String>,
    pub horizontal: Option<String>,
    pub vertical: Option<String>,
    pub wrapText: bool,
    pub border: BorderStyle,
}

impl CellStyle {
    pub fn toDto(&self, id: StyleId) -> StyleDto {
        StyleDto {
            id,
            numFmtId: self.numFmtId,
            numFmtCode: self.numFmtCode.clone(),
            fontName: self.font.name.clone(),
            fontSizePt: f32::from(self.font.sizeDeciPt) / 10.0,
            bold: self.font.bold,
            italic: self.font.italic,
            underline: self.font.underline,
            strike: self.font.strike,
            colorRgb: self.font.colorRgb.clone(),
            bgRgb: self.fill.bgRgb.clone(),
            horizontal: self.align.horizontal.clone(),
            vertical: self.align.vertical.clone(),
            wrapText: self.align.wrapText,
            border: self.border.clone(),
        }
    }
}

/// 工作簿样式去重表。
#[derive(Debug, Clone)]
pub struct StyleTable {
    styles: Vec<CellStyle>,
    dedup: HashMap<CellStyle, StyleId>,
    pub customNumFmts: BTreeMap<u32, String>,
    /// 原 `styles.xml` 中原有的 `cellXfs` 数量（局部写回时只把索引 >= originalXfCount 的新样式追加至表尾）。
    pub originalXfCount: usize,
    pub nextCustomNumFmtId: u32,
}

impl Default for StyleTable {
    fn default() -> Self {
        let base = CellStyle::default();
        let mut dedup = HashMap::new();
        dedup.insert(base.clone(), 0);
        Self {
            styles: vec![base],
            dedup,
            customNumFmts: BTreeMap::new(),
            originalXfCount: 1,
            nextCustomNumFmtId: 164,
        }
    }
}

impl StyleTable {
    pub fn get(&self, id: StyleId) -> &CellStyle {
        self.styles
            .get(id as usize)
            .unwrap_or(&self.styles[0])
    }

    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.styles.len()
    }

    pub fn isEmpty(&self) -> bool {
        self.styles.is_empty()
    }

    pub fn allDtos(&self) -> Vec<StyleDto> {
        self.styles
            .iter()
            .enumerate()
            .map(|(i, s)| s.toDto(i as StyleId))
            .collect()
    }

    pub fn newStylesSinceOpen(&self) -> &[CellStyle] {
        if self.styles.len() <= self.originalXfCount {
            &[]
        } else {
            &self.styles[self.originalXfCount..]
        }
    }

    pub fn intern(&mut self, mut style: CellStyle) -> StyleId {
        if style.numFmtCode.is_empty() || style.numFmtCode.eq_ignore_ascii_case("General") {
            style.numFmtCode = "General".to_owned();
            style.numFmtId = 0;
        } else if style.numFmtId == 0 {
            if let Some(builtinId) = (0..=58u32).find(|&id| {
                builtinNumFmtCode(id).is_some_and(|code| code == style.numFmtCode)
            }) {
                style.numFmtId = builtinId;
            } else if let Some((&existingId, _)) = self
                .customNumFmts
                .iter()
                .find(|(_, code)| **code == style.numFmtCode)
            {
                style.numFmtId = existingId;
            } else {
                let id = self.nextCustomNumFmtId.max(164);
                self.nextCustomNumFmtId = id + 1;
                self.customNumFmts.insert(id, style.numFmtCode.clone());
                style.numFmtId = id;
            }
        }
        if let Some(&id) = self.dedup.get(&style) {
            return id;
        }
        let id = self.styles.len() as StyleId;
        self.styles.push(style.clone());
        self.dedup.insert(style, id);
        id
    }

    pub fn applyPatch(&mut self, baseId: StyleId, patch: &StylePatch) -> StyleId {
        let mut next = self.get(baseId).clone();
        if let Some(name) = &patch.fontName {
            next.font.name = name.clone();
        }
        if let Some(pt) = patch.fontSizePt {
            next.font.sizeDeciPt = (pt.clamp(6.0, 144.0) * 10.0).round() as u16;
        }
        if let Some(b) = patch.bold {
            next.font.bold = b;
        }
        if let Some(i) = patch.italic {
            next.font.italic = i;
        }
        if let Some(u) = patch.underline {
            next.font.underline = u;
        }
        if let Some(s) = patch.strike {
            next.font.strike = s;
        }
        if let Some(color) = &patch.colorRgb {
            next.font.colorRgb = color.clone();
        }
        if let Some(bg) = &patch.bgRgb {
            next.fill.bgRgb = bg.clone();
        }
        if let Some(h) = &patch.horizontal {
            next.align.horizontal = h.clone();
        }
        if let Some(v) = &patch.vertical {
            next.align.vertical = v.clone();
        }
        if let Some(w) = patch.wrapText {
            next.align.wrapText = w;
        }
        if let Some(code) = &patch.numFmtCode {
            next.numFmtCode = code.clone();
            next.numFmtId = 0;
        }
        if let Some(border) = &patch.border {
            next.border = border.clone();
        }
        self.intern(next)
    }

    /// 解析 `xl/styles.xml`（经 `validateSafeXml` 预检），保持 `cellXfs` 索引与原始文档 1:1 对齐。
    pub fn parseStylesXml(xml: &[u8], theme: Option<&Theme>) -> Result<Self, DocError> {
        validateSafeXml(xml)?;
        let text = std::str::from_utf8(xml)
            .map_err(|_| DocError::new(400, "MALFORMED", "styles.xml 不是合法 UTF-8"))?;
        let mut reader = Reader::from_str(text);

        let mut customNumFmts: BTreeMap<u32, String> = BTreeMap::new();
        let mut fonts: Vec<FontStyle> = Vec::new();
        let mut fills: Vec<FillStyle> = Vec::new();
        let mut borders: Vec<BorderStyle> = Vec::new();
        let mut xfs: Vec<(u32, usize, usize, usize, AlignStyle)> = Vec::new();

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Section {
            None,
            NumFmts,
            Fonts,
            Fills,
            Borders,
            CellXfs,
        }
        let mut section = Section::None;
        let mut curFont: Option<FontStyle> = None;
        let mut curFill: Option<FillStyle> = None;
        let mut curFillPattern = String::new();
        let mut curBorder: Option<BorderStyle> = None;
        let mut curBorderSide: Option<&'static str> = None;
        let mut inCellXf = false;
        let mut curXf: Option<(u32, usize, usize, usize, AlignStyle)> = None;

        loop {
            match reader.read_event() {
                Ok(Event::Start(ref e)) => {
                    let qn = e.name();
                    let name = localName(qn.as_ref()).as_bytes();
                    match name {
                        b"numFmts" => section = Section::NumFmts,
                        b"fonts" => section = Section::Fonts,
                        b"fills" => section = Section::Fills,
                        b"borders" => section = Section::Borders,
                        b"cellXfs" => section = Section::CellXfs,
                        b"numFmt" if section == Section::NumFmts => {
                            if let Some((id, code)) = parseNumFmtAttrs(e) {
                                customNumFmts.insert(id, code);
                            }
                        }
                        b"font" if section == Section::Fonts => {
                            curFont = Some(FontStyle::default());
                        }
                        b"b" if curFont.is_some() => {
                            if let Some(f) = curFont.as_mut() {
                                f.bold = attrBoolDefaultTrue(e, b"val");
                            }
                        }
                        b"i" if curFont.is_some() => {
                            if let Some(f) = curFont.as_mut() {
                                f.italic = attrBoolDefaultTrue(e, b"val");
                            }
                        }
                        b"u" if curFont.is_some() => {
                            if let Some(f) = curFont.as_mut() {
                                f.underline = attrStr(e, b"val").as_deref() != Some("none");
                            }
                        }
                        b"strike" if curFont.is_some() => {
                            if let Some(f) = curFont.as_mut() {
                                f.strike = attrBoolDefaultTrue(e, b"val");
                            }
                        }
                        b"sz" if curFont.is_some() => {
                            if let Some(v) = attrStr(e, b"val").and_then(|s| s.parse::<f32>().ok())
                                && let Some(f) = curFont.as_mut()
                            {
                                f.sizeDeciPt = (v.clamp(6.0, 144.0) * 10.0).round() as u16;
                            }
                        }
                        b"name" if curFont.is_some() => {
                            if let Some(v) = attrStr(e, b"val")
                                && let Some(f) = curFont.as_mut()
                            {
                                f.name = v;
                            }
                        }
                        b"color" if curFont.is_some() => {
                            if let Some(rgb) = resolveColorAttrs(e, theme)
                                && let Some(f) = curFont.as_mut()
                            {
                                f.colorRgb = Some(rgb);
                            }
                        }
                        b"fill" if section == Section::Fills => {
                            curFill = Some(FillStyle::default());
                            curFillPattern.clear();
                        }
                        b"patternFill" if curFill.is_some() => {
                            curFillPattern = attrStr(e, b"patternType").unwrap_or_default();
                        }
                        b"fgColor" if curFill.is_some() => {
                            if curFillPattern == "solid"
                                && let Some(rgb) = resolveColorAttrs(e, theme)
                                && let Some(fill) = curFill.as_mut()
                            {
                                fill.bgRgb = Some(rgb);
                            }
                        }
                        b"border" if section == Section::Borders => {
                            curBorder = Some(BorderStyle::default());
                            curBorderSide = None;
                        }
                        b"left" | b"right" | b"top" | b"bottom" if curBorder.is_some() => {
                            let side = match name {
                                b"left" => "left",
                                b"right" => "right",
                                b"top" => "top",
                                _ => "bottom",
                            };
                            curBorderSide = Some(side);
                            if let Some(st) = attrStr(e, b"style")
                                && let Some(b) = curBorder.as_mut()
                            {
                                setBorderEdge(b, side, BorderEdge { style: st, colorRgb: None });
                            }
                        }
                        b"color" if curBorder.is_some() && curBorderSide.is_some() => {
                            if let Some(rgb) = resolveColorAttrs(e, theme)
                                && let Some(b) = curBorder.as_mut()
                                && let Some(side) = curBorderSide
                            {
                                setBorderColor(b, side, rgb);
                            }
                        }
                        b"xf" if section == Section::CellXfs => {
                            inCellXf = true;
                            curXf = Some(parseXfAttrs(e));
                        }
                        b"alignment" if inCellXf => {
                            if let Some(xf) = curXf.as_mut() {
                                xf.4 = parseAlignAttrs(e);
                            }
                        }
                        _ => {}
                    }
                }
                Ok(Event::Empty(ref e)) => {
                    let qn = e.name();
                    let name = localName(qn.as_ref()).as_bytes();
                    match name {
                        b"numFmt" if section == Section::NumFmts => {
                            if let Some((id, code)) = parseNumFmtAttrs(e) {
                                customNumFmts.insert(id, code);
                            }
                        }
                        b"font" if section == Section::Fonts => {
                            fonts.push(FontStyle::default());
                        }
                        b"b" if curFont.is_some() => {
                            if let Some(f) = curFont.as_mut() {
                                f.bold = attrBoolDefaultTrue(e, b"val");
                            }
                        }
                        b"i" if curFont.is_some() => {
                            if let Some(f) = curFont.as_mut() {
                                f.italic = attrBoolDefaultTrue(e, b"val");
                            }
                        }
                        b"u" if curFont.is_some() => {
                            if let Some(f) = curFont.as_mut() {
                                f.underline = attrStr(e, b"val").as_deref() != Some("none");
                            }
                        }
                        b"strike" if curFont.is_some() => {
                            if let Some(f) = curFont.as_mut() {
                                f.strike = attrBoolDefaultTrue(e, b"val");
                            }
                        }
                        b"sz" if curFont.is_some() => {
                            if let Some(v) = attrStr(e, b"val").and_then(|s| s.parse::<f32>().ok())
                                && let Some(f) = curFont.as_mut()
                            {
                                f.sizeDeciPt = (v.clamp(6.0, 144.0) * 10.0).round() as u16;
                            }
                        }
                        b"name" if curFont.is_some() => {
                            if let Some(v) = attrStr(e, b"val")
                                && let Some(f) = curFont.as_mut()
                            {
                                f.name = v;
                            }
                        }
                        b"color" if curFont.is_some() => {
                            if let Some(rgb) = resolveColorAttrs(e, theme)
                                && let Some(f) = curFont.as_mut()
                            {
                                f.colorRgb = Some(rgb);
                            }
                        }
                        b"fill" if section == Section::Fills => {
                            fills.push(FillStyle::default());
                        }
                        b"patternFill" if curFill.is_some() => {
                            curFillPattern = attrStr(e, b"patternType").unwrap_or_default();
                        }
                        b"fgColor" if curFill.is_some() => {
                            if curFillPattern == "solid"
                                && let Some(rgb) = resolveColorAttrs(e, theme)
                                && let Some(fill) = curFill.as_mut()
                            {
                                fill.bgRgb = Some(rgb);
                            }
                        }
                        b"border" if section == Section::Borders => {
                            borders.push(BorderStyle::default());
                        }
                        b"left" | b"right" | b"top" | b"bottom" if curBorder.is_some() => {
                            let side = match name {
                                b"left" => "left",
                                b"right" => "right",
                                b"top" => "top",
                                _ => "bottom",
                            };
                            if let Some(st) = attrStr(e, b"style")
                                && let Some(b) = curBorder.as_mut()
                            {
                                setBorderEdge(b, side, BorderEdge { style: st, colorRgb: None });
                            }
                        }
                        b"color" if curBorder.is_some() && curBorderSide.is_some() => {
                            if let Some(rgb) = resolveColorAttrs(e, theme)
                                && let Some(b) = curBorder.as_mut()
                                && let Some(side) = curBorderSide
                            {
                                setBorderColor(b, side, rgb);
                            }
                        }
                        b"xf" if section == Section::CellXfs => {
                            xfs.push(parseXfAttrs(e));
                        }
                        b"alignment" if inCellXf => {
                            if let Some(xf) = curXf.as_mut() {
                                xf.4 = parseAlignAttrs(e);
                            }
                        }
                        _ => {}
                    }
                }
                Ok(Event::End(ref e)) => {
                    let qn = e.name();
                    let name = localName(qn.as_ref()).as_bytes();
                    match name {
                        b"numFmts" | b"fonts" | b"fills" | b"borders" | b"cellXfs" => {
                            section = Section::None;
                        }
                        b"font" if section == Section::Fonts => {
                            if let Some(f) = curFont.take() {
                                fonts.push(f);
                            }
                        }
                        b"fill" if section == Section::Fills => {
                            if let Some(f) = curFill.take() {
                                fills.push(f);
                            }
                            curFillPattern.clear();
                        }
                        b"border" if section == Section::Borders => {
                            if let Some(b) = curBorder.take() {
                                borders.push(b);
                            }
                            curBorderSide = None;
                        }
                        b"left" | b"right" | b"top" | b"bottom" if curBorder.is_some() => {
                            curBorderSide = None;
                        }
                        b"xf" if inCellXf => {
                            inCellXf = false;
                            if let Some(xf) = curXf.take() {
                                xfs.push(xf);
                            }
                        }
                        _ => {}
                    }
                }
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(_) => break,
            }
        }

        if xfs.is_empty() {
            return Ok(Self::default());
        }

        let mut styles = Vec::with_capacity(xfs.len());
        let mut dedup = HashMap::with_capacity(xfs.len());
        for (idx, (numFmtId, fontId, fillId, borderId, align)) in xfs.into_iter().enumerate() {
            let numFmtCode = customNumFmts
                .get(&numFmtId)
                .cloned()
                .or_else(|| builtinNumFmtCode(numFmtId).map(str::to_owned))
                .unwrap_or_else(|| "General".to_owned());
            let style = CellStyle {
                numFmtId,
                numFmtCode,
                font: fonts.get(fontId).cloned().unwrap_or_default(),
                fill: fills.get(fillId).cloned().unwrap_or_default(),
                border: borders.get(borderId).cloned().unwrap_or_default(),
                align,
            };
            dedup.entry(style.clone()).or_insert(idx as StyleId);
            styles.push(style);
        }

        let nextCustomNumFmtId = customNumFmts
            .keys()
            .copied()
            .max()
            .map(|m| (m + 1).max(164))
            .unwrap_or(164);
        let originalXfCount = styles.len();

        Ok(Self {
            styles,
            dedup,
            customNumFmts,
            originalXfCount,
            nextCustomNumFmtId,
        })
    }
}

fn attrStr(e: &quick_xml::events::BytesStart<'_>, target: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        if localName(attr.key.as_ref()).as_bytes() == target
            && let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0)
        {
            return Some(val.into_owned());
        }
    }
    None
}

fn attrBoolDefaultTrue(e: &quick_xml::events::BytesStart<'_>, target: &[u8]) -> bool {
    !matches!(
        attrStr(e, target).as_deref(),
        Some("0") | Some("false") | Some("FALSE")
    )
}

fn parseNumFmtAttrs(e: &quick_xml::events::BytesStart<'_>) -> Option<(u32, String)> {
    let id = attrStr(e, b"numFmtId")?.parse::<u32>().ok()?;
    let code = attrStr(e, b"formatCode")?;
    Some((id, code))
}

fn parseXfAttrs(e: &quick_xml::events::BytesStart<'_>) -> (u32, usize, usize, usize, AlignStyle) {
    let numFmtId = attrStr(e, b"numFmtId")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let fontId = attrStr(e, b"fontId")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let fillId = attrStr(e, b"fillId")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let borderId = attrStr(e, b"borderId")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    (numFmtId, fontId, fillId, borderId, AlignStyle::default())
}

fn parseAlignAttrs(e: &quick_xml::events::BytesStart<'_>) -> AlignStyle {
    let horizontal = attrStr(e, b"horizontal").map(|s| s.to_ascii_lowercase());
    let vertical = attrStr(e, b"vertical").map(|s| s.to_ascii_lowercase());
    let wrapText = matches!(
        attrStr(e, b"wrapText").as_deref(),
        Some("1") | Some("true") | Some("TRUE")
    );
    let indent = attrStr(e, b"indent")
        .and_then(|s| s.parse::<u8>().ok())
        .unwrap_or(0);
    AlignStyle {
        horizontal,
        vertical,
        wrapText,
        indent,
    }
}

fn setBorderEdge(b: &mut BorderStyle, side: &str, edge: BorderEdge) {
    match side {
        "left" => b.left = Some(edge),
        "right" => b.right = Some(edge),
        "top" => b.top = Some(edge),
        _ => b.bottom = Some(edge),
    }
}

fn setBorderColor(b: &mut BorderStyle, side: &str, rgb: String) {
    let target = match side {
        "left" => b.left.as_mut(),
        "right" => b.right.as_mut(),
        "top" => b.top.as_mut(),
        _ => b.bottom.as_mut(),
    };
    if let Some(edge) = target {
        edge.colorRgb = Some(rgb);
    }
}

fn resolveColorAttrs(e: &quick_xml::events::BytesStart<'_>, theme: Option<&Theme>) -> Option<String> {
    if let Some(rgbRaw) = attrStr(e, b"rgb") {
        let s = rgbRaw.trim();
        let hex6 = if s.len() == 8 && s.is_ascii() {
            &s[2..8]
        } else {
            s
        };
        if hex6.len() == 6 && hex6.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(format!("#{}", hex6.to_ascii_uppercase()));
        }
    }
    if let Some(themeIdx) = attrStr(e, b"theme").and_then(|s| s.parse::<usize>().ok()) {
        let base = themeSlotColor(theme, themeIdx);
        let tinted = if let Some(tint) = attrStr(e, b"tint").and_then(|s| s.parse::<f64>().ok()) {
            applyExcelTint(base, tint)
        } else {
            base
        };
        return Some(format!("#{:02X}{:02X}{:02X}", tinted.r, tinted.g, tinted.b));
    }
    if let Some(indexed) = attrStr(e, b"indexed").and_then(|s| s.parse::<usize>().ok())
        && let Some(hex) = legacyIndexedColor(indexed)
    {
        return Some(hex.to_owned());
    }
    None
}

fn themeSlotColor(theme: Option<&Theme>, idx: usize) -> Rgba {
    let defaultSlots = [
        Rgba::new(255, 255, 255, 255), // 0 lt1
        Rgba::new(0, 0, 0, 255),       // 1 dk1
        Rgba::new(231, 230, 230, 255), // 2 lt2
        Rgba::new(68, 84, 106, 255),   // 3 dk2
        Rgba::new(68, 114, 196, 255),  // 4 accent1
        Rgba::new(237, 125, 49, 255),  // 5 accent2
        Rgba::new(165, 165, 165, 255), // 6 accent3
        Rgba::new(255, 192, 0, 255),   // 7 accent4
        Rgba::new(91, 155, 213, 255),  // 8 accent5
        Rgba::new(112, 173, 71, 255),  // 9 accent6
        Rgba::new(5, 99, 193, 255),    // 10 hlink
        Rgba::new(149, 79, 114, 255),  // 11 folHlink
    ];
    let Some(t) = theme else {
        return defaultSlots.get(idx).copied().unwrap_or(Rgba::new(0, 0, 0, 255));
    };
    let c = &t.colors;
    let picked = match idx {
        0 => c.lt1,
        1 => c.dk1,
        2 => c.lt2,
        3 => c.dk2,
        4 => c.accent1,
        5 => c.accent2,
        6 => c.accent3,
        7 => c.accent4,
        8 => c.accent5,
        9 => c.accent6,
        10 => c.hlink,
        11 => c.folHlink,
        _ => None,
    };
    picked.unwrap_or_else(|| defaultSlots.get(idx).copied().unwrap_or(Rgba::new(0, 0, 0, 255)))
}

fn applyExcelTint(base: Rgba, tint: f64) -> Rgba {
    if tint.abs() < 1e-6 {
        return base;
    }
    if tint > 0.0 {
        let factor = ((1.0 - tint).clamp(0.0, 1.0) * 100_000.0).round() as i32;
        base.applyTransforms(&[ColorTransform::Tint(factor)])
    } else {
        let factor = ((1.0 + tint).clamp(0.0, 1.0) * 100_000.0).round() as i32;
        base.applyTransforms(&[ColorTransform::Shade(factor)])
    }
}

fn legacyIndexedColor(idx: usize) -> Option<&'static str> {
    const palette: &[&str] = &[
        "#000000", "#FFFFFF", "#FF0000", "#00FF00", "#0000FF", "#FFFF00", "#FF00FF", "#00FFFF",
        "#000000", "#FFFFFF", "#FF0000", "#00FF00", "#0000FF", "#FFFF00", "#FF00FF", "#00FFFF",
        "#800000", "#008000", "#000080", "#808000", "#800080", "#008080", "#C0C0C0", "#808080",
        "#9999FF", "#993366", "#FFFFCC", "#CCFFFF", "#660066", "#FF8080", "#0066CC", "#CCCCFF",
        "#000080", "#FF00FF", "#FFFF00", "#00FFFF", "#800080", "#800000", "#008080", "#0000FF",
        "#00CCFF", "#CCFFFF", "#CCFFCC", "#FFFF99", "#99CCFF", "#FF99CC", "#CC99FF", "#FFCC99",
        "#3366FF", "#33CCCC", "#99CC00", "#FFCC00", "#FF9900", "#FF6600", "#666699", "#969696",
        "#003366", "#339966", "#003300", "#333300", "#993300", "#993366", "#333399", "#333333",
    ];
    palette.get(idx).copied()
}
