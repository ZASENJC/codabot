//! 基于 `harfrust` + `skrifa` 的字形整形与有界轮廓缓存。
//!
//! 遵循 `docs/codaDocsCoreDesign.md` §8.3：
//! - `harfrust` 执行 OpenType / AAT 字形整形；
//! - `skrifa` 读取字体垂直度量与字形轮廓（转换为 `kurbo::BezPath`）；
//! - 字形轮廓缓存键为 `(fontId, glyphId, quantizedSizeTenths, subpixelQuarter)`，按字节预算 LRU 淘汰。

use crate::text::{fontProvider::FontDataRef, layout::TextDirection};
use kurbo::{BezPath, Point};
use parking_lot::Mutex;
use skrifa::{
    FontRef, MetadataProvider,
    instance::{LocationRef, Size},
    outline::{DrawSettings, OutlinePen},
    prelude::GlyphId as SkrifaGlyphId,
};
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

/// 默认字形缓存内存上限（16 MiB，计入会话子进程内存预算）。
const defaultGlyphCacheBytes: usize = 16 * 1024 * 1024;

/// 字体垂直排版度量（单位：pt / px，已按字号缩放）。
#[derive(Debug, Clone, Copy)]
pub struct FontMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub leading: f32,
    pub unitsPerEm: u16,
}

/// 整形后的单个字形位置。
#[derive(Debug, Clone, Copy)]
pub struct ShapedGlyph {
    pub glyphId: u32,
    pub cluster: u32,
    pub xAdvance: f32,
    pub yAdvance: f32,
    pub xOffset: f32,
    pub yOffset: f32,
}

/// 整形后的单段文本字形串。
#[derive(Debug, Clone)]
pub struct ShapedRun {
    pub font: FontDataRef,
    pub fontSize: f32,
    pub direction: TextDirection,
    pub metrics: FontMetrics,
    pub glyphs: Vec<ShapedGlyph>,
    pub totalAdvance: f32,
}

/// 字形轮廓缓存键（量化字号到 0.1px，亚像素位置量化为 0..3 四分档）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GlyphCacheKey {
    pub fontId: u64,
    pub glyphId: u32,
    pub sizeTenths: u32,
    pub subpixelQuarter: u8,
}

/// 文本整形抽象接口。
pub trait Shaper: Send + Sync {
    fn shapeRun(
        &self,
        text: &str,
        font: &FontDataRef,
        fontSize: f32,
        direction: TextDirection,
    ) -> ShapedRun;

    fn glyphOutline(
        &self,
        font: &FontDataRef,
        glyphId: u32,
        fontSize: f32,
        subpixelOffset: f32,
    ) -> Option<Arc<BezPath>>;
}

struct GlyphCacheState {
    map: HashMap<GlyphCacheKey, (Arc<BezPath>, usize)>,
    order: VecDeque<GlyphCacheKey>,
    usedBytes: usize,
    budgetBytes: usize,
}

impl GlyphCacheState {
    fn new(budgetBytes: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            usedBytes: 0,
            budgetBytes: budgetBytes.max(512 * 1024),
        }
    }

    fn get(&mut self, key: &GlyphCacheKey) -> Option<Arc<BezPath>> {
        self.map.get(key).map(|(p, _)| Arc::clone(p))
    }

    fn insert(&mut self, key: GlyphCacheKey, path: Arc<BezPath>) {
        let estBytes = path.elements().len() * 32 + 64;
        if estBytes > self.budgetBytes {
            return;
        }
        if let Some((_, oldBytes)) = self.map.remove(&key) {
            self.usedBytes = self.usedBytes.saturating_sub(oldBytes);
        }
        while self.usedBytes + estBytes > self.budgetBytes {
            let Some(evict) = self.order.pop_front() else {
                break;
            };
            if let Some((_, bytes)) = self.map.remove(&evict) {
                self.usedBytes = self.usedBytes.saturating_sub(bytes);
            }
        }
        self.map.insert(key, (path, estBytes));
        self.order.push_back(key);
        self.usedBytes += estBytes;
    }
}

/// 基于 `harfrust` + `skrifa` 的默认整形器实现。
pub struct HarfRustShaper {
    outlineCache: Mutex<GlyphCacheState>,
}

impl Default for HarfRustShaper {
    fn default() -> Self {
        Self::new(defaultGlyphCacheBytes)
    }
}

impl HarfRustShaper {
    pub fn new(cacheBudgetBytes: usize) -> Self {
        Self {
            outlineCache: Mutex::new(GlyphCacheState::new(cacheBudgetBytes)),
        }
    }

    pub fn cachedBytes(&self) -> usize {
        self.outlineCache.lock().usedBytes
    }
}

