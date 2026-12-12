//! PPT 幻灯片渲染引擎：`SlideIR → DisplayList → VelloRasterizer` 与原生 PDF 导出（`CDT-D6`）。
//!
//! 职责：
//! - 缩略图、只读预览、放映、画布 `fileNode` 首图与 Agent `docRender` 统一经本模块出图；
//! - 完整绘制背景（纯色/线性渐变/径向渐变/图片）、187 种预设形状与自定义几何、描边与虚线、
//!   富文本（`codaDocs::text` 字形整形、中文断行避头尾、项目符号、对齐、垂直锚定、自动缩字）、
//!   图片裁剪、表格、递归组合空间、SmartArt 形状树与原生对象回退图/占位框；
//! - 在启用 `pdf` feature 时，基于 `krilla 0.8.2` 导出高保真多页 PDF（含准确页面比例、书签大纲与元数据）。

use crate::{
    error::DocError,
    ooxml::theme::{Rgba, emuToPt},
    ppt::{
        ir::{
            BulletStyle, CropRect, FillStyle, GradientStopIr, PathFillMode, SlideBackground,
            SlideElement, SlideIr, StrokeStyle as PptStrokeStyle, TextAlign, TextAnchor,
            TextAutofit, TextBodyIr, TransformEmu,
        },
        presetGeom::evaluateShapeGeometryForRender,
    },
    render::{
        DisplayCommand, DisplayList, FillRule, GradientStop, Paint, Rasterizer, Rgba8,
        StrokeStyle as RenderStrokeStyle, TileFormat, VelloRasterizer, chooseOptimalTileFormat,
        encodeTileBytes,
    },
    text::{
        FontDescriptor, FontStyleKind, HarfRustShaper, LineBreakOptions, Shaper,
        SystemFontProvider, hasStrongNonLatinScript, layoutParagraph, pickFontSampleChar,
    },
};
use kurbo::{Affine, BezPath, Point, Rect};
use std::sync::Arc;

/// 将幻灯片构建为与光栅后端解耦的 2D `DisplayList`（坐标系单位：pt，`0..slideW × 0..slideH`）。
pub fn buildSlideDisplayList<F>(
    slide: &SlideIr,
    slideWidthEmu: i64,
    slideHeightEmu: i64,
    loadAsset: &mut F,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
) -> DisplayList
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    let wPt = emuToPt(slideWidthEmu).max(1.0);
    let hPt = emuToPt(slideHeightEmu).max(1.0);
    let mut list = DisplayList::new();

    // 1. 背景层
    let slideRect = Rect::new(0.0, 0.0, wPt, hPt);
    match &slide.background {
        SlideBackground::Solid { color, alpha } => {
            list.push(DisplayCommand::FillRect {
                rect: slideRect,
                transform: Affine::IDENTITY,
                paint: Paint::Solid(hexToRgba8(color, *alpha)),
            });
        }
        SlideBackground::LinearGradient { angleDeg, stops } => {
            list.push(DisplayCommand::FillRect {
                rect: slideRect,
                transform: Affine::IDENTITY,
                paint: buildLinearGradientPaint(wPt, hPt, *angleDeg, stops),
            });
        }
        SlideBackground::RadialGradient { stops } => {
            list.push(DisplayCommand::FillRect {
                rect: slideRect,
                transform: Affine::IDENTITY,
                paint: buildRadialGradientPaint(wPt, hPt, stops),
            });
        }
        SlideBackground::Image { assetId, alpha } => {
            list.push(DisplayCommand::FillRect {
                rect: slideRect,
                transform: Affine::IDENTITY,
                paint: Paint::Solid(Rgba8::WHITE),
            });
            if let Some(bytes) = loadAsset(assetId) {
                pushDecodedImage(
                    &mut list,
                    &bytes,
                    slideRect,
                    Affine::IDENTITY,
                    None,
                    *alpha,
                );
            }
        }
    }

    // 2. 按 Z 序绘制所有元素
    for el in &slide.elements {
        renderElement(
            el,
            Affine::IDENTITY,
            &mut list,
            loadAsset,
            fontProvider,
            shaper,
        );
    }

    list
}

