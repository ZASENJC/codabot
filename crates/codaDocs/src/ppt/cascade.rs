//! ECMA-376 四级继承解析引擎（`CDT-D1`：`Slide → SlideLayout → SlideMaster → Theme`）。
//!
//! 职责：
//! - 颜色映射（`p:clrMap` / `p:clrMapOvr`）、主题色槽（`a:schemeClr`）、预设名色（`a:prstClr`）、
//!   系统色（`a:sysClr`）及完整色彩变换（`tint`/`shade`/`lumMod`/`lumOff`/`satMod`/`satOff`/`alpha`/`comp`/`inv`）；
//! - 主题字体引用（`+mj-lt`/`+mj-ea`/`+mn-lt`/`+mn-ea`）展开，中文自动走 `ea` 字体；
//! - 母版 `p:txStyles`（`titleStyle`/`bodyStyle`/`otherStyle`）九级列表样式与占位符 `p:ph` 按 `(type, idx)` 回溯；
//! - 背景继承（Slide → Layout → Master → `bg1` 纯色兜底）。

use crate::{
    ooxml::{
        opc::localName,
        theme::{ColorTransform, Rgba, Theme},
    },
    ppt::ir::{
        BulletStyle, FillStyle, GradientStopIr, PlaceholderRef, SlideBackground, StrokeStyle,
        TextAlign, TextAnchor, ThemePalette, TransformEmu,
    },
};
use quick_xml::{XmlVersion, events::BytesStart};
use std::collections::BTreeMap;

/// DrawingML 逻辑色槽映射（`p:clrMap` / `p:clrMapOvr`）。
#[derive(Debug, Clone)]
pub struct ColorMap {
    pub bg1: String,
    pub tx1: String,
    pub bg2: String,
    pub tx2: String,
    pub accent1: String,
    pub accent2: String,
    pub accent3: String,
    pub accent4: String,
    pub accent5: String,
    pub accent6: String,
    pub hlink: String,
    pub folHlink: String,
}

impl Default for ColorMap {
    fn default() -> Self {
        Self {
            bg1: "lt1".to_owned(),
            tx1: "dk1".to_owned(),
            bg2: "lt2".to_owned(),
            tx2: "dk2".to_owned(),
            accent1: "accent1".to_owned(),
            accent2: "accent2".to_owned(),
            accent3: "accent3".to_owned(),
            accent4: "accent4".to_owned(),
            accent5: "accent5".to_owned(),
            accent6: "accent6".to_owned(),
            hlink: "hlink".to_owned(),
            folHlink: "folHlink".to_owned(),
        }
    }
}

impl ColorMap {
    pub fn fromXmlElement(e: &BytesStart<'_>) -> Self {
        let mut map = Self::default();
        for attr in e.attributes().flatten() {
            let key = localName(attr.key.as_ref());
            if let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0) {
                let s = val.into_owned();
                match key {
                    "bg1" => map.bg1 = s,
                    "tx1" => map.tx1 = s,
                    "bg2" => map.bg2 = s,
                    "tx2" => map.tx2 = s,
                    "accent1" => map.accent1 = s,
                    "accent2" => map.accent2 = s,
                    "accent3" => map.accent3 = s,
                    "accent4" => map.accent4 = s,
                    "accent5" => map.accent5 = s,
                    "accent6" => map.accent6 = s,
                    "hlink" => map.hlink = s,
                    "folHlink" => map.folHlink = s,
                    _ => {}
                }
            }
        }
        map
    }

    pub fn mapSlot<'a>(&'a self, schemeName: &'a str) -> &'a str {
        match schemeName {
            "bg1" => &self.bg1,
            "tx1" => &self.tx1,
            "bg2" => &self.bg2,
            "tx2" => &self.tx2,
            "accent1" => &self.accent1,
            "accent2" => &self.accent2,
            "accent3" => &self.accent3,
            "accent4" => &self.accent4,
            "accent5" => &self.accent5,
            "accent6" => &self.accent6,
            "hlink" => &self.hlink,
            "folHlink" => &self.folHlink,
            other => other,
        }
    }
}