impl Shaper for HarfRustShaper {
    fn shapeRun(
        &self,
        text: &str,
        font: &FontDataRef,
        fontSize: f32,
        direction: TextDirection,
    ) -> ShapedRun {
        let clampedSize = fontSize.clamp(1.0, 2048.0);
        let metrics = readFontMetrics(font, clampedSize);
        if text.is_empty() {
            return ShapedRun {
                font: font.clone(),
                fontSize: clampedSize,
                direction,
                metrics,
                glyphs: Vec::new(),
                totalAdvance: 0.0,
            };
        }

        let cloned = Arc::clone(&font.data);
        let fontArc: Arc<dyn AsRef<[u8]> + Send + Sync> = cloned;
        let Some(hrFont) = harfrust::Font::new(fontArc, font.faceIndex) else {
            return fallbackApproxRun(text, font, clampedSize, direction, metrics);
        };
        let shaperFont = harfrust::ShaperFont::new(&hrFont);
        let mut buffer = harfrust::Buffer::new();
        buffer.push_str(text);
        buffer.set_direction(match direction {
            TextDirection::Ltr => harfrust::Direction::LeftToRight,
            TextDirection::Rtl => harfrust::Direction::RightToLeft,
        });
        buffer.guess_segment_properties();
        if harfrust::shape(&shaperFont, &mut buffer, harfrust::ShapeOptions::default()).is_err() {
            return fallbackApproxRun(text, font, clampedSize, direction, metrics);
        }

        let scale = clampedSize / (metrics.unitsPerEm.max(1) as f32);
        let infos = buffer.glyph_infos();
        let positions = buffer.glyph_positions();
        let mut glyphs = Vec::with_capacity(infos.len());
        let mut totalAdvance = 0.0f32;
        for (info, pos) in infos.iter().zip(positions.iter()) {
            let xAdv = (pos.x_advance as f32) * scale;
            let yAdv = (pos.y_advance as f32) * scale;
            let xOff = (pos.x_offset as f32) * scale;
            let yOff = (pos.y_offset as f32) * scale;
            totalAdvance += xAdv;
            glyphs.push(ShapedGlyph {
                glyphId: info.glyph_id,
                cluster: info.cluster,
                xAdvance: xAdv,
                yAdvance: yAdv,
                xOffset: xOff,
                yOffset: yOff,
            });
        }

        ShapedRun {
            font: font.clone(),
            fontSize: clampedSize,
            direction,
            metrics,
            glyphs,
            totalAdvance,
        }
    }

    fn glyphOutline(
        &self,
        font: &FontDataRef,
        glyphId: u32,
        fontSize: f32,
        subpixelOffset: f32,
    ) -> Option<Arc<BezPath>> {
        let clampedSize = fontSize.clamp(1.0, 2048.0);
        let frac = subpixelOffset.rem_euclid(1.0);
        let subpixelQuarter = ((frac * 4.0).floor() as u8).min(3);
        let key = GlyphCacheKey {
            fontId: font.fontId,
            glyphId,
            sizeTenths: (clampedSize * 10.0).round() as u32,
            subpixelQuarter,
        };

        if let Some(hit) = self.outlineCache.lock().get(&key) {
            return Some(hit);
        }

        let fontRef = FontRef::from_index(&font.data, font.faceIndex).ok()?;
        let outlines = fontRef.outline_glyphs();
        let outline = outlines.get(SkrifaGlyphId::new(glyphId))?;
        let settings = DrawSettings::unhinted(Size::new(clampedSize), LocationRef::default());
        let mut pen = KurboPen {
            path: BezPath::new(),
            xShift: (subpixelQuarter as f64) * 0.25,
        };
        outline.draw(settings, &mut pen).ok()?;
        let arc = Arc::new(pen.path);
        self.outlineCache.lock().insert(key, Arc::clone(&arc));
        Some(arc)
    }
}

fn readFontMetrics(font: &FontDataRef, fontSize: f32) -> FontMetrics {
    if let Ok(fontRef) = FontRef::from_index(&font.data, font.faceIndex) {
        let m = fontRef.metrics(Size::new(fontSize), LocationRef::default());
        return FontMetrics {
            ascent: m.ascent,
            descent: m.descent,
            leading: m.leading,
            unitsPerEm: m.units_per_em.max(1),
        };
    }
    FontMetrics {
        ascent: fontSize * 0.85,
        descent: -fontSize * 0.15,
        leading: fontSize * 0.1,
        unitsPerEm: 1000,
    }
}

fn fallbackApproxRun(
    text: &str,
    font: &FontDataRef,
    fontSize: f32,
    direction: TextDirection,
    metrics: FontMetrics,
) -> ShapedRun {
    let mut glyphs = Vec::with_capacity(text.chars().count());
    let mut totalAdvance = 0.0f32;
    for (byteIdx, ch) in text.char_indices() {
        let adv = if ch.is_ascii() {
            fontSize * 0.55
        } else {
            fontSize
        };
        totalAdvance += adv;
        glyphs.push(ShapedGlyph {
            glyphId: 0,
            cluster: byteIdx as u32,
            xAdvance: adv,
            yAdvance: 0.0,
            xOffset: 0.0,
            yOffset: 0.0,
        });
    }
    ShapedRun {
        font: font.clone(),
        fontSize,
        direction,
        metrics,
        glyphs,
        totalAdvance,
    }
}

struct KurboPen {
    path: BezPath,
    xShift: f64,
}

impl OutlinePen for KurboPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(Point::new(x as f64 + self.xShift, -(y as f64)));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(Point::new(x as f64 + self.xShift, -(y as f64)));
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.path.quad_to(
            Point::new(cx0 as f64 + self.xShift, -(cy0 as f64)),
            Point::new(x as f64 + self.xShift, -(y as f64)),
        );
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.path.curve_to(
            Point::new(cx0 as f64 + self.xShift, -(cy0 as f64)),
            Point::new(cx1 as f64 + self.xShift, -(cy1 as f64)),
            Point::new(x as f64 + self.xShift, -(y as f64)),
        );
    }

    fn close(&mut self) {
        self.path.close_path();
    }
}