fn renderElement<F>(
    el: &SlideElement,
    parentTransform: Affine,
    list: &mut DisplayList,
    loadAsset: &mut F,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
) where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    match el {
        SlideElement::Shape {
            transform,
            geometry,
            fill,
            stroke,
            textBody,
            ..
        } => {
            let wPt = emuToPt(transform.cx).max(1.0);
            let hPt = emuToPt(transform.cy).max(1.0);
            let localXf = elementAffine(*transform);
            let xf = parentTransform * localXf;

            let eval = evaluateShapeGeometryForRender(geometry, wPt, hPt);

            // 填充与描边各子路径
            for sub in &eval.paths {
                if sub.fillMode != PathFillMode::None
                    && let Some(f) = fill
                    && !matches!(f, FillStyle::None)
                {
                    if let FillStyle::Picture { assetId, alpha } = f {
                        if let Some(bytes) = loadAsset(assetId) {
                            list.push(DisplayCommand::PushClip {
                                path: sub.bezPath.clone(),
                                transform: xf,
                            });
                            pushDecodedImage(
                                list,
                                &bytes,
                                Rect::new(0.0, 0.0, wPt, hPt),
                                xf,
                                None,
                                *alpha,
                            );
                            list.push(DisplayCommand::PopClip);
                        }
                    } else if let Some(paint) =
                        fillToPaint(f, wPt, hPt, sub.fillMode)
                    {
                        list.push(DisplayCommand::FillPath {
                            path: sub.bezPath.clone(),
                            transform: xf,
                            paint,
                            fillRule: FillRule::NonZero,
                        });
                    }
                }

                if sub.stroke
                    && let Some(st) = stroke
                {
                    let rStroke = toRenderStroke(st);
                    let color = hexToRgba8(&st.color, st.alpha);
                    list.push(DisplayCommand::StrokePath {
                        path: sub.bezPath.clone(),
                        transform: xf,
                        paint: Paint::Solid(color),
                        stroke: rStroke,
                    });
                }
            }

            // 文本正文（在 textRect 减去内边距的框内排版）
            if let Some(tb) = textBody {
                let boxRect = Rect::new(
                    wPt * f64::from(eval.textRect.l),
                    hPt * f64::from(eval.textRect.t),
                    wPt * f64::from(eval.textRect.r),
                    hPt * f64::from(eval.textRect.b),
                );
                // 文本不受 flipH/flipV 镜像反转（保持可读），仍跟随旋转
                let textXf = parentTransform * elementTextAffine(*transform);
                renderTextBody(tb, boxRect, textXf, list, fontProvider, shaper);
            }
        }
        SlideElement::Image {
            transform,
            assetId,
            cropRect,
            ..
        } => {
            let wPt = emuToPt(transform.cx).max(1.0);
            let hPt = emuToPt(transform.cy).max(1.0);
            let xf = parentTransform * elementAffine(*transform);
            let dest = Rect::new(0.0, 0.0, wPt, hPt);
            if let Some(bytes) = loadAsset(assetId) {
                pushDecodedImage(list, &bytes, dest, xf, *cropRect, 1.0);
            } else {
                drawPlaceholderBox(list, dest, xf, "图片资源缺失", fontProvider, shaper);
            }
        }
        SlideElement::Table {
            transform,
            colWidthsEmu,
            rows,
            ..
        } => {
            let wPt = emuToPt(transform.cx).max(1.0);
            let hPt = emuToPt(transform.cy).max(1.0);
            let xf = parentTransform * elementAffine(*transform);

            let colPts: Vec<f64> = if colWidthsEmu.is_empty() {
                let n = rows.first().map(|r| r.cells.len()).unwrap_or(1).max(1);
                vec![wPt / n as f64; n]
            } else {
                let rawSum: f64 = colWidthsEmu.iter().map(|&c| emuToPt(c).max(8.0)).sum();
                let scale = if rawSum > 1.0 { wPt / rawSum } else { 1.0 };
                colWidthsEmu
                    .iter()
                    .map(|&c| emuToPt(c).max(8.0) * scale)
                    .collect()
            };

            let rowPts: Vec<f64> = if rows.is_empty() {
                Vec::new()
            } else {
                let rawSum: f64 = rows.iter().map(|r| emuToPt(r.heightEmu).max(16.0)).sum();
                let scale = if rawSum > hPt && rawSum > 1.0 {
                    hPt / rawSum
                } else {
                    1.0
                };
                rows.iter()
                    .map(|r| emuToPt(r.heightEmu).max(16.0) * scale)
                    .collect()
            };

            let mut curY = 0.0f64;
            for (rIdx, row) in rows.iter().enumerate() {
                let rh = rowPts.get(rIdx).copied().unwrap_or(24.0);
                let mut curX = 0.0f64;
                for (cIdx, cell) in row.cells.iter().enumerate() {
                    let cw = colPts.get(cIdx).copied().unwrap_or(60.0);
                    if cell.hMerge || cell.vMerge {
                        curX += cw;
                        continue;
                    }
                    let spanW: f64 = colPts
                        .iter()
                        .skip(cIdx)
                        .take((cell.gridSpan as usize).max(1))
                        .sum::<f64>()
                        .max(cw);
                    let spanH: f64 = rowPts
                        .iter()
                        .skip(rIdx)
                        .take((cell.rowSpan as usize).max(1))
                        .sum::<f64>()
                        .max(rh);

                    let cellRect = Rect::new(curX, curY, curX + spanW, curY + spanH);
                    if let Some(ref fill) = cell.fill
                        && let Some(paint) = fillToPaint(fill, spanW, spanH, PathFillMode::Norm)
                    {
                        list.push(DisplayCommand::FillRect {
                            rect: cellRect,
                            transform: xf,
                            paint,
                        });
                    }
                    let borderCol = hexToRgba8(
                        cell.borderColor.as_deref().unwrap_or("#CBD5E1"),
                        1.0,
                    );
                    let mut borderPath = BezPath::new();
                    borderPath.move_to(Point::new(cellRect.x0, cellRect.y0));
                    borderPath.line_to(Point::new(cellRect.x1, cellRect.y0));
                    borderPath.line_to(Point::new(cellRect.x1, cellRect.y1));
                    borderPath.line_to(Point::new(cellRect.x0, cellRect.y1));
                    borderPath.close_path();
                    list.push(DisplayCommand::StrokePath {
                        path: borderPath,
                        transform: xf,
                        paint: Paint::Solid(borderCol),
                        stroke: RenderStrokeStyle {
                            width: 0.75,
                            ..Default::default()
                        },
                    });

                    renderTextBody(&cell.textBody, cellRect, xf, list, fontProvider, shaper);
                    curX += cw;
                }
                curY += rh;
            }
        }
        SlideElement::Group {
            transform,
            childSpace,
            children,
            ..
        } => {
            let groupXf = parentTransform * elementAffine(*transform);
            let wPt = emuToPt(transform.cx).max(1.0);
            let hPt = emuToPt(transform.cy).max(1.0);
            let chXPt = emuToPt(childSpace.chX);
            let chYPt = emuToPt(childSpace.chY);
            let chWPt = emuToPt(childSpace.chCx).max(1.0);
            let chHPt = emuToPt(childSpace.chCy).max(1.0);
            let childMap = Affine::scale_non_uniform(wPt / chWPt, hPt / chHPt)
                * Affine::translate((-chXPt, -chYPt));
            let composed = groupXf * childMap;
            for child in children {
                renderElement(child, composed, list, loadAsset, fontProvider, shaper);
            }
        }
        SlideElement::SmartArt {
            transform,
            drawing,
            ..
        } => {
            let wPt = emuToPt(transform.cx).max(1.0);
            let hPt = emuToPt(transform.cy).max(1.0);
            let xf = parentTransform * elementAffine(*transform);
            if let Some(items) = drawing
                && !items.is_empty()
            {
                // SmartArt drawingN.xml 中的形状坐标通常已在幻灯片坐标系或相对画布内；
                // 若子元素包围盒全部落在 0..wPt/0..hPt 以外，直接以 parentTransform 渲染；否则叠加 xf。
                let maxChildX = items
                    .iter()
                    .map(|c| emuToPt(c.transform().x.saturating_add(c.transform().cx)))
                    .fold(0.0f64, f64::max);
                let inSlideSpace = maxChildX > wPt * 1.15
                    || items
                        .iter()
                        .any(|c| emuToPt(c.transform().x) >= emuToPt(transform.x) * 0.8 && transform.x > 0);
                let baseXf = if inSlideSpace { parentTransform } else { xf };
                for child in items {
                    renderElement(child, baseXf, list, loadAsset, fontProvider, shaper);
                }
            } else {
                drawPlaceholderBox(
                    list,
                    Rect::new(0.0, 0.0, wPt, hPt),
                    xf,
                    "SmartArt（原生对象已保留，保存时不丢失）",
                    fontProvider,
                    shaper,
                );
            }
        }
        SlideElement::PreservedObject {
            transform,
            kindLabel,
            fallbackAssetId,
            ..
        } => {
            let wPt = emuToPt(transform.cx).max(1.0);
            let hPt = emuToPt(transform.cy).max(1.0);
            let xf = parentTransform * elementAffine(*transform);
            let dest = Rect::new(0.0, 0.0, wPt, hPt);
            if let Some(aid) = fallbackAssetId
                && let Some(bytes) = loadAsset(aid)
            {
                pushDecodedImage(list, &bytes, dest, xf, None, 1.0);
            } else {
                drawPlaceholderBox(list, dest, xf, kindLabel, fontProvider, shaper);
            }
        }
    }
}