/// 扩展色彩变换（补足 `ooxml::theme::ColorTransform` 之外的 `alphaMod`/`alphaOff`/`satOff`/`comp`/`inv`）。
#[derive(Debug, Clone, Copy)]
pub enum ColorTransformOp {
    Base(ColorTransform),
    AlphaMod(i32),
    AlphaOff(i32),
    SatOff(i32),
    Comp,
    Inv,
}

/// 未展开的原始颜色定义。
#[derive(Debug, Clone)]
pub enum RawColorBase {
    Srgb(Rgba),
    Scheme(String),
    Preset(String),
    Sys(Rgba),
}

#[derive(Debug, Clone)]
pub struct RawColorSpec {
    pub base: RawColorBase,
    pub transforms: Vec<ColorTransformOp>,
}

impl RawColorSpec {
    pub fn resolve(&self, clrMap: &ColorMap, theme: &Theme, phClr: Option<Rgba>) -> Rgba {
        let baseRgba = match &self.base {
            RawColorBase::Srgb(c) | RawColorBase::Sys(c) => *c,
            RawColorBase::Preset(name) => presetNamedColor(name).unwrap_or(Rgba::new(0, 0, 0, 255)),
            RawColorBase::Scheme(slot) => {
                if slot == "phClr" {
                    phClr.unwrap_or_else(|| {
                        themeColorSlot(theme, &clrMap.accent1).unwrap_or(Rgba::new(37, 99, 235, 255))
                    })
                } else {
                    let mapped = clrMap.mapSlot(slot);
                    themeColorSlot(theme, mapped).unwrap_or_else(|| defaultThemeColor(mapped))
                }
            }
        };

        let mut current = baseRgba;
        let mut baseBatch = Vec::new();
        for op in &self.transforms {
            match *op {
                ColorTransformOp::Base(ct) => baseBatch.push(ct),
                other => {
                    if !baseBatch.is_empty() {
                        current = current.applyTransforms(&baseBatch);
                        baseBatch.clear();
                    }
                    current = applyExtraTransform(current, other);
                }
            }
        }
        if !baseBatch.is_empty() {
            current = current.applyTransforms(&baseBatch);
        }
        current
    }
}

fn applyExtraTransform(c: Rgba, op: ColorTransformOp) -> Rgba {
    match op {
        ColorTransformOp::Base(ct) => c.applyTransforms(&[ct]),
        ColorTransformOp::AlphaMod(v) => {
            let nextA = ((f64::from(c.a) / 255.0) * (f64::from(v) / 100_000.0)).clamp(0.0, 1.0);
            Rgba::new(c.r, c.g, c.b, (nextA * 255.0).round() as u8)
        }
        ColorTransformOp::AlphaOff(v) => {
            let nextA = ((f64::from(c.a) / 255.0) + (f64::from(v) / 100_000.0)).clamp(0.0, 1.0);
            Rgba::new(c.r, c.g, c.b, (nextA * 255.0).round() as u8)
        }
        ColorTransformOp::SatOff(v) => {
            let f = (f64::from(v) / 100_000.0).clamp(-1.0, 1.0);
            let avg = (f64::from(c.r) + f64::from(c.g) + f64::from(c.b)) / 3.0;
            let adj = |ch: u8| -> u8 {
                let d = f64::from(ch) - avg;
                (avg + d * (1.0 + f)).clamp(0.0, 255.0).round() as u8
            };
            Rgba::new(adj(c.r), adj(c.g), adj(c.b), c.a)
        }
        ColorTransformOp::Inv => Rgba::new(255 - c.r, 255 - c.g, 255 - c.b, c.a),
        ColorTransformOp::Comp => {
            let mx = c.r.max(c.g).max(c.b);
            let mn = c.r.min(c.g).min(c.b);
            let sum = u16::from(mx) + u16::from(mn);
            Rgba::new(
                sum.saturating_sub(u16::from(c.r)) as u8,
                sum.saturating_sub(u16::from(c.g)) as u8,
                sum.saturating_sub(u16::from(c.b)) as u8,
                c.a,
            )
        }
    }
}

