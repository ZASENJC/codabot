//! 基于 `vello_cpu` 的 `Rasterizer` 实现与 Tile 图像编码（RGBA / PNG / JPEG）。

use crate::{
    error::DocError,
    render::{
        BlendMode, DisplayCommand, DisplayList, FillRule, Paint, Rasterizer, Rgba8, RgbaSurface,
        tileCache::TileFormat,
    },
};
use image::{ColorType, ImageEncoder, codecs::jpeg::JpegEncoder, codecs::png::PngEncoder};
use kurbo::{Affine, Cap, Join, Stroke};
use std::collections::HashSet;
use vello_cpu::{
    Image, ImageSource, PixelMetadata, Pixmap, RenderContext, Resources,
    color::{AlphaColor, Srgb},
    peniko::{
        self, ColorStop, ColorStops, Compose, Extend, Fill, Gradient, ImageAlphaType, ImageQuality,
        ImageSampler, Mix,
    },
};

const maxRasterDimension: u32 = 8192;
const defaultJpegQuality: u8 = 86;

/// 默认纯 Rust SIMD 2D 光栅化器（`vello_cpu 0.4`）。
#[derive(Debug, Default, Clone, Copy)]
pub struct VelloRasterizer;

impl Rasterizer for VelloRasterizer {
    fn rasterize(
        &self,
        list: &DisplayList,
        width: u32,
        height: u32,
        background: Rgba8,
        viewportTransform: Affine,
    ) -> Result<RgbaSurface, DocError> {
        if width == 0 || height == 0 || width > maxRasterDimension || height > maxRasterDimension {
            return Err(DocError::bad("光栅化尺寸超出允许范围"));
        }
        let w = width as u16;
        let h = height as u16;
        let mut ctx = RenderContext::new(w, h);
        let mut resources = Resources::new();

        for cmd in &list.commands {
            match cmd {
                DisplayCommand::PushClip { path, transform } => {
                    ctx.set_transform(viewportTransform * *transform);
                    ctx.push_clip_path(path);
                }
                DisplayCommand::PopClip => {
                    ctx.pop_clip();
                }
                DisplayCommand::PushLayer { opacity, blendMode } => {
                    let blend = toVelloBlend(*blendMode);
                    ctx.push_layer(None, Some(blend), Some(opacity.clamp(0.0, 1.0)), None, None);
                }
                DisplayCommand::PopLayer => {
                    ctx.pop_layer();
                }
                DisplayCommand::FillPath {
                    path,
                    transform,
                    paint,
                    fillRule,
                } => {
                    ctx.set_transform(viewportTransform * *transform);
                    ctx.set_fill_rule(match fillRule {
                        FillRule::NonZero => Fill::NonZero,
                        FillRule::EvenOdd => Fill::EvenOdd,
                    });
                    applyPaint(&mut ctx, paint);
                    ctx.fill_path(path);
                }
                DisplayCommand::StrokePath {
                    path,
                    transform,
                    paint,
                    stroke,
                } => {
                    ctx.set_transform(viewportTransform * *transform);
                    applyPaint(&mut ctx, paint);
                    let mut st = Stroke::new(stroke.width.max(0.0))
                        .with_miter_limit(stroke.miterLimit.max(1.0))
                        .with_caps(Cap::Butt)
                        .with_join(Join::Miter);
                    if !stroke.dashPattern.is_empty() {
                        st = st.with_dashes(stroke.dashOffset, stroke.dashPattern.clone());
                    }
                    ctx.set_stroke(st);
                    ctx.stroke_path(path);
                }
                DisplayCommand::FillRect {
                    rect,
                    transform,
                    paint,
                } => {
                    ctx.set_transform(viewportTransform * *transform);
                    applyPaint(&mut ctx, paint);
                    ctx.fill_rect(rect);
                }
                DisplayCommand::DrawGlyphOutlines {
                    glyphs,
                    transform,
                    paint,
                } => {
                    applyPaint(&mut ctx, paint);
                    ctx.set_fill_rule(Fill::NonZero);
                    for (path, origin) in glyphs {
                        let t = viewportTransform * *transform * Affine::translate((origin.x, origin.y));
                        ctx.set_transform(t);
                        ctx.fill_path(path);
                    }
                }
                DisplayCommand::DrawRgbaImage {
                    width: imgW,
                    height: imgH,
                    rgba,
                    destRect,
                    transform,
                    opacity,
                } => {
                    if *imgW == 0 || *imgH == 0 {
                        continue;
                    }
                    let expectedLen = (*imgW as usize)
                        .saturating_mul(*imgH as usize)
                        .saturating_mul(4);
                    if rgba.len() != expectedLen {
                        continue;
                    }
                    let sx = destRect.width() / (*imgW as f64);
                    let sy = destRect.height() / (*imgH as f64);
                    let imgTransform = viewportTransform
                        * *transform
                        * Affine::translate((destRect.x0, destRect.y0))
                        * Affine::scale_non_uniform(sx, sy);
                    let pixmap = Pixmap::from_parts(
                        rgba.as_ref().clone(),
                        (*imgW).min(u16::MAX as u32) as u16,
                        (*imgH).min(u16::MAX as u32) as u16,
                        PixelMetadata {
                            may_have_transparency: true,
                            alpha_type: ImageAlphaType::Alpha,
                        },
                    );
                    let imageBrush = Image {
                        image: ImageSource::Pixmap(std::sync::Arc::new(pixmap)),
                        sampler: ImageSampler {
                            x_extend: Extend::Pad,
                            y_extend: Extend::Pad,
                            quality: ImageQuality::Medium,
                            alpha: opacity.clamp(0.0, 1.0),
                        },
                    };
                    ctx.set_transform(imgTransform);
                    ctx.set_paint(imageBrush);
                    ctx.fill_rect(&kurbo::Rect::new(0.0, 0.0, *imgW as f64, *imgH as f64));
                }
            }
        }

        ctx.flush();
        let mut pixmap = Pixmap::new(w, h);
        let bg = toVelloColor(background);
        ctx.render_with(
            &mut pixmap,
            &mut resources,
            vello_cpu::RasterizerSettings {
                target_init: vello_cpu::TargetInit::Clear(bg),
                ..Default::default()
            },
        );
        let rgba = pixmap.take_rgba8(ImageAlphaType::Alpha);
        Ok(RgbaSurface {
            width,
            height,
            rgba,
        })
    }
}