fn drawPlaceholderBox(
    list: &mut DisplayList,
    rect: Rect,
    xf: Affine,
    label: &str,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
) {
    list.push(DisplayCommand::FillRect {
        rect,
        transform: xf,
        paint: Paint::Solid(Rgba8 {
            r: 244,
            g: 246,
            b: 248,
            a: 235,
        }),
    });
    let mut border = BezPath::new();
    border.move_to(Point::new(rect.x0, rect.y0));
    border.line_to(Point::new(rect.x1, rect.y0));
    border.line_to(Point::new(rect.x1, rect.y1));
    border.line_to(Point::new(rect.x0, rect.y1));
    border.close_path();
    list.push(DisplayCommand::StrokePath {
        path: border,
        transform: xf,
        paint: Paint::Solid(Rgba8 {
            r: 130,
            g: 134,
            b: 142,
            a: 255,
        }),
        stroke: RenderStrokeStyle {
            width: 1.0,
            dashPattern: vec![4.0, 3.0],
            ..Default::default()
        },
    });
    let mut tb = TextBodyIr::fromPlainText(label, 12.0, "#4B5059", false);
    tb.anchor = TextAnchor::Middle;
    if let Some(p) = tb.paragraphs.first_mut() {
        p.align = TextAlign::Center;
    }
    renderTextBody(&tb, rect, xf, list, fontProvider, shaper);
}