pub fn rgbaToHex(c: Rgba) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
}

pub fn rgbaAlpha(c: Rgba) -> f32 {
    f32::from(c.a) / 255.0
}

pub fn themeColorSlot(theme: &Theme, slot: &str) -> Option<Rgba> {
    match slot {
        "dk1" => theme.colors.dk1,
        "lt1" => theme.colors.lt1,
        "dk2" => theme.colors.dk2,
        "lt2" => theme.colors.lt2,
        "accent1" => theme.colors.accent1,
        "accent2" => theme.colors.accent2,
        "accent3" => theme.colors.accent3,
        "accent4" => theme.colors.accent4,
        "accent5" => theme.colors.accent5,
        "accent6" => theme.colors.accent6,
        "hlink" => theme.colors.hlink,
        "folHlink" => theme.colors.folHlink,
        _ => None,
    }
}

fn defaultThemeColor(slot: &str) -> Rgba {
    match slot {
        "dk1" => Rgba::new(20, 23, 29, 255),
        "lt1" => Rgba::new(255, 255, 255, 255),
        "dk2" => Rgba::new(51, 65, 85, 255),
        "lt2" => Rgba::new(241, 245, 249, 255),
        "accent1" => Rgba::new(37, 99, 235, 255),
        "accent2" => Rgba::new(14, 165, 233, 255),
        "accent3" => Rgba::new(16, 185, 129, 255),
        "accent4" => Rgba::new(245, 158, 11, 255),
        "accent5" => Rgba::new(139, 92, 246, 255),
        "accent6" => Rgba::new(236, 72, 153, 255),
        "hlink" => Rgba::new(37, 99, 235, 255),
        "folHlink" => Rgba::new(124, 58, 237, 255),
        _ => Rgba::new(20, 23, 29, 255),
    }
}

/// 由解析出的 `Theme` 构造前端色板 DTO。
pub fn themeToPalette(theme: &Theme) -> ThemePalette {
    let pick = |slot: &str| rgbaToHex(themeColorSlot(theme, slot).unwrap_or_else(|| defaultThemeColor(slot)));
    ThemePalette {
        name: if theme.colors.name.is_empty() {
            "Office".to_owned()
        } else {
            theme.colors.name.clone()
        },
        dk1: pick("dk1"),
        lt1: pick("lt1"),
        dk2: pick("dk2"),
        lt2: pick("lt2"),
        accent1: pick("accent1"),
        accent2: pick("accent2"),
        accent3: pick("accent3"),
        accent4: pick("accent4"),
        accent5: pick("accent5"),
        accent6: pick("accent6"),
        hlink: pick("hlink"),
        folHlink: pick("folHlink"),
        majorFontLatin: theme
            .fonts
            .majorLatin
            .clone()
            .unwrap_or_else(|| "Calibri Light".to_owned()),
        majorFontEa: theme
            .fonts
            .majorEa
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "PingFang SC".to_owned()),
        minorFontLatin: theme
            .fonts
            .minorLatin
            .clone()
            .unwrap_or_else(|| "Calibri".to_owned()),
        minorFontEa: theme
            .fonts
            .minorEa
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "PingFang SC".to_owned()),
    }
}