fn toVelloColor(c: Rgba8) -> AlphaColor<Srgb> {
    AlphaColor::from_rgba8(c.r, c.g, c.b, c.a)
}

fn toVelloBlend(mode: BlendMode) -> peniko::BlendMode {
    let mix = match mode {
        BlendMode::Normal => Mix::Normal,
        BlendMode::Multiply => Mix::Multiply,
        BlendMode::Screen => Mix::Screen,
        BlendMode::Overlay => Mix::Overlay,
        BlendMode::Darken => Mix::Darken,
        BlendMode::Lighten => Mix::Lighten,
    };
    peniko::BlendMode::new(mix, Compose::SrcOver)
}

fn applyPaint(ctx: &mut RenderContext, paint: &Paint) {
    match paint {
        Paint::Solid(c) => {
            ctx.set_paint(toVelloColor(*c));
        }
        Paint::LinearGradient { start, end, stops } => {
            let colorStops: Vec<ColorStop> = stops
                .iter()
                .map(|s| ColorStop::from((s.offset, toVelloColor(s.color))))
                .collect();
            let grad = Gradient::new_linear(*start, *end)
                .with_extend(Extend::Pad)
                .with_stops(ColorStops::from(colorStops.as_slice()));
            ctx.set_paint(grad);
        }
        Paint::RadialGradient {
            center,
            radius,
            stops,
        } => {
            let colorStops: Vec<ColorStop> = stops
                .iter()
                .map(|s| ColorStop::from((s.offset, toVelloColor(s.color))))
                .collect();
            let grad = Gradient::new_radial(*center, *radius)
                .with_extend(Extend::Pad)
                .with_stops(ColorStops::from(colorStops.as_slice()));
            ctx.set_paint(grad);
        }
    }
}

/// 根据 Tile 内容特征在 PNG（线稿/文字）与 JPEG（照片密集）间择优，或遵从调用方显式指定格式。
pub fn chooseOptimalTileFormat(
    rgba: &[u8],
    width: u32,
    height: u32,
    requested: Option<TileFormat>,
) -> TileFormat {
    if let Some(fmt) = requested {
        return fmt;
    }
    // 抽样最多 1024 个像素判断颜色熵：颜色种类丰富且不透明时更适合 JPEG，否则线稿/文字用 PNG
    let pixelCount = (width as usize).saturating_mul(height as usize);
    if pixelCount == 0 || rgba.len() < pixelCount * 4 {
        return TileFormat::Png;
    }
    let step = (pixelCount / 1024).max(1);
    let mut quantizedColors: HashSet<u16> = HashSet::new();
    let mut hasAlpha = false;
    let mut idx = 0usize;
    while idx < pixelCount {
        let off = idx * 4;
        let r = rgba[off];
        let g = rgba[off + 1];
        let b = rgba[off + 2];
        let a = rgba[off + 3];
        if a < 250 {
            hasAlpha = true;
        }
        let q = (((r >> 3) as u16) << 10) | (((g >> 3) as u16) << 5) | ((b >> 3) as u16);
        quantizedColors.insert(q);
        idx += step;
    }
    if !hasAlpha && quantizedColors.len() > 220 {
        TileFormat::Jpeg
    } else {
        TileFormat::Png
    }
}

/// 把未预乘 RGBA8 像素编码为目标 Tile 传输字节（RGBA / PNG / JPEG）。
pub fn encodeTileBytes(
    rgba: &[u8],
    width: u32,
    height: u32,
    format: TileFormat,
) -> Result<Vec<u8>, DocError> {
    let expected = (width as usize).saturating_mul(height as usize).saturating_mul(4);
    if rgba.len() != expected {
        return Err(DocError::bad("Tile 像素缓冲区长度与宽高不匹配"));
    }
    match format {
        TileFormat::Rgba => Ok(rgba.to_vec()),
        TileFormat::Png => {
            let mut out = Vec::with_capacity(expected / 4);
            let encoder = PngEncoder::new(&mut out);
            encoder
                .write_image(rgba, width, height, ColorType::Rgba8.into())
                .map_err(|_| DocError::bad("编码 PNG Tile 失败"))?;
            Ok(out)
        }
        TileFormat::Jpeg => {
            let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
            for px in rgba.as_chunks::<4>().0 {
                let a = px[3] as u16;
                let inv = 255 - a;
                let r = ((px[0] as u16 * a + 255 * inv) / 255) as u8;
                let g = ((px[1] as u16 * a + 255 * inv) / 255) as u8;
                let b = ((px[2] as u16 * a + 255 * inv) / 255) as u8;
                rgb.push(r);
                rgb.push(g);
                rgb.push(b);
            }
            let mut out = Vec::with_capacity(rgb.len() / 6);
            let mut encoder = JpegEncoder::new_with_quality(&mut out, defaultJpegQuality);
            encoder
                .encode(&rgb, width, height, ColorType::Rgb8.into())
                .map_err(|_| DocError::bad("编码 JPEG Tile 失败"))?;
            Ok(out)
        }
    }
}