fn renderTextBody(
    tb: &TextBodyIr,
    boxRect: Rect,
    xf: Affine,
    list: &mut DisplayList,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
) {
    let padL = emuToPt(tb.insetLeftEmu).max(0.0);
    let padR = emuToPt(tb.insetRightEmu).max(0.0);
    let padT = emuToPt(tb.insetTopEmu).max(0.0);
    let padB = emuToPt(tb.insetBottomEmu).max(0.0);

    let innerX = boxRect.x0 + padL;
    let innerY = boxRect.y0 + padT;
    let innerW = (boxRect.width() - padL - padR).max(16.0);
    let innerH = (boxRect.height() - padT - padB).max(12.0);

    let fontScale = match tb.autofit {
        TextAutofit::NormAutofit { fontScalePct } => (fontScalePct as f32 / 100.0).clamp(0.35, 1.0),
        _ => 1.0,
    };

    // 先做一轮排版以获知总高度（支持 Middle / Bottom 垂直锚定与轻微溢出收缩）
    let mut autoNumCounter: u32 = 1;
    let mut laidOutParas = Vec::with_capacity(tb.paragraphs.len());
    let mut totalHeight = 0.0f64;

    for para in &tb.paragraphs {
        let mut fullText = String::new();
        let mut prefix = String::new();
        match &para.bullet {
            Some(BulletStyle::Char { ch, .. }) => {
                prefix.push_str(ch);
                prefix.push(' ');
            }
            Some(BulletStyle::AutoNum { startAt, .. }) => {
                if autoNumCounter < *startAt {
                    autoNumCounter = *startAt;
                }
                prefix.push_str(&format!("{autoNumCounter}. "));
                autoNumCounter = autoNumCounter.saturating_add(1);
            }
            _ => {}
        }
        fullText.push_str(&prefix);
        for run in &para.runs {
            fullText.push_str(&run.text);
        }

        let firstRun = para.runs.first();
        let fontSize = (firstRun.and_then(|r| r.fontSizePt).unwrap_or(16.0) * fontScale)
            .clamp(6.0, 240.0);
        let bold = firstRun.is_some_and(|r| r.bold);
        let italic = firstRun.is_some_and(|r| r.italic);
        let underline = firstRun.is_some_and(|r| r.underline);
        let strike = firstRun.is_some_and(|r| r.strike);
        let colorHex = firstRun
            .and_then(|r| r.color.as_deref())
            .unwrap_or("#14171D");
        let alpha = firstRun.map(|r| r.alpha).unwrap_or(1.0);
        let isCjk = hasStrongNonLatinScript(&fullText);
        let family = if isCjk {
            firstRun
                .and_then(|r| r.fontFamilyEa.as_deref())
                .or_else(|| firstRun.and_then(|r| r.fontFamily.as_deref()))
                .unwrap_or("")
        } else {
            firstRun
                .and_then(|r| r.fontFamily.as_deref())
                .unwrap_or("")
        };

        let marLPt = emuToPt(para.marLEmu).max(0.0).min(innerW * 0.5);
        let availW = (innerW - marLPt).max(20.0) as f32;
        let lineRatio = para.lineSpacingPct.unwrap_or(1.22).clamp(0.9, 2.5);
        let lineH = fontSize * lineRatio;

        let desc = FontDescriptor {
            family: family.to_owned(),
            weight: if bold { 700 } else { 400 },
            style: if italic {
                FontStyleKind::Italic
            } else {
                FontStyleKind::Normal
            },
            sampleChar: pickFontSampleChar(&fullText),
        };
        let lbOpts = LineBreakOptions {
            maxWidth: if tb.wrap { availW } else { 100_000.0 },
            fontSize,
            lineHeight: lineH,
            ..Default::default()
        };

        let mut lines = Vec::new();
        if fullText.trim().is_empty() {
            totalHeight += f64::from(lineH * 0.6);
        } else {
            totalHeight += f64::from(para.spaceBeforePt);
            for rawLine in fullText.split('\n') {
                if rawLine.is_empty() {
                    totalHeight += f64::from(lineH * 0.7);
                    lines.push(None);
                } else {
                    let ls = layoutParagraph(rawLine, &desc, fontProvider, shaper, &lbOpts);
                    for l in ls {
                        totalHeight += f64::from(l.height.max(lineH));
                        lines.push(Some(l));
                    }
                }
            }
            totalHeight += f64::from(para.spaceAfterPt);
        }

        laidOutParas.push((
            para.align,
            marLPt,
            f64::from(para.spaceBeforePt),
            f64::from(para.spaceAfterPt),
            f64::from(lineH),
            fontSize,
            hexToRgba8(colorHex, alpha),
            underline,
            strike,
            lines,
        ));
    }

    let startY = match tb.anchor {
        TextAnchor::Top => innerY,
        TextAnchor::Middle => innerY + ((innerH - totalHeight) * 0.5).max(0.0),
        TextAnchor::Bottom => innerY + (innerH - totalHeight).max(0.0),
    };

    let mut cursorY = startY;
    for (align, marLPt, spcBef, spcAft, lineH, fontSize, color, underline, strike, lines) in
        laidOutParas
    {
        if lines.is_empty() {
            cursorY += lineH * 0.6;
            continue;
        }
        cursorY += spcBef;
        let lineMaxW = (innerW - marLPt).max(20.0);

        for lineOpt in lines {
            let Some(line) = lineOpt else {
                cursorY += lineH * 0.7;
                continue;
            };
            let actualLineH = f64::from(line.height).max(lineH);
            let lineW = f64::from(line.width);
            let offsetX = match align {
                TextAlign::Left | TextAlign::Justify => innerX + marLPt,
                TextAlign::Center => innerX + marLPt + ((lineMaxW - lineW) * 0.5).max(0.0),
                TextAlign::Right => innerX + marLPt + (lineMaxW - lineW).max(0.0),
            };
            let baselineY = cursorY + f64::from(line.ascent.max(fontSize * 0.82));

            let mut runX = offsetX;
            let mut glyphsOut = Vec::new();
            for run in &line.runs {
                let mut gx = runX;
                for g in &run.shaped.glyphs {
                    if let Some(outline) = shaper.glyphOutline(
                        &run.shaped.font,
                        g.glyphId,
                        run.shaped.fontSize,
                        0.0,
                    ) {
                        glyphsOut.push((
                            outline,
                            Point::new(
                                gx + f64::from(g.xOffset),
                                baselineY - f64::from(g.yOffset),
                            ),
                        ));
                    }
                    gx += f64::from(g.xAdvance);
                }
                runX += f64::from(run.shaped.totalAdvance);
            }

            if !glyphsOut.is_empty() {
                list.push(DisplayCommand::DrawGlyphOutlines {
                    glyphs: glyphsOut,
                    transform: xf,
                    paint: Paint::Solid(color),
                });
            }

            if underline && lineW > 0.5 {
                let uy = baselineY + f64::from(fontSize) * 0.14;
                let mut p = BezPath::new();
                p.move_to(Point::new(offsetX, uy));
                p.line_to(Point::new(offsetX + lineW, uy));
                list.push(DisplayCommand::StrokePath {
                    path: p,
                    transform: xf,
                    paint: Paint::Solid(color),
                    stroke: RenderStrokeStyle {
                        width: (f64::from(fontSize) * 0.06).max(0.6),
                        ..Default::default()
                    },
                });
            }
            if strike && lineW > 0.5 {
                let sy = baselineY - f64::from(fontSize) * 0.30;
                let mut p = BezPath::new();
                p.move_to(Point::new(offsetX, sy));
                p.line_to(Point::new(offsetX + lineW, sy));
                list.push(DisplayCommand::StrokePath {
                    path: p,
                    transform: xf,
                    paint: Paint::Solid(color),
                    stroke: RenderStrokeStyle {
                        width: (f64::from(fontSize) * 0.06).max(0.6),
                        ..Default::default()
                    },
                });
            }

            cursorY += actualLineH;
        }
        cursorY += spcAft;
    }
}