/// 展开 DrawingML 主题字体占位符（`+mj-lt`/`+mj-ea`/`+mj-cs`/`+mn-lt`/`+mn-ea`/`+mn-cs`）。
pub fn resolveThemeFont(typeface: Option<&str>, theme: &Theme, isEa: bool) -> Option<String> {
    let raw = typeface?.trim();
    if raw.is_empty() {
        return None;
    }
    match raw {
        "+mj-lt" => theme.fonts.majorLatin.clone().or_else(|| Some("Calibri Light".to_owned())),
        "+mj-ea" => theme
            .fonts
            .majorEa
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| Some("PingFang SC".to_owned())),
        "+mj-cs" => theme.fonts.majorCs.clone().or_else(|| theme.fonts.majorLatin.clone()),
        "+mn-lt" => theme.fonts.minorLatin.clone().or_else(|| Some("Calibri".to_owned())),
        "+mn-ea" => theme
            .fonts
            .minorEa
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| Some("PingFang SC".to_owned())),
        "+mn-cs" => theme.fonts.minorCs.clone().or_else(|| theme.fonts.minorLatin.clone()),
        _ => {
            if isEa && raw == "+mj-lt" {
                theme.fonts.majorEa.clone()
            } else {
                Some(raw.to_owned())
            }
        }
    }
}

/// 单级列表段落与默认文字样式（`lvl1pPr` .. `lvl9pPr` / `defPPr`）。
#[derive(Debug, Clone, Default)]
pub struct TextLevelStyle {
    pub align: Option<TextAlign>,
    pub marLEmu: Option<i64>,
    pub indentEmu: Option<i64>,
    pub spaceBeforePt: Option<f32>,
    pub spaceAfterPt: Option<f32>,
    pub lineSpacingPct: Option<f32>,
    pub bullet: Option<BulletStyle>,
    pub fontSizePt: Option<f32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub color: Option<RawColorSpec>,
    pub fontLatin: Option<String>,
    pub fontEa: Option<String>,
}

impl TextLevelStyle {
    /// 用子级覆盖父级（只替换 `Some(...)` 字段）。
    pub fn mergeOver(&self, parent: &Self) -> Self {
        Self {
            align: self.align.or(parent.align),
            marLEmu: self.marLEmu.or(parent.marLEmu),
            indentEmu: self.indentEmu.or(parent.indentEmu),
            spaceBeforePt: self.spaceBeforePt.or(parent.spaceBeforePt),
            spaceAfterPt: self.spaceAfterPt.or(parent.spaceAfterPt),
            lineSpacingPct: self.lineSpacingPct.or(parent.lineSpacingPct),
            bullet: self.bullet.clone().or_else(|| parent.bullet.clone()),
            fontSizePt: self.fontSizePt.or(parent.fontSizePt),
            bold: self.bold.or(parent.bold),
            italic: self.italic.or(parent.italic),
            color: self.color.clone().or_else(|| parent.color.clone()),
            fontLatin: self.fontLatin.clone().or_else(|| parent.fontLatin.clone()),
            fontEa: self.fontEa.clone().or_else(|| parent.fontEa.clone()),
        }
    }
}

/// 九级文本样式集合（索引 `0..9` 对应 `lvl1pPr..lvl9pPr`）。
#[derive(Debug, Clone, Default)]
pub struct TextStyleLevels {
    pub def: TextLevelStyle,
    pub levels: [TextLevelStyle; 9],
}

impl TextStyleLevels {
    pub fn forLevel(&self, lvl: u8) -> TextLevelStyle {
        let idx = (lvl as usize).min(8);
        self.levels[idx].mergeOver(&self.def)
    }

    pub fn mergeOver(&self, parent: &Self) -> Self {
        let mut levels = std::array::from_fn(|i| self.levels[i].mergeOver(&parent.levels[i]));
        let def = self.def.mergeOver(&parent.def);
        for l in &mut levels {
            *l = l.mergeOver(&def);
        }
        Self { def, levels }
    }
}

/// 母版或版式上的占位符定义。
#[derive(Debug, Clone)]
pub struct PlaceholderDef {
    pub phType: Option<String>,
    pub phIdx: Option<u32>,
    pub transform: Option<TransformEmu>,
    pub anchor: Option<TextAnchor>,
    pub insets: Option<[i64; 4]>,
    pub lstStyle: TextStyleLevels,
    pub fill: Option<FillStyle>,
    pub stroke: Option<StrokeStyle>,
    pub presetGeom: Option<String>,
}

