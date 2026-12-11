//! DrawingML 主题（`a:clrScheme` / `a:fontScheme`）、色彩变换与 EMU / Twip / Pt / Px 单位换算。

use crate::{
    error::DocError,
    ooxml::opc::{localName, validateSafeXml},
};
use quick_xml::{Reader, XmlVersion, events::Event};
use serde::{Deserialize, Serialize};

/// 1 英寸对应的 EMU 数（ECMA-376 标准）。
pub const emuPerInch: f64 = 914_400.0;
/// 1 磅（pt）对应的 EMU 数。
pub const emuPerPt: f64 = 12_700.0;
/// 1 磅（pt）对应的 Twip 数（1/20 pt）。
pub const twipPerPt: f64 = 20.0;

pub fn emuToPt(emu: i64) -> f64 {
    emu as f64 / emuPerPt
}

pub fn ptToEmu(pt: f64) -> i64 {
    (pt * emuPerPt).round() as i64
}

pub fn twipToPt(twip: i64) -> f64 {
    twip as f64 / twipPerPt
}

pub fn ptToTwip(pt: f64) -> i64 {
    (pt * twipPerPt).round() as i64
}

pub fn emuToPx(emu: i64, dpi: f64) -> f64 {
    (emu as f64 / emuPerInch) * dpi
}

pub fn ptToPx(pt: f64, dpi: f64) -> f64 {
    (pt / 72.0) * dpi
}

/// 8-bit sRGBA 颜色。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub fn fromHex(hex: &str) -> Option<Self> {
        let s = hex.trim().trim_start_matches('#');
        if !s.is_ascii() {
            return None;
        }
        if s.len() == 6 {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            Some(Self::new(r, g, b, 255))
        } else if s.len() == 8 {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            let a = u8::from_str_radix(&s[6..8], 16).ok()?;
            Some(Self::new(r, g, b, a))
        } else {
            None
        }
    }

    /// 应用一组 DrawingML 色彩变换（参数均为 OOXML `1/100000` 百分比单位，如 `50000` = 50%）。
    pub fn applyTransforms(self, transforms: &[ColorTransform]) -> Self {
        let mut r = f64::from(self.r) / 255.0;
        let mut g = f64::from(self.g) / 255.0;
        let mut b = f64::from(self.b) / 255.0;
        let mut a = f64::from(self.a) / 255.0;

        for t in transforms {
            match *t {
                ColorTransform::Tint(v) => {
                    let f = (v as f64 / 100_000.0).clamp(0.0, 1.0);
                    r = r * f + (1.0 - f);
                    g = g * f + (1.0 - f);
                    b = b * f + (1.0 - f);
                }
                ColorTransform::Shade(v) => {
                    let f = (v as f64 / 100_000.0).clamp(0.0, 1.0);
                    r *= f;
                    g *= f;
                    b *= f;
                }
                ColorTransform::LumMod(v) => {
                    let (h, s, l) = rgbToHsl(r, g, b);
                    let nextL = (l * (v as f64 / 100_000.0)).clamp(0.0, 1.0);
                    (r, g, b) = hslToRgb(h, s, nextL);
                }
                ColorTransform::LumOff(v) => {
                    let (h, s, l) = rgbToHsl(r, g, b);
                    let nextL = (l + (v as f64 / 100_000.0)).clamp(0.0, 1.0);
                    (r, g, b) = hslToRgb(h, s, nextL);
                }
                ColorTransform::SatMod(v) => {
                    let (h, s, l) = rgbToHsl(r, g, b);
                    let nextS = (s * (v as f64 / 100_000.0)).clamp(0.0, 1.0);
                    (r, g, b) = hslToRgb(h, nextS, l);
                }
                ColorTransform::Alpha(v) => {
                    a = (v as f64 / 100_000.0).clamp(0.0, 1.0);
                }
            }
        }

        Self::new(
            (r.clamp(0.0, 1.0) * 255.0).round() as u8,
            (g.clamp(0.0, 1.0) * 255.0).round() as u8,
            (b.clamp(0.0, 1.0) * 255.0).round() as u8,
            (a.clamp(0.0, 1.0) * 255.0).round() as u8,
        )
    }
}

/// DrawingML 色彩变换原语（单位为 OOXML 1/100000 百分比）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorTransform {
    Tint(i32),
    Shade(i32),
    LumMod(i32),
    LumOff(i32),
    SatMod(i32),
    Alpha(i32),
}

fn rgbToHsl(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    if (max - min).abs() < f64::EPSILON {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - r).abs() < f64::EPSILON {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < f64::EPSILON {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    (h, s, l)
}

fn hslToRgb(h: f64, s: f64, l: f64) -> (f64, f64, f64) {
    if s <= f64::EPSILON {
        return (l, l, l);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue2rgb = |mut t: f64| -> f64 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            return p + (q - p) * 6.0 * t;
        }
        if t < 0.5 {
            return q;
        }
        if t < 2.0 / 3.0 {
            return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
        }
        p
    };
    (hue2rgb(h + 1.0 / 3.0), hue2rgb(h), hue2rgb(h - 1.0 / 3.0))
}

/// 12 槽 DrawingML 主题色表（`a:clrScheme`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ThemeColorScheme {
    pub name: String,
    pub dk1: Option<Rgba>,
    pub lt1: Option<Rgba>,
    pub dk2: Option<Rgba>,
    pub lt2: Option<Rgba>,
    pub accent1: Option<Rgba>,
    pub accent2: Option<Rgba>,
    pub accent3: Option<Rgba>,
    pub accent4: Option<Rgba>,
    pub accent5: Option<Rgba>,
    pub accent6: Option<Rgba>,
    pub hlink: Option<Rgba>,
    pub folHlink: Option<Rgba>,
}