/// 测量文本框内给定文字在目标宽度下的实际排版高度（pt），供 `pptxGenerator` 溢出检测使用（`CDT-D7`）。
#[allow(clippy::too_many_arguments)]
pub fn measureTextBlockHeightPt(
    paragraphs: &[String],
    widthPt: f32,
    fontSizePt: f32,
    lineSpacingRatio: f32,
    paraGapPt: f32,
    bold: bool,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
) -> f32 {
    let lineH = fontSizePt * lineSpacingRatio;
    let mut total = 0.0f32;
    for text in paragraphs {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            total += lineH * 0.5;
            continue;
        }
        let desc = FontDescriptor {
            family: String::new(),
            weight: if bold { 700 } else { 400 },
            style: FontStyleKind::Normal,
            sampleChar: pickFontSampleChar(trimmed),
        };
        let opts = LineBreakOptions {
            maxWidth: widthPt.max(40.0),
            fontSize: fontSizePt,
            lineHeight: lineH,
            ..Default::default()
        };
        let ls = layoutParagraph(trimmed, &desc, fontProvider, shaper, &opts);
        for l in ls {
            total += l.height.max(lineH);
        }
        total += paraGapPt;
    }
    total
}

/// 渲染幻灯片整页或 512×512 Tile（返回像素尺寸、Content-Type 与编码字节）。
#[allow(clippy::too_many_arguments)]
pub fn renderSlideTileEncoded<F>(
    slide: &SlideIr,
    slideWidthEmu: i64,
    slideHeightEmu: i64,
    zoom: f32,
    dpr: u8,
    tileX: u32,
    tileY: u32,
    preview: bool,
    requestedFormat: Option<&str>,
    loadAsset: &mut F,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
    rasterizer: &VelloRasterizer,
) -> Result<(u32, u32, String, Vec<u8>), DocError>
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    let wPt = emuToPt(slideWidthEmu).max(1.0);
    let hPt = emuToPt(slideHeightEmu).max(1.0);
    let list = buildSlideDisplayList(slide, slideWidthEmu, slideHeightEmu, loadAsset, fontProvider, shaper);

    // 1 pt = 4/3 CSS px（96 DPI）
    let baseScale = 96.0 / 72.0;
    let clampedDpr = f64::from(dpr.clamp(1, 3));
    let effZoom = f64::from(zoom.clamp(0.15, 4.0));

    let (widthPx, heightPx, viewportXf) = if preview {
        // 整页缩略图/预览快速模式（最大边 1920px，默认缩放 0.5× 时约 640×360）
        let rawW = (wPt * baseScale * effZoom * clampedDpr).round().max(16.0);
        let rawH = (hPt * baseScale * effZoom * clampedDpr).round().max(16.0);
        let maxSide = 2560.0f64;
        let capScale = if rawW.max(rawH) > maxSide {
            maxSide / rawW.max(rawH)
        } else {
            1.0
        };
        let fw = (rawW * capScale).round().max(16.0) as u32;
        let fh = (rawH * capScale).round().max(16.0) as u32;
        let sx = f64::from(fw) / wPt;
        let sy = f64::from(fh) / hPt;
        (fw, fh, Affine::scale_non_uniform(sx, sy))
    } else {
        let totalW = (wPt * baseScale * effZoom * clampedDpr).round().max(16.0) as u32;
        let totalH = (hPt * baseScale * effZoom * clampedDpr).round().max(16.0) as u32;
        let tileSize = 512u32;
        let originX = tileX.saturating_mul(tileSize);
        let originY = tileY.saturating_mul(tileSize);
        if originX >= totalW || originY >= totalH {
            return Err(DocError::bad("请求的 Tile 坐标超出幻灯片边界"));
        }
        let tw = tileSize.min(totalW - originX);
        let th = tileSize.min(totalH - originY);
        let sx = f64::from(totalW) / wPt;
        let sy = f64::from(totalH) / hPt;
        let xf = Affine::translate((-f64::from(originX), -f64::from(originY)))
            * Affine::scale_non_uniform(sx, sy);
        (tw, th, xf)
    };

    let surface = rasterizer.rasterize(&list, widthPx, heightPx, Rgba8::WHITE, viewportXf)?;
    let fmt = chooseOptimalTileFormat(
        &surface.rgba,
        surface.width,
        surface.height,
        requestedFormat.and_then(TileFormat::parse),
    );
    let encoded = encodeTileBytes(&surface.rgba, surface.width, surface.height, fmt)?;
    let contentType = match fmt {
        TileFormat::Rgba => "application/octet-stream",
        TileFormat::Png => "image/png",
        TileFormat::Jpeg => "image/jpeg",
    };
    Ok((surface.width, surface.height, contentType.to_owned(), encoded))
}