/// 单个幻灯片母版的继承数据。
#[derive(Debug, Clone, Default)]
pub struct MasterCascade {
    pub partPath: String,
    pub theme: Theme,
    pub clrMap: ColorMap,
    pub background: Option<SlideBackground>,
    pub titleStyle: TextStyleLevels,
    pub bodyStyle: TextStyleLevels,
    pub otherStyle: TextStyleLevels,
    pub placeholders: Vec<PlaceholderDef>,
}

/// 单个幻灯片版式的继承数据。
#[derive(Debug, Clone, Default)]
pub struct LayoutCascade {
    pub partPath: String,
    pub name: String,
    pub kind: String,
    pub masterPart: String,
    pub clrMapOvr: Option<ColorMap>,
    pub background: Option<SlideBackground>,
    pub placeholders: Vec<PlaceholderDef>,
}

/// 整份演示文稿的不可变四级继承索引（打开时一次性建立）。
#[derive(Debug, Clone, Default)]
pub struct PresentationCascade {
    pub masters: BTreeMap<String, MasterCascade>,
    pub layouts: BTreeMap<String, LayoutCascade>,
    pub layoutOrder: Vec<String>,
    pub defaultTextStyle: TextStyleLevels,
}

impl PresentationCascade {
    pub fn primaryTheme(&self) -> Theme {
        self.masters
            .values()
            .next()
            .map(|m| m.theme.clone())
            .unwrap_or_default()
    }

    pub fn primaryThemePalette(&self) -> ThemePalette {
        themeToPalette(&self.primaryTheme())
    }

    pub fn resolveContext<'a>(
        &'a self,
        layoutPart: Option<&str>,
        slideClrMapOvr: Option<&'a ColorMap>,
    ) -> SlideResolveContext<'a> {
        let layout = layoutPart.and_then(|p| self.layouts.get(p));
        let master = layout
            .and_then(|l| self.masters.get(&l.masterPart))
            .or_else(|| self.masters.values().next());

        let clrMap = slideClrMapOvr
            .or_else(|| layout.and_then(|l| l.clrMapOvr.as_ref()))
            .or_else(|| master.map(|m| &m.clrMap));

        SlideResolveContext {
            master,
            layout,
            clrMap,
            defaultTextStyle: &self.defaultTextStyle,
        }
    }
}

/// 供单页解析期间快速查找主题色、母版/版式占位符与九级文本样式的只读上下文。
#[derive(Clone, Copy)]
pub struct SlideResolveContext<'a> {
    pub master: Option<&'a MasterCascade>,
    pub layout: Option<&'a LayoutCascade>,
    pub clrMap: Option<&'a ColorMap>,
    pub defaultTextStyle: &'a TextStyleLevels,
}

impl<'a> SlideResolveContext<'a> {
    pub fn effectiveClrMap(&self) -> ColorMap {
        self.clrMap.cloned().unwrap_or_default()
    }

    pub fn effectiveTheme(&self) -> Theme {
        self.master.map(|m| m.theme.clone()).unwrap_or_default()
    }

    pub fn resolveColor(&self, spec: &RawColorSpec, phClr: Option<Rgba>) -> Rgba {
        let defaultMap = ColorMap::default();
        let defaultTheme = Theme::default();
        let map = self.clrMap.unwrap_or(&defaultMap);
        let theme = self.master.map(|m| &m.theme).unwrap_or(&defaultTheme);
        spec.resolve(map, theme, phClr)
    }

    pub fn resolveBackground(&self, slideBg: Option<SlideBackground>) -> SlideBackground {
        if let Some(bg) = slideBg {
            return bg;
        }
        if let Some(bg) = self.layout.and_then(|l| l.background.clone()) {
            return bg;
        }
        if let Some(bg) = self.master.and_then(|m| m.background.clone()) {
            return bg;
        }
        let bgColor = self.resolveColor(
            &RawColorSpec {
                base: RawColorBase::Scheme("bg1".to_owned()),
                transforms: Vec::new(),
            },
            None,
        );
        SlideBackground::Solid {
            color: rgbaToHex(bgColor),
            alpha: rgbaAlpha(bgColor),
        }
    }