/// DrawingML 主题字体方案（`a:fontScheme`：主标题 / 正文 × 拉丁 / 东亚 / 复杂脚本）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ThemeFontScheme {
    pub name: String,
    pub majorLatin: Option<String>,
    pub majorEa: Option<String>,
    pub majorCs: Option<String>,
    pub minorLatin: Option<String>,
    pub minorEa: Option<String>,
    pub minorCs: Option<String>,
}

/// 解析后的 OOXML 主题对象。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Theme {
    pub colors: ThemeColorScheme,
    pub fonts: ThemeFontScheme,
}

/// 解析 `theme/theme1.xml`（经 `validateSafeXml` 预检）。
pub fn parseThemeXml(xml: &[u8]) -> Result<Theme, DocError> {
    validateSafeXml(xml)?;
    let mut reader = Reader::from_reader(xml);
    let mut theme = Theme::default();

    let mut inClrScheme = false;
    let mut currentSlot: Option<&'static str> = None;
    let mut inMajorFont = false;
    let mut inMinorFont = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let qname = e.name();
                let name = localName(qname.as_ref());
                match name {
                    "clrScheme" => {
                        inClrScheme = true;
                        theme.colors.name = readAttr(e, "name").unwrap_or_default();
                    }
                    "fontScheme" => {
                        theme.fonts.name = readAttr(e, "name").unwrap_or_default();
                    }
                    "majorFont" => inMajorFont = true,
                    "minorFont" => inMinorFont = true,
                    _ if inClrScheme => {
                        if let Some(slot) = matchColorSlot(name) {
                            currentSlot = Some(slot);
                        } else if let Some(slot) = currentSlot
                            && let Some(rgba) = parseColorElement(name, e)
                        {
                            setColorSlot(&mut theme.colors, slot, rgba);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let qname = e.name();
                let name = localName(qname.as_ref());
                if inClrScheme
                    && let Some(slot) = currentSlot
                    && let Some(rgba) = parseColorElement(name, e)
                {
                    setColorSlot(&mut theme.colors, slot, rgba);
                } else if inMajorFont {
                    applyFontElement(name, e, true, &mut theme.fonts);
                } else if inMinorFont {
                    applyFontElement(name, e, false, &mut theme.fonts);
                }
            }
            Ok(Event::End(ref e)) => {
                let qname = e.name();
                let name = localName(qname.as_ref());
                match name {
                    "clrScheme" => {
                        inClrScheme = false;
                        currentSlot = None;
                    }
                    "majorFont" => inMajorFont = false,
                    "minorFont" => inMinorFont = false,
                    _ if inClrScheme && matchColorSlot(name).is_some() => {
                        currentSlot = None;
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => {
                return Err(DocError::new(400, "MALFORMED", "主题 XML 解析失败"));
            }
        }
    }
    Ok(theme)
}

fn readAttr(e: &quick_xml::events::BytesStart<'_>, target: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        if localName(attr.key.as_ref()) == target
            && let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0)
        {
            return Some(val.into_owned());
        }
    }
    None
}

fn matchColorSlot(name: &str) -> Option<&'static str> {
    match name {
        "dk1" => Some("dk1"),
        "lt1" => Some("lt1"),
        "dk2" => Some("dk2"),
        "lt2" => Some("lt2"),
        "accent1" => Some("accent1"),
        "accent2" => Some("accent2"),
        "accent3" => Some("accent3"),
        "accent4" => Some("accent4"),
        "accent5" => Some("accent5"),
        "accent6" => Some("accent6"),
        "hlink" => Some("hlink"),
        "folHlink" => Some("folHlink"),
        _ => None,
    }
}

fn parseColorElement(name: &str, e: &quick_xml::events::BytesStart<'_>) -> Option<Rgba> {
    match name {
        "srgbClr" => readAttr(e, "val").and_then(|v| Rgba::fromHex(&v)),
        "sysClr" => readAttr(e, "lastClr").and_then(|v| Rgba::fromHex(&v)),
        _ => None,
    }
}

fn setColorSlot(colors: &mut ThemeColorScheme, slot: &str, rgba: Rgba) {
    match slot {
        "dk1" => colors.dk1 = Some(rgba),
        "lt1" => colors.lt1 = Some(rgba),
        "dk2" => colors.dk2 = Some(rgba),
        "lt2" => colors.lt2 = Some(rgba),
        "accent1" => colors.accent1 = Some(rgba),
        "accent2" => colors.accent2 = Some(rgba),
        "accent3" => colors.accent3 = Some(rgba),
        "accent4" => colors.accent4 = Some(rgba),
        "accent5" => colors.accent5 = Some(rgba),
        "accent6" => colors.accent6 = Some(rgba),
        "hlink" => colors.hlink = Some(rgba),
        "folHlink" => colors.folHlink = Some(rgba),
        _ => {}
    }
}

fn applyFontElement(
    name: &str,
    e: &quick_xml::events::BytesStart<'_>,
    major: bool,
    fonts: &mut ThemeFontScheme,
) {
    let Some(typeface) = readAttr(e, "typeface").filter(|s| !s.is_empty()) else {
        return;
    };
    match (major, name) {
        (true, "latin") => fonts.majorLatin = Some(typeface),
        (true, "ea") => fonts.majorEa = Some(typeface),
        (true, "cs") => fonts.majorCs = Some(typeface),
        (false, "latin") => fonts.minorLatin = Some(typeface),
        (false, "ea") => fonts.minorEa = Some(typeface),
        (false, "cs") => fonts.minorCs = Some(typeface),
        _ => {}
    }
}