/// 将单张幻灯片渲染为指定 DPI 与最大边长限制的 PNG（供 `docRender`、放映与 PDF 导出共用）。
#[allow(clippy::too_many_arguments)]
pub fn renderSlidePngBytes<F>(
    slide: &SlideIr,
    slideWidthEmu: i64,
    slideHeightEmu: i64,
    dpi: f32,
    maxEdgePx: u32,
    loadAsset: &mut F,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
    rasterizer: &VelloRasterizer,
) -> Result<(u32, u32, Vec<u8>), DocError>
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    let wPt = emuToPt(slideWidthEmu).max(1.0);
    let hPt = emuToPt(slideHeightEmu).max(1.0);
    let scale = f64::from(dpi.clamp(72.0, 300.0)) / 72.0;
    let rawW = (wPt * scale).round().max(16.0);
    let rawH = (hPt * scale).round().max(16.0);
    let maxEdge = f64::from(maxEdgePx.clamp(256, 4096));
    let cap = if rawW.max(rawH) > maxEdge {
        maxEdge / rawW.max(rawH)
    } else {
        1.0
    };
    let fw = (rawW * cap).round().max(16.0) as u32;
    let fh = (rawH * cap).round().max(16.0) as u32;

    let list = buildSlideDisplayList(slide, slideWidthEmu, slideHeightEmu, loadAsset, fontProvider, shaper);
    let xf = Affine::scale_non_uniform(f64::from(fw) / wPt, f64::from(fh) / hPt);
    let surface = rasterizer.rasterize(&list, fw, fh, Rgba8::WHITE, xf)?;
    let png = encodeTileBytes(&surface.rgba, surface.width, surface.height, TileFormat::Png)?;
    Ok((fw, fh, png))
}