    /// 按 ECMA-376 规则回溯占位符：优先在 Layout 按 `(type, idx)` / `idx` / `type` 查找，再回退 Master。
    pub fn findPlaceholderPair(
        &self,
        ph: &PlaceholderRef,
    ) -> (Option<&'a PlaceholderDef>, Option<&'a PlaceholderDef>) {
        let layoutPh = self
            .layout
            .and_then(|l| matchPlaceholder(&l.placeholders, ph));
        let masterPh = self
            .master
            .and_then(|m| matchPlaceholder(&m.placeholders, ph));
        (layoutPh, masterPh)
    }

    pub fn resolvePlaceholderTransform(&self, ph: &PlaceholderRef) -> Option<TransformEmu> {
        let (lPh, mPh) = self.findPlaceholderPair(ph);
        lPh.and_then(|p| p.transform)
            .or_else(|| mPh.and_then(|p| p.transform))
    }

    pub fn resolvePlaceholderAnchor(&self, ph: &PlaceholderRef) -> Option<TextAnchor> {
        let (lPh, mPh) = self.findPlaceholderPair(ph);
        lPh.and_then(|p| p.anchor)
            .or_else(|| mPh.and_then(|p| p.anchor))
    }

    pub fn resolvePlaceholderFill(&self, ph: &PlaceholderRef) -> Option<FillStyle> {
        let (lPh, mPh) = self.findPlaceholderPair(ph);
        lPh.and_then(|p| p.fill.clone())
            .or_else(|| mPh.and_then(|p| p.fill.clone()))
    }

    pub fn resolvePlaceholderStroke(&self, ph: &PlaceholderRef) -> Option<StrokeStyle> {
        let (lPh, mPh) = self.findPlaceholderPair(ph);
        lPh.and_then(|p| p.stroke.clone())
            .or_else(|| mPh.and_then(|p| p.stroke.clone()))
    }

    /// 按四级继承合成段落级样式：
    /// `Presentation.defaultTextStyle → Master.txStyles → Master.ph.lstStyle → Layout.ph.lstStyle → Shape.lstStyle`。
    pub fn resolveTextLevel(
        &self,
        ph: Option<&PlaceholderRef>,
        shapeLstStyle: &TextStyleLevels,
        level: u8,
    ) -> TextLevelStyle {
        let mut acc = self.defaultTextStyle.forLevel(level);

        if let Some(m) = self.master {
            let masterTxStyle = match ph.and_then(|p| p.phType.as_deref()) {
                Some("title" | "ctrTitle") => &m.titleStyle,
                Some("body" | "subTitle" | "obj" | "tbl" | "chart" | "dgm" | "media") => {
                    &m.bodyStyle
                }
                Some(_) => &m.otherStyle,
                None => &m.otherStyle,
            };
            acc = masterTxStyle.forLevel(level).mergeOver(&acc);
        }

        if let Some(phRef) = ph {
            let (lPh, mPh) = self.findPlaceholderPair(phRef);
            if let Some(mp) = mPh {
                acc = mp.lstStyle.forLevel(level).mergeOver(&acc);
            }
            if let Some(lp) = lPh {
                acc = lp.lstStyle.forLevel(level).mergeOver(&acc);
            }
        }

        acc = shapeLstStyle.forLevel(level).mergeOver(&acc);

        // 若各级均未给出字号，按占位符类型兜底合理默认字号（符合 PowerPoint 规范）
        if acc.fontSizePt.is_none() {
            acc.fontSizePt = Some(match ph.and_then(|p| p.phType.as_deref()) {
                Some("title" | "ctrTitle") => 36.0,
                Some("subTitle") => 20.0,
                Some("sldNum" | "ftr" | "dt") => 12.0,
                _ => match level {
                    0 => 18.0,
                    1 => 16.0,
                    _ => 14.0,
                },
            });
        }
        if acc.color.is_none() {
            acc.color = Some(RawColorSpec {
                base: RawColorBase::Scheme("tx1".to_owned()),
                transforms: Vec::new(),
            });
        }
        acc
    }

    pub fn resolveGradientStop(
        &self,
        posRatio: f32,
        spec: &RawColorSpec,
        phClr: Option<Rgba>,
    ) -> GradientStopIr {
        let rgba = self.resolveColor(spec, phClr);
        GradientStopIr {
            position: posRatio.clamp(0.0, 1.0),
            color: rgbaToHex(rgba),
            alpha: rgbaAlpha(rgba),
        }
    }
}

fn matchPlaceholder<'a>(
    list: &'a [PlaceholderDef],
    target: &PlaceholderRef,
) -> Option<&'a PlaceholderDef> {
    // 1. 先按精确 (type, idx) 匹配
    if target.phIdx.is_some()
        && target.phType.is_some()
        && let Some(found) = list
            .iter()
            .find(|p| p.phIdx == target.phIdx && p.phType == target.phType)
    {
        return Some(found);
    }
    // 2. 再按 idx 匹配
    if let Some(idx) = target.phIdx
        && let Some(found) = list.iter().find(|p| p.phIdx == Some(idx))
    {
        return Some(found);
    }
    // 3. 最后按 type 匹配（兼容 ctrTitle -> title、obj -> body 等常见母版回退）
    if let Some(ref ty) = target.phType {
        if let Some(found) = list.iter().find(|p| p.phType.as_deref() == Some(ty.as_str())) {
            return Some(found);
        }
        let fallbackTy = match ty.as_str() {
            "ctrTitle" => Some("title"),
            "subTitle" | "obj" | "tbl" | "chart" | "dgm" | "pic" | "media" => Some("body"),
            _ => None,
        };
        if let Some(fb) = fallbackTy
            && let Some(found) = list.iter().find(|p| p.phType.as_deref() == Some(fb))
        {
            return Some(found);
        }
    }
    None
}

/// 解析 DrawingML 常见预设命名颜色（`a:prstClr`）。
pub fn presetNamedColor(name: &str) -> Option<Rgba> {
    let hex = match name.to_ascii_lowercase().as_str() {
        "black" => "000000",
        "white" => "FFFFFF",
        "red" => "FF0000",
        "lime" => "00FF00",
        "blue" => "0000FF",
        "yellow" => "FFFF00",
        "cyan" | "aqua" => "00FFFF",
        "magenta" | "fuchsia" => "FF00FF",
        "silver" => "C0C0C0",
        "gray" | "grey" => "808080",
        "maroon" => "800000",
        "olive" => "808000",
        "green" => "008000",
        "purple" => "800080",
        "teal" => "008080",
        "navy" => "000080",
        "orange" => "FFA500",
        "darkgray" | "darkgrey" => "A9A9A9",
        "lightgray" | "lightgrey" => "D3D3D3",
        "dimgray" | "dimgrey" => "696969",
        "darkred" => "8B0000",
        "darkblue" => "00008B",
        "darkgreen" => "006400",
        "gold" => "FFD700",
        "coral" => "FF7F50",
        "crimson" => "DC143C",
        "indigo" => "4B0082",
        "ivory" => "FFFFF0",
        "khaki" => "F0E68C",
        "lavender" => "E6E6FA",
        "lightblue" => "ADD8E6",
        "lightgreen" => "90EE90",
        "lightyellow" => "FFFFE0",
        "pink" => "FFC0CB",
        "plum" => "DDA0DD",
        "salmon" => "FA8072",
        "skyblue" => "87CEEB",
        "slateblue" => "6A5ACD",
        "slategray" | "slategrey" => "708090",
        "steelblue" => "4682B4",
        "tan" => "D2B48C",
        "tomato" => "FF6347",
        "turquoise" => "40E0D0",
        "violet" => "EE82EE",
        "wheat" => "F5DEB3",
        "whitesmoke" => "F5F5F5",
        _ => return None,
    };
    Rgba::fromHex(hex)
}