/// 将整份演示文稿导出为原生多页 PDF（基于 `krilla 0.8.2`，精确幻灯片比例 + 书签大纲 + 元数据）。
#[cfg(feature = "pdf")]
#[allow(clippy::too_many_arguments)]
pub fn exportSlidesToPdfBytes<F>(
    slides: &[SlideIr],
    slideWidthEmu: i64,
    slideHeightEmu: i64,
    title: Option<&str>,
    author: Option<&str>,
    subject: Option<&str>,
    loadAsset: &mut F,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
    rasterizer: &VelloRasterizer,
) -> Result<Vec<u8>, DocError>
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    use krilla::{
        Data, Document,
        destination::XyzDestination,
        geom::{Point as KPoint, Size},
        image::Image as KImage,
        metadata::Metadata,
        outline::{Outline, OutlineNode},
        page::PageSettings,
    };

    let wPt = (emuToPt(slideWidthEmu) as f32).clamp(144.0, 2880.0);
    let hPt = (emuToPt(slideHeightEmu) as f32).clamp(144.0, 2880.0);
    let pageSize = Size::from_wh(wPt, hPt).ok_or_else(|| DocError::bad("幻灯片尺寸无效"))?;

    let mut doc = Document::new();
    let mut meta = Metadata::new().producer("Coda Docs Native PPT Engine (krilla)".to_owned());
    if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
        meta = meta.title(t.to_owned());
    }
    if let Some(a) = author.map(str::trim).filter(|s| !s.is_empty()) {
        meta = meta.authors(vec![a.to_owned()]);
    }
    if let Some(s) = subject.map(str::trim).filter(|s| !s.is_empty()) {
        meta = meta.description(s.to_owned());
    }
    doc.set_metadata(meta);

    let mut outline = Outline::new();
    for (idx, slide) in slides.iter().enumerate() {
        let (_, _, pngBytes) = renderSlidePngBytes(
            slide,
            slideWidthEmu,
            slideHeightEmu,
            144.0,
            1920,
            loadAsset,
            fontProvider,
            shaper,
            rasterizer,
        )?;
        let img = KImage::from_png(Data::from(pngBytes), true)
            .map_err(|_| DocError::bad("PDF 导出编码幻灯片图像失败"))?;
        let mut page = doc.start_page_with(PageSettings::new(pageSize));
        let mut surface = page.surface();
        surface.draw_image(img, pageSize);
        surface.finish();
        page.finish();

        let summary = crate::ppt::pptxReader::buildSlideSummary(slide);
        outline.push_child(OutlineNode::new(
            summary.titlePreview,
            XyzDestination::new(idx, KPoint::from_xy(0.0, 0.0)),
        ));
    }

    if !slides.is_empty() {
        doc.set_outline(outline);
    }

    doc.finish()
        .map_err(|_| DocError::bad("生成 PPT 导出 PDF 文件失败"))
}

fn elementAffine(t: TransformEmu) -> Affine {
    let x = emuToPt(t.x);
    let y = emuToPt(t.y);
    let w = emuToPt(t.cx).max(1.0);
    let h = emuToPt(t.cy).max(1.0);
    let cx = w * 0.5;
    let cy = h * 0.5;
    let sx = if t.flipH { -1.0 } else { 1.0 };
    let sy = if t.flipV { -1.0 } else { 1.0 };
    let rad = f64::from(t.rotDeg).to_radians();

    Affine::translate((x + cx, y + cy))
        * Affine::rotate(rad)
        * Affine::scale_non_uniform(sx, sy)
        * Affine::translate((-cx, -cy))
}

fn elementTextAffine(t: TransformEmu) -> Affine {
    let x = emuToPt(t.x);
    let y = emuToPt(t.y);
    let w = emuToPt(t.cx).max(1.0);
    let h = emuToPt(t.cy).max(1.0);
    let cx = w * 0.5;
    let cy = h * 0.5;
    let rad = f64::from(t.rotDeg).to_radians();
    Affine::translate((x + cx, y + cy)) * Affine::rotate(rad) * Affine::translate((-cx, -cy))
}

fn fillToPaint(fill: &FillStyle, w: f64, h: f64, mode: PathFillMode) -> Option<Paint> {
    match fill {
        FillStyle::None | FillStyle::Picture { .. } => None,
        FillStyle::Solid { color, alpha } => {
            Some(Paint::Solid(adjustColorByFillMode(hexToRgba8(color, *alpha), mode)))
        }
        FillStyle::LinearGradient { angleDeg, stops } => {
            Some(buildLinearGradientPaint(w, h, *angleDeg, stops))
        }
        FillStyle::RadialGradient { stops } => Some(buildRadialGradientPaint(w, h, stops)),
    }
}

fn adjustColorByFillMode(c: Rgba8, mode: PathFillMode) -> Rgba8 {
    let mix = |v: u8, target: f32, factor: f32| -> u8 {
        ((f32::from(v) * (1.0 - factor) + target * factor).clamp(0.0, 255.0)).round() as u8
    };
    match mode {
        PathFillMode::Norm | PathFillMode::None => c,
        PathFillMode::Lighten => Rgba8 {
            r: mix(c.r, 255.0, 0.40),
            g: mix(c.g, 255.0, 0.40),
            b: mix(c.b, 255.0, 0.40),
            a: c.a,
        },
        PathFillMode::LightenLess => Rgba8 {
            r: mix(c.r, 255.0, 0.20),
            g: mix(c.g, 255.0, 0.20),
            b: mix(c.b, 255.0, 0.20),
            a: c.a,
        },
        PathFillMode::Darken => Rgba8 {
            r: mix(c.r, 0.0, 0.40),
            g: mix(c.g, 0.0, 0.40),
            b: mix(c.b, 0.0, 0.40),
            a: c.a,
        },
        PathFillMode::DarkenLess => Rgba8 {
            r: mix(c.r, 0.0, 0.20),
            g: mix(c.g, 0.0, 0.20),
            b: mix(c.b, 0.0, 0.20),
            a: c.a,
        },
    }
}

fn buildLinearGradientPaint(w: f64, h: f64, angleDeg: f32, stops: &[GradientStopIr]) -> Paint {
    let rad = f64::from(angleDeg).to_radians();
    let dx = rad.cos();
    let dy = rad.sin();
    let cx = w * 0.5;
    let cy = h * 0.5;
    let halfLen = (w * dx.abs() + h * dy.abs()) * 0.5;
    let start = Point::new(cx - dx * halfLen, cy - dy * halfLen);
    let end = Point::new(cx + dx * halfLen, cy + dy * halfLen);
    let gs = stops
        .iter()
        .map(|s| GradientStop {
            offset: s.position.clamp(0.0, 1.0),
            color: hexToRgba8(&s.color, s.alpha),
        })
        .collect();
    Paint::LinearGradient {
        start,
        end,
        stops: gs,
    }
}

fn buildRadialGradientPaint(w: f64, h: f64, stops: &[GradientStopIr]) -> Paint {
    let center = Point::new(w * 0.5, h * 0.5);
    let radius = (w.hypot(h) * 0.5).max(1.0) as f32;
    let gs = stops
        .iter()
        .map(|s| GradientStop {
            offset: s.position.clamp(0.0, 1.0),
            color: hexToRgba8(&s.color, s.alpha),
        })
        .collect();
    Paint::RadialGradient {
        center,
        radius,
        stops: gs,
    }
}

fn toRenderStroke(st: &PptStrokeStyle) -> RenderStrokeStyle {
    let wPt = emuToPt(st.widthEmu).max(0.5);
    let dashPattern = match st.dash.as_str() {
        "dash" | "sysDash" => vec![wPt * 4.0, wPt * 3.0],
        "dot" | "sysDot" => vec![wPt * 1.2, wPt * 2.2],
        "dashDot" | "sysDashDot" => vec![wPt * 4.0, wPt * 2.0, wPt * 1.2, wPt * 2.0],
        "lgDash" => vec![wPt * 8.0, wPt * 3.0],
        _ => Vec::new(),
    };
    RenderStrokeStyle {
        width: wPt,
        miterLimit: 4.0,
        dashPattern,
        dashOffset: 0.0,
    }
}

fn hexToRgba8(hex: &str, alpha: f32) -> Rgba8 {
    let rgba = Rgba::fromHex(hex).unwrap_or(Rgba::new(20, 23, 29, 255));
    let finalA = ((f32::from(rgba.a) / 255.0) * alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgba8 {
        r: rgba.r,
        g: rgba.g,
        b: rgba.b,
        a: finalA,
    }
}

fn pushDecodedImage(
    list: &mut DisplayList,
    bytes: &[u8],
    destRect: Rect,
    xf: Affine,
    cropRect: Option<CropRect>,
    opacity: f32,
) {
    let Ok(mut reader) =
        image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()
    else {
        return;
    };
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let Ok(mut dynImg) = reader.decode() else {
        return;
    };
    if dynImg.width() > 2048 || dynImg.height() > 2048 {
        dynImg = dynImg.resize(2048, 2048, image::imageops::FilterType::Triangle);
    }
    let rgbaImg = dynImg.to_rgba8();
    let (imgW, imgH) = rgbaImg.dimensions();
    if imgW == 0 || imgH == 0 {
        return;
    }

    let (finalW, finalH, finalBytes) = if let Some(crop) = cropRect {
        let x0 = ((crop.left * imgW as f32).round() as u32).min(imgW.saturating_sub(1));
        let y0 = ((crop.top * imgH as f32).round() as u32).min(imgH.saturating_sub(1));
        let x1 = (((1.0 - crop.right) * imgW as f32).round() as u32)
            .clamp(x0 + 1, imgW);
        let y1 = (((1.0 - crop.bottom) * imgH as f32).round() as u32)
            .clamp(y0 + 1, imgH);
        let cw = x1 - x0;
        let ch = y1 - y0;
        let cropped = image::imageops::crop_imm(&rgbaImg, x0, y0, cw, ch).to_image();
        (cw, ch, cropped.into_raw())
    } else {
        (imgW, imgH, rgbaImg.into_raw())
    };

    list.push(DisplayCommand::DrawRgbaImage {
        width: finalW,
        height: finalH,
        rgba: Arc::new(finalBytes),
        destRect,
        transform: xf,
        opacity: opacity.clamp(0.0, 1.0),
    });
}
