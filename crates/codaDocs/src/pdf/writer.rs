//! 原生 PDF 生成与跨格式导出引擎（`docs/codaDocsPdfDesign.md` §4.4，`CDP-D9`）。
//!
//! - 排版由 `codaDocs::text`（`SystemFontProvider` + `HarfRustShaper` + `layoutParagraph` 中文断行、避头尾与标点挤压）完成；
//! - 对象序列化、TrueType/CFF 字体子集化、ToUnicode CMap、书签大纲与 XMP 元数据由纯 Rust `krilla 0.8.2` 写出；
//! - 支持 4 类输入源：Markdown / 协作空间文档、Word `WordDocumentIr`（`word` feature）、Excel `WorkbookModel` 与结构化 `CreateWorkbookSpec`（`excel` feature）。

use crate::{
    error::DocError,
    text::{
        FontDescriptor, FontStyleKind, HarfRustShaper, LineBreakOptions, ShapedGlyph,
        SystemFontProvider, hasStrongNonLatinScript, layoutParagraph, pickFontSampleChar,
    },
};
#[cfg(feature = "word")]
use krilla::{geom::Transform, image::Image};
use krilla::{
    Data, Document,
    color::rgb,
    destination::XyzDestination,
    geom::{PathBuilder, Point, Size},
    metadata::Metadata,
    num::NormalizedF32,
    outline::{Outline, OutlineNode},
    page::PageSettings,
    paint::{Fill, LineCap, LineJoin, Stroke},
    text::{Font, GlyphId, KrillaGlyph},
};
use serde::{Deserialize, Serialize};
#[cfg(feature = "word")]
use std::collections::BTreeMap;
use std::{collections::HashMap, sync::Arc};

#[cfg(feature = "excel")]
use crate::excel::{
    grid::{CellValue, WorkbookModel},
    numFmt::formatCellValue,
    xlsxReader::ensureSheetLoaded,
    xlsxWriter::CreateWorkbookSpec,
};
#[cfg(feature = "word")]
use crate::word::ir::{TextAlign, WordBlock, WordDocumentIr, WordInline, inlinesPlainText};

const maxPdfPages: usize = 500;
const maxTableRowsPerPdf: usize = 2000;
const maxTableColsPerPdf: usize = 40;

/// PDF 生成排版选项。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfExportOptions {
    #[serde(default = "defaultA4Width")]
    pub pageWidthPt: f32,
    #[serde(default = "defaultA4Height")]
    pub pageHeightPt: f32,
    #[serde(default = "defaultMarginV")]
    pub marginTopPt: f32,
    #[serde(default = "defaultMarginV")]
    pub marginBottomPt: f32,
    #[serde(default = "defaultMarginH")]
    pub marginLeftPt: f32,
    #[serde(default = "defaultMarginH")]
    pub marginRightPt: f32,
    #[serde(default)]
    pub landscape: bool,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub keywords: Option<String>,
    #[serde(default)]
    pub headerText: Option<String>,
    #[serde(default)]
    pub footerText: Option<String>,
    #[serde(default = "defaultTrue")]
    pub showPageNumbers: bool,
}

fn defaultA4Width() -> f32 {
    595.28
}
fn defaultA4Height() -> f32 {
    841.89
}
fn defaultMarginV() -> f32 {
    56.0
}
fn defaultMarginH() -> f32 {
    54.0
}
fn defaultTrue() -> bool {
    true
}

impl Default for PdfExportOptions {
    fn default() -> Self {
        Self {
            pageWidthPt: 595.28,
            pageHeightPt: 841.89,
            marginTopPt: 56.0,
            marginBottomPt: 56.0,
            marginLeftPt: 54.0,
            marginRightPt: 54.0,
            landscape: false,
            title: None,
            author: None,
            subject: None,
            keywords: None,
            headerText: None,
            footerText: None,
            showPageNumbers: true,
        }
    }
}

impl PdfExportOptions {
    /// 按常见纸张名（`A4` / `Letter` / `A3` / `Legal`）与横竖向构建排版选项。
    pub fn fromPageSize(pageSize: Option<&str>, landscape: bool) -> Self {
        let (w, h) = match pageSize
            .map(str::trim)
            .unwrap_or("A4")
            .to_ascii_lowercase()
            .as_str()
        {
            "letter" => (612.0, 792.0),
            "legal" => (612.0, 1008.0),
            "a3" => (841.89, 1190.55),
            _ => (595.28, 841.89),
        };
        Self {
            pageWidthPt: w,
            pageHeightPt: h,
            landscape,
            ..Default::default()
        }
    }

    fn effectivePageSize(&self) -> (f32, f32) {
        let w = self.pageWidthPt.clamp(200.0, 2400.0);
        let h = self.pageHeightPt.clamp(200.0, 2400.0);
        if self.landscape && h > w {
            (h, w)
        } else {
            (w, h)
        }
    }
}

/// 单条页面绘制指令（先缓冲页列表以获知总页数，再统一回填页眉/页脚与书签写出到 `krilla`）。
enum PageDrawItem {
    RectFill {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: [u8; 3],
        opacity: f32,
    },
    RectStroke {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: [u8; 3],
        width: f32,
    },
    LineStroke {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        color: [u8; 3],
        width: f32,
    },
    GlyphRun {
        x: f32,
        baselineY: f32,
        fontId: u64,
        fontData: Arc<Vec<u8>>,
        faceIndex: u32,
        fontSize: f32,
        color: [u8; 3],
        text: String,
        glyphs: Vec<ShapedGlyph>,
    },
    #[cfg(feature = "word")]
    ImageDraw {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        bytes: Vec<u8>,
        isJpeg: bool,
    },
}

struct HeadingAnchor {
    level: u8,
    title: String,
    pageIdx: usize,
    yPt: f32,
}

#[derive(Clone, Copy)]
enum HorizontalAlign {
    Left,
    Center,
    Right,
}

/// 分页排版画布构建器。
struct PdfLayoutEngine {
    opts: PdfExportOptions,
    pageW: f32,
    pageH: f32,
    contentW: f32,
    contentTop: f32,
    contentBottom: f32,
    pages: Vec<Vec<PageDrawItem>>,
    headings: Vec<HeadingAnchor>,
    cursorY: f32,
    fontProvider: SystemFontProvider,
    shaper: HarfRustShaper,
}

impl PdfLayoutEngine {
    fn new(opts: PdfExportOptions) -> Self {
        let (pageW, pageH) = opts.effectivePageSize();
        let marginL = opts.marginLeftPt.clamp(18.0, pageW * 0.3);
        let marginR = opts.marginRightPt.clamp(18.0, pageW * 0.3);
        let marginT = opts.marginTopPt.clamp(24.0, pageH * 0.3);
        let marginB = opts.marginBottomPt.clamp(28.0, pageH * 0.3);
        let contentW = (pageW - marginL - marginR).max(100.0);
        let contentTop = marginT;
        let contentBottom = (pageH - marginB).max(contentTop + 60.0);
        let mut optsClamped = opts;
        optsClamped.marginLeftPt = marginL;
        optsClamped.marginRightPt = marginR;
        optsClamped.marginTopPt = marginT;
        optsClamped.marginBottomPt = marginB;
        Self {
            opts: optsClamped,
            pageW,
            pageH,
            contentW,
            contentTop,
            contentBottom,
            pages: vec![Vec::new()],
            headings: Vec::new(),
            cursorY: contentTop,
            fontProvider: SystemFontProvider::new(None),
            shaper: HarfRustShaper::default(),
        }
    }

    fn currentPageIdx(&self) -> usize {
        self.pages.len().saturating_sub(1)
    }

    fn pushItem(&mut self, item: PageDrawItem) {
        if let Some(last) = self.pages.last_mut() {
            last.push(item);
        }
    }

    fn startNewPage(&mut self) -> Result<(), DocError> {
        if self.pages.len() >= maxPdfPages {
            return Err(DocError::new(
                400,
                "RESOURCE_LIMIT",
                format!("导出 PDF 页数超过单次生成上限（{maxPdfPages} 页）"),
            ));
        }
        self.pages.push(Vec::new());
        self.cursorY = self.contentTop;
        Ok(())
    }

    fn ensureSpace(&mut self, neededH: f32) -> Result<(), DocError> {
        if self.cursorY + neededH > self.contentBottom && self.cursorY > self.contentTop + 1.0 {
            self.startNewPage()?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn drawWrappedText(
        &mut self,
        text: &str,
        indentLeft: f32,
        indentRight: f32,
        fontSize: f32,
        lineHeightRatio: f32,
        bold: bool,
        italic: bool,
        monospace: bool,
        color: [u8; 3],
        align: HorizontalAlign,
        underline: bool,
        strike: bool,
        spaceAfter: f32,
    ) -> Result<(), DocError> {
        let trimmed = text.replace("\r\n", "\n");
        if trimmed.is_empty() {
            self.cursorY += fontSize * 0.6;
            return Ok(());
        }
        let availW = (self.contentW - indentLeft - indentRight).max(40.0);
        let lineH = fontSize * lineHeightRatio;
        let desc = FontDescriptor {
            family: if monospace && !hasStrongNonLatinScript(&trimmed) {
                "Menlo".to_owned()
            } else {
                String::new()
            },
            weight: if bold { 700 } else { 400 },
            style: if italic {
                FontStyleKind::Italic
            } else {
                FontStyleKind::Normal
            },
            sampleChar: pickFontSampleChar(&trimmed),
        };
        let lbOpts = LineBreakOptions {
            maxWidth: availW,
            fontSize,
            lineHeight: lineH,
            ..Default::default()
        };

        for rawLine in trimmed.split('\n') {
            if rawLine.is_empty() {
                self.ensureSpace(lineH)?;
                self.cursorY += lineH * 0.7;
                continue;
            }
            let lines = layoutParagraph(rawLine, &desc, &self.fontProvider, &self.shaper, &lbOpts);
            for line in lines {
                let rowH = line.height.max(lineH);
                self.ensureSpace(rowH)?;
                let baseX = match align {
                    HorizontalAlign::Left => self.opts.marginLeftPt + indentLeft,
                    HorizontalAlign::Center => {
                        self.opts.marginLeftPt + indentLeft + ((availW - line.width) * 0.5).max(0.0)
                    }
                    HorizontalAlign::Right => {
                        self.opts.marginLeftPt + indentLeft + (availW - line.width).max(0.0)
                    }
                };
                let baselineY = self.cursorY + line.ascent.max(fontSize * 0.82);
                for run in line.runs {
                    let runText = rawLine[run.textRange.clone()].to_owned();
                    self.pushItem(PageDrawItem::GlyphRun {
                        x: baseX + run.xOffset,
                        baselineY,
                        fontId: run.shaped.font.fontId,
                        fontData: Arc::clone(&run.shaped.font.data),
                        faceIndex: run.shaped.font.faceIndex,
                        fontSize: run.shaped.fontSize,
                        color,
                        text: runText,
                        glyphs: run.shaped.glyphs,
                    });
                }
                if underline && line.width > 0.5 {
                    self.pushItem(PageDrawItem::LineStroke {
                        x1: baseX,
                        y1: baselineY + 1.5,
                        x2: baseX + line.width,
                        y2: baselineY + 1.5,
                        color,
                        width: 0.7,
                    });
                }
                if strike && line.width > 0.5 {
                    let midY = baselineY - fontSize * 0.32;
                    self.pushItem(PageDrawItem::LineStroke {
                        x1: baseX,
                        y1: midY,
                        x2: baseX + line.width,
                        y2: midY,
                        color,
                        width: 0.7,
                    });
                }
                self.cursorY += rowH;
            }
        }
        self.cursorY += spaceAfter;
        Ok(())
    }

    fn drawHeading(&mut self, level: u8, text: &str) -> Result<(), DocError> {
        let lvl = level.clamp(1, 6);
        let (size, spaceBefore, spaceAfter) = match lvl {
            1 => (20.0, 14.0, 8.0),
            2 => (16.0, 12.0, 6.0),
            3 => (13.5, 10.0, 5.0),
            4 => (12.0, 8.0, 4.0),
            _ => (11.0, 6.0, 4.0),
        };
        if self.cursorY > self.contentTop + 1.0 {
            self.cursorY += spaceBefore;
        }
        // 防止标题孤立在页底：至少预留标题行 + 后续正文 24pt 空间
        self.ensureSpace(size * 1.6 + 24.0)?;
        self.headings.push(HeadingAnchor {
            level: lvl,
            title: text.trim().to_owned(),
            pageIdx: self.currentPageIdx(),
            yPt: self.cursorY,
        });
        self.drawWrappedText(
            text.trim(),
            0.0,
            0.0,
            size,
            1.35,
            true,
            false,
            false,
            [20, 26, 36],
            HorizontalAlign::Left,
            false,
            false,
            if lvl <= 2 { 4.0 } else { spaceAfter },
        )?;
        if lvl <= 2 {
            let y = self.cursorY;
            self.pushItem(PageDrawItem::LineStroke {
                x1: self.opts.marginLeftPt,
                y1: y,
                x2: self.opts.marginLeftPt + self.contentW,
                y2: y,
                color: [215, 222, 232],
                width: if lvl == 1 { 1.0 } else { 0.6 },
            });
            self.cursorY += spaceAfter;
        }
        Ok(())
    }

    fn drawHorizontalRule(&mut self) -> Result<(), DocError> {
        self.ensureSpace(14.0)?;
        let y = self.cursorY + 6.0;
        self.pushItem(PageDrawItem::LineStroke {
            x1: self.opts.marginLeftPt,
            y1: y,
            x2: self.opts.marginLeftPt + self.contentW,
            y2: y,
            color: [208, 215, 222],
            width: 0.8,
        });
        self.cursorY += 14.0;
        Ok(())
    }

    fn drawCodeBlock(&mut self, code: &str) -> Result<(), DocError> {
        let fontSize = 9.5f32;
        let lineH = 13.5f32;
        let pad = 8.0f32;
        let availW = (self.contentW - pad * 2.0).max(60.0);
        let desc = FontDescriptor {
            family: if hasStrongNonLatinScript(code) {
                String::new()
            } else {
                "Menlo".to_owned()
            },
            weight: 400,
            style: FontStyleKind::Normal,
            sampleChar: pickFontSampleChar(code).or(Some('A')),
        };
        let lbOpts = LineBreakOptions {
            maxWidth: availW,
            fontSize,
            lineHeight: lineH,
            ..Default::default()
        };

        let mut wrappedLines: Vec<(String, Vec<crate::text::LayoutLine>)> = Vec::new();
        for raw in code.replace("\r\n", "\n").split('\n') {
            if raw.is_empty() {
                wrappedLines.push((String::new(), Vec::new()));
            } else {
                let ls = layoutParagraph(raw, &desc, &self.fontProvider, &self.shaper, &lbOpts);
                wrappedLines.push((raw.to_owned(), ls));
            }
        }

        let totalVisualLines: usize = wrappedLines.iter().map(|(_, l)| l.len().max(1)).sum();
        let estH = (totalVisualLines as f32) * lineH + pad * 2.0;
        if estH <= (self.contentBottom - self.contentTop) {
            self.ensureSpace(estH)?;
        } else {
            self.ensureSpace(lineH * 3.0 + pad * 2.0)?;
        }

        for (raw, ls) in wrappedLines {
            if ls.is_empty() {
                self.ensureSpace(lineH)?;
                self.pushItem(PageDrawItem::RectFill {
                    x: self.opts.marginLeftPt,
                    y: self.cursorY,
                    w: self.contentW,
                    h: lineH,
                    color: [246, 248, 250],
                    opacity: 1.0,
                });
                self.cursorY += lineH;
                continue;
            }
            for line in ls {
                let rowH = line.height.max(lineH);
                self.ensureSpace(rowH)?;
                self.pushItem(PageDrawItem::RectFill {
                    x: self.opts.marginLeftPt,
                    y: self.cursorY,
                    w: self.contentW,
                    h: rowH,
                    color: [246, 248, 250],
                    opacity: 1.0,
                });
                let baselineY = self.cursorY + line.ascent.max(fontSize * 0.85);
                for run in line.runs {
                    let runText = raw[run.textRange.clone()].to_owned();
                    self.pushItem(PageDrawItem::GlyphRun {
                        x: self.opts.marginLeftPt + pad + run.xOffset,
                        baselineY,
                        fontId: run.shaped.font.fontId,
                        fontData: Arc::clone(&run.shaped.font.data),
                        faceIndex: run.shaped.font.faceIndex,
                        fontSize: run.shaped.fontSize,
                        color: [36, 41, 47],
                        text: runText,
                        glyphs: run.shaped.glyphs,
                    });
                }
                self.cursorY += rowH;
            }
        }
        self.cursorY += 8.0;
        Ok(())
    }

    #[cfg(feature = "word")]
    fn drawImageBytes(&mut self, bytes: &[u8], maxHeightRatio: f32) -> Result<(), DocError> {
        const maxImageDim: u32 = 4096;
        const maxImagePixels: u64 = 16_777_216;
        const maxDecodeAlloc: u64 = 128 * 1024 * 1024;

        let Ok(guessed) = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format() else {
            return Ok(());
        };
        let Some(fmt) = guessed.format() else {
            return Ok(());
        };
        let Ok((width, height)) =
            image::ImageReader::with_format(std::io::Cursor::new(bytes), fmt).into_dimensions()
        else {
            return Ok(());
        };
        if width == 0
            || height == 0
            || width > maxImageDim
            || height > maxImageDim
            || u64::from(width).saturating_mul(u64::from(height)) > maxImagePixels
        {
            return Ok(());
        }

        let (iw, ih) = (width as f32, height as f32);
        let encoded = match fmt {
            image::ImageFormat::Jpeg => (bytes.to_vec(), true),
            image::ImageFormat::Png => (bytes.to_vec(), false),
            _ => {
                let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), fmt);
                let mut limits = image::Limits::default();
                limits.max_image_width = Some(maxImageDim);
                limits.max_image_height = Some(maxImageDim);
                limits.max_alloc = Some(maxDecodeAlloc);
                reader.limits(limits);
                let Ok(dynImg) = reader.decode() else {
                    return Ok(());
                };
                let mut pngBuf = Vec::new();
                let mut cursor = std::io::Cursor::new(&mut pngBuf);
                if dynImg
                    .write_to(&mut cursor, image::ImageFormat::Png)
                    .is_err()
                {
                    return Ok(());
                }
                (pngBuf, false)
            }
        };

        let maxW = self.contentW;
        let maxH = (self.contentBottom - self.contentTop) * maxHeightRatio.clamp(0.2, 0.9);
        // 按 96 DPI 转 pt（0.75），再等比缩放到可打印范围内
        let scale = (maxW / (iw * 0.75)).min(maxH / (ih * 0.75)).min(1.0);
        let drawW = (iw * 0.75 * scale).max(12.0);
        let drawH = (ih * 0.75 * scale).max(12.0);

        self.ensureSpace(drawH + 8.0)?;
        let drawX = self.opts.marginLeftPt + ((self.contentW - drawW) * 0.5).max(0.0);
        self.pushItem(PageDrawItem::ImageDraw {
            x: drawX,
            y: self.cursorY,
            w: drawW,
            h: drawH,
            bytes: encoded.0,
            isJpeg: encoded.1,
        });
        self.cursorY += drawH + 10.0;
        Ok(())
    }

    /// 绘制结构化表格（支持自定义列宽、单元格背景色、对齐、自动换行与跨页重复表头）。
    fn drawSimpleTable(
        &mut self,
        rows: &[PdfTableRowData],
        colWidths: &[f32],
        hasHeaderRow: bool,
        fontSize: f32,
    ) -> Result<(), DocError> {
        if rows.is_empty() || colWidths.is_empty() {
            return Ok(());
        }
        let colCount = colWidths.len();
        let sumW: f32 = colWidths.iter().sum::<f32>().max(1.0);
        let scaledWidths: Vec<f32> = colWidths
            .iter()
            .map(|&w| (w / sumW) * self.contentW)
            .collect();

        let renderRow = |engine: &mut Self, row: &PdfTableRowData, isHeader: bool| -> Result<(), DocError> {
            let padX = 5.0f32;
            let padY = 4.0f32;
            let lineH = fontSize * 1.35;

            // 先测量本行所有单元格折行后的最大高度
            let mut preparedCells: Vec<PreparedTableCell<'_>> = Vec::new();
            let mut maxRowH = lineH + padY * 2.0;
            let mut cIdx = 0usize;
            for cell in &row.cells {
                if cIdx >= colCount {
                    break;
                }
                let span = cell.colSpan.max(1).min(colCount - cIdx);
                let cellW: f32 = scaledWidths[cIdx..cIdx + span].iter().sum();
                let innerW = (cellW - padX * 2.0).max(16.0);
                let txt = cell.text.replace("\r\n", "\n");
                let desc = FontDescriptor {
                    family: String::new(),
                    weight: if isHeader || cell.bold { 700 } else { 400 },
                    style: if cell.italic {
                        FontStyleKind::Italic
                    } else {
                        FontStyleKind::Normal
                    },
                    sampleChar: pickFontSampleChar(&txt),
                };
                let lbOpts = LineBreakOptions {
                    maxWidth: innerW,
                    fontSize,
                    lineHeight: lineH,
                    ..Default::default()
                };
                let mut cellLines = Vec::new();
                let mut totalH = padY * 2.0;
                for raw in txt.split('\n') {
                    if raw.is_empty() {
                        totalH += lineH;
                        cellLines.push((String::new(), Vec::new()));
                    } else {
                        let ls = layoutParagraph(raw, &desc, &engine.fontProvider, &engine.shaper, &lbOpts);
                        for l in &ls {
                            totalH += l.height.max(lineH);
                        }
                        cellLines.push((raw.to_owned(), ls));
                    }
                }
                maxRowH = maxRowH.max(totalH.min(engine.contentBottom - engine.contentTop - 8.0));
                preparedCells.push((cIdx, span, cellW, cellLines, cell));
                cIdx += span;
            }

            // 若当前页剩余空间不足，先翻页（跨页自动重绘表头行）
            let needsBreak = engine.cursorY + maxRowH > engine.contentBottom
                && engine.cursorY > engine.contentTop + 1.0;
            if needsBreak {
                engine.startNewPage()?;
                if hasHeaderRow && !isHeader && let Some(hdr) = rows.first() {
                    drawSingleMeasuredTableRow(engine, hdr, true, &scaledWidths, fontSize)?;
                }
            }

            let rowY = engine.cursorY;
            let mut xOffsets = Vec::with_capacity(colCount + 1);
            let mut accX = engine.opts.marginLeftPt;
            for &w in &scaledWidths {
                xOffsets.push(accX);
                accX += w;
            }
            xOffsets.push(accX);

            for (startCol, _span, cellW, cellLines, cell) in preparedCells {
                let cx = xOffsets[startCol];
                let bg = cell.bgColor.or(if isHeader {
                    Some([241, 245, 249])
                } else {
                    None
                });
                if let Some(bgCol) = bg {
                    engine.pushItem(PageDrawItem::RectFill {
                        x: cx,
                        y: rowY,
                        w: cellW,
                        h: maxRowH,
                        color: bgCol,
                        opacity: 1.0,
                    });
                }
                engine.pushItem(PageDrawItem::RectStroke {
                    x: cx,
                    y: rowY,
                    w: cellW,
                    h: maxRowH,
                    color: [208, 215, 222],
                    width: 0.5,
                });

                let mut ty = rowY + padY;
                let innerW = (cellW - padX * 2.0).max(8.0);
                for (raw, ls) in cellLines {
                    if ls.is_empty() {
                        ty += lineH;
                        continue;
                    }
                    for line in ls {
                        if ty + line.height.max(lineH) > rowY + maxRowH + 2.0 {
                            break;
                        }
                        let lx = match cell.align {
                            HorizontalAlign::Left => cx + padX,
                            HorizontalAlign::Center => cx + padX + ((innerW - line.width) * 0.5).max(0.0),
                            HorizontalAlign::Right => cx + padX + (innerW - line.width).max(0.0),
                        };
                        let baselineY = ty + line.ascent.max(fontSize * 0.82);
                        for run in line.runs {
                            let runText = raw[run.textRange.clone()].to_owned();
                            engine.pushItem(PageDrawItem::GlyphRun {
                                x: lx + run.xOffset,
                                baselineY,
                                fontId: run.shaped.font.fontId,
                                fontData: Arc::clone(&run.shaped.font.data),
                                faceIndex: run.shaped.font.faceIndex,
                                fontSize: run.shaped.fontSize,
                                color: cell.textColor.unwrap_or([30, 36, 46]),
                                text: runText,
                                glyphs: run.shaped.glyphs,
                            });
                        }
                        ty += line.height.max(lineH);
                    }
                }
            }

            engine.cursorY += maxRowH;
            Ok(())
        };

        for (rIdx, row) in rows.iter().take(maxTableRowsPerPdf).enumerate() {
            renderRow(self, row, hasHeaderRow && rIdx == 0)?;
        }
        self.cursorY += 8.0;
        Ok(())
    }

    /// 回填页眉、页脚、页码与书签树并经 `krilla 0.8.2` 写出最终 PDF 字节。
    fn finish(mut self) -> Result<Vec<u8>, DocError> {
        let totalPages = self.pages.len();
        let headerText = self.opts.headerText.clone();
        let footerText = self.opts.footerText.clone();
        let showNumbers = self.opts.showPageNumbers;

        // 预先为每页注入页眉与页脚/页码绘制项
        for pageIdx in 0..totalPages {
            let mut chrome = Vec::new();
            if let Some(ref hdr) = headerText
                && !hdr.trim().is_empty()
            {
                self.buildSingleLineChrome(
                    hdr.trim(),
                    self.opts.marginLeftPt,
                    self.opts.marginTopPt * 0.55,
                    self.contentW,
                    8.5,
                    [110, 119, 129],
                    HorizontalAlign::Left,
                    &mut chrome,
                );
                chrome.push(PageDrawItem::LineStroke {
                    x1: self.opts.marginLeftPt,
                    y1: self.opts.marginTopPt - 10.0,
                    x2: self.opts.marginLeftPt + self.contentW,
                    y2: self.opts.marginTopPt - 10.0,
                    color: [226, 232, 240],
                    width: 0.4,
                });
            }
            let footerY = self.pageH - self.opts.marginBottomPt * 0.45;
            if let Some(ref ftr) = footerText
                && !ftr.trim().is_empty()
            {
                self.buildSingleLineChrome(
                    ftr.trim(),
                    self.opts.marginLeftPt,
                    footerY,
                    self.contentW * 0.7,
                    8.5,
                    [110, 119, 129],
                    HorizontalAlign::Left,
                    &mut chrome,
                );
            }
            if showNumbers {
                let pageLabel = format!("第 {} / {} 页", pageIdx + 1, totalPages);
                self.buildSingleLineChrome(
                    &pageLabel,
                    self.opts.marginLeftPt,
                    footerY,
                    self.contentW,
                    8.5,
                    [110, 119, 129],
                    if footerText.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                        HorizontalAlign::Right
                    } else {
                        HorizontalAlign::Center
                    },
                    &mut chrome,
                );
            }
            self.pages[pageIdx].extend(chrome);
        }

        let mut doc = Document::new();
        let mut meta = Metadata::new().producer("Coda Docs Native PDF Engine (krilla)".to_owned());
        if let Some(ref t) = self.opts.title
            && !t.trim().is_empty()
        {
            meta = meta.title(t.trim().to_owned());
        }
        if let Some(ref a) = self.opts.author
            && !a.trim().is_empty()
        {
            meta = meta.authors(vec![a.trim().to_owned()]);
        }
        if let Some(ref s) = self.opts.subject
            && !s.trim().is_empty()
        {
            meta = meta.description(s.trim().to_owned());
        }
        if let Some(ref kw) = self.opts.keywords
            && !kw.trim().is_empty()
        {
            let list: Vec<String> = kw
                .split([',', '，', ';', '；'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            if !list.is_empty() {
                meta = meta.keywords(list);
            }
        }
        doc.set_metadata(meta);

        // 构造书签大纲树
        if !self.headings.is_empty() {
            let mut outline = Outline::new();
            for h in &self.headings {
                if h.pageIdx < totalPages {
                    let node = OutlineNode::new(
                        h.title.clone(),
                        XyzDestination::new(h.pageIdx, Point::from_xy(0.0, h.yPt)),
                    )
                    .with_open(h.level <= 2);
                    outline.push_child(node);
                }
            }
            doc.set_outline(outline);
        }

        let pageSize = Size::from_wh(self.pageW, self.pageH)
            .ok_or_else(|| DocError::bad("PDF 页面尺寸无效"))?;
        let mut fontCache: HashMap<(u64, u32), Font> = HashMap::new();

        for pageItems in self.pages {
            let mut page = doc.start_page_with(PageSettings::new(pageSize));
            let mut surface = page.surface();

            for item in pageItems {
                match item {
                    PageDrawItem::RectFill {
                        x,
                        y,
                        w,
                        h,
                        color,
                        opacity,
                    } => {
                        if w <= 0.0 || h <= 0.0 {
                            continue;
                        }
                        if let Some(path) = buildRectPath(x, y, w, h) {
                            surface.set_stroke(None);
                            surface.set_fill(Some(Fill {
                                paint: rgb::Color::new(color[0], color[1], color[2]).into(),
                                opacity: NormalizedF32::new(opacity.clamp(0.0, 1.0))
                                    .unwrap_or(NormalizedF32::ONE),
                                ..Default::default()
                            }));
                            surface.draw_path(&path);
                        }
                    }
                    PageDrawItem::RectStroke {
                        x,
                        y,
                        w,
                        h,
                        color,
                        width,
                    } => {
                        if w <= 0.0 || h <= 0.0 {
                            continue;
                        }
                        if let Some(path) = buildRectPath(x, y, w, h) {
                            surface.set_fill(None);
                            surface.set_stroke(Some(Stroke {
                                paint: rgb::Color::new(color[0], color[1], color[2]).into(),
                                width,
                                miter_limit: 4.0,
                                line_cap: LineCap::Butt,
                                line_join: LineJoin::Miter,
                                opacity: NormalizedF32::ONE,
                                dash: None,
                            }));
                            surface.draw_path(&path);
                        }
                    }
                    PageDrawItem::LineStroke {
                        x1,
                        y1,
                        x2,
                        y2,
                        color,
                        width,
                    } => {
                        let mut pb = PathBuilder::new();
                        pb.move_to(x1, y1);
                        pb.line_to(x2, y2);
                        if let Some(path) = pb.finish() {
                            surface.set_fill(None);
                            surface.set_stroke(Some(Stroke {
                                paint: rgb::Color::new(color[0], color[1], color[2]).into(),
                                width,
                                miter_limit: 4.0,
                                line_cap: LineCap::Butt,
                                line_join: LineJoin::Miter,
                                opacity: NormalizedF32::ONE,
                                dash: None,
                            }));
                            surface.draw_path(&path);
                        }
                    }
                    PageDrawItem::GlyphRun {
                        x,
                        baselineY,
                        fontId,
                        fontData,
                        faceIndex,
                        fontSize,
                        color,
                        text,
                        glyphs,
                    } => {
                        if glyphs.is_empty() || text.is_empty() {
                            continue;
                        }
                        let kFont = if let Some(cached) = fontCache.get(&(fontId, faceIndex)) {
                            cached.clone()
                        } else {
                            let Some(loaded) = Font::new(Data::from(fontData), faceIndex) else {
                                continue;
                            };
                            fontCache.insert((fontId, faceIndex), loaded.clone());
                            loaded
                        };
                        let fs = fontSize.max(1.0);
                        let kGlyphs = buildKrillaGlyphs(&text, &glyphs, fs);
                        surface.set_stroke(None);
                        surface.set_fill(Some(Fill {
                            paint: rgb::Color::new(color[0], color[1], color[2]).into(),
                            ..Default::default()
                        }));
                        surface.draw_glyphs(
                            Point::from_xy(x, baselineY),
                            &kGlyphs,
                            kFont,
                            &text,
                            fs,
                            false,
                        );
                    }
                    #[cfg(feature = "word")]
                    PageDrawItem::ImageDraw {
                        x,
                        y,
                        w,
                        h,
                        bytes,
                        isJpeg,
                    } => {
                        let data = Data::from(bytes);
                        let imgRes = if isJpeg {
                            Image::from_jpeg(data, true)
                        } else {
                            Image::from_png(data, true)
                        };
                        if let Ok(img) = imgRes
                            && let Some(sz) = Size::from_wh(w, h)
                        {
                            surface.push_transform(&Transform::from_translate(x, y));
                            surface.draw_image(img, sz);
                            surface.pop();
                        }
                    }
                }
            }

            surface.finish();
            page.finish();
        }

        doc.finish()
            .map_err(|e| DocError::bad(format!("生成 PDF 字节流失败：{e:?}")))
    }

    #[allow(clippy::too_many_arguments)]
    fn buildSingleLineChrome(
        &self,
        text: &str,
        x: f32,
        baselineY: f32,
        maxWidth: f32,
        fontSize: f32,
        color: [u8; 3],
        align: HorizontalAlign,
        out: &mut Vec<PageDrawItem>,
    ) {
        let desc = FontDescriptor {
            family: String::new(),
            weight: 400,
            style: FontStyleKind::Normal,
            sampleChar: pickFontSampleChar(text),
        };
        let lbOpts = LineBreakOptions {
            maxWidth: maxWidth.max(40.0),
            fontSize,
            lineHeight: fontSize * 1.2,
            ..Default::default()
        };
        let lines = layoutParagraph(text, &desc, &self.fontProvider, &self.shaper, &lbOpts);
        if let Some(firstLine) = lines.into_iter().next() {
            let startX = match align {
                HorizontalAlign::Left => x,
                HorizontalAlign::Center => x + ((maxWidth - firstLine.width) * 0.5).max(0.0),
                HorizontalAlign::Right => x + (maxWidth - firstLine.width).max(0.0),
            };
            for run in firstLine.runs {
                let runText = text[run.textRange.clone()].to_owned();
                out.push(PageDrawItem::GlyphRun {
                    x: startX + run.xOffset,
                    baselineY,
                    fontId: run.shaped.font.fontId,
                    fontData: Arc::clone(&run.shaped.font.data),
                    faceIndex: run.shaped.font.faceIndex,
                    fontSize: run.shaped.fontSize,
                    color,
                    text: runText,
                    glyphs: run.shaped.glyphs,
                });
            }
        }
    }
}

fn drawSingleMeasuredTableRow(
    engine: &mut PdfLayoutEngine,
    row: &PdfTableRowData,
    isHeader: bool,
    scaledWidths: &[f32],
    fontSize: f32,
) -> Result<(), DocError> {
    let colCount = scaledWidths.len();
    let padX = 5.0f32;
    let padY = 4.0f32;
    let lineH = fontSize * 1.35;
    let mut prepared = Vec::new();
    let mut maxRowH = lineH + padY * 2.0;
    let mut cIdx = 0usize;
    for cell in &row.cells {
        if cIdx >= colCount {
            break;
        }
        let span = cell.colSpan.max(1).min(colCount - cIdx);
        let cellW: f32 = scaledWidths[cIdx..cIdx + span].iter().sum();
        let innerW = (cellW - padX * 2.0).max(16.0);
        let txt = cell.text.replace("\r\n", "\n");
        let desc = FontDescriptor {
            family: String::new(),
            weight: if isHeader || cell.bold { 700 } else { 400 },
            style: if cell.italic {
                FontStyleKind::Italic
            } else {
                FontStyleKind::Normal
            },
            sampleChar: pickFontSampleChar(&txt),
        };
        let lbOpts = LineBreakOptions {
            maxWidth: innerW,
            fontSize,
            lineHeight: lineH,
            ..Default::default()
        };
        let mut cellLines = Vec::new();
        let mut totalH = padY * 2.0;
        for raw in txt.split('\n') {
            if raw.is_empty() {
                totalH += lineH;
                cellLines.push((String::new(), Vec::new()));
            } else {
                let ls = layoutParagraph(raw, &desc, &engine.fontProvider, &engine.shaper, &lbOpts);
                for l in &ls {
                    totalH += l.height.max(lineH);
                }
                cellLines.push((raw.to_owned(), ls));
            }
        }
        maxRowH = maxRowH.max(totalH.min(engine.contentBottom - engine.contentTop - 8.0));
        prepared.push((cIdx, cellW, cellLines, cell));
        cIdx += span;
    }

    let rowY = engine.cursorY;
    let mut xOffsets = Vec::with_capacity(colCount + 1);
    let mut accX = engine.opts.marginLeftPt;
    for &w in scaledWidths {
        xOffsets.push(accX);
        accX += w;
    }
    xOffsets.push(accX);

    for (startCol, cellW, cellLines, cell) in prepared {
        let cx = xOffsets[startCol];
        let bg = cell.bgColor.or(if isHeader {
            Some([241, 245, 249])
        } else {
            None
        });
        if let Some(bgCol) = bg {
            engine.pushItem(PageDrawItem::RectFill {
                x: cx,
                y: rowY,
                w: cellW,
                h: maxRowH,
                color: bgCol,
                opacity: 1.0,
            });
        }
        engine.pushItem(PageDrawItem::RectStroke {
            x: cx,
            y: rowY,
            w: cellW,
            h: maxRowH,
            color: [208, 215, 222],
            width: 0.5,
        });
        let mut ty = rowY + padY;
        let innerW = (cellW - padX * 2.0).max(8.0);
        for (raw, ls) in cellLines {
            if ls.is_empty() {
                ty += lineH;
                continue;
            }
            for line in ls {
                if ty + line.height.max(lineH) > rowY + maxRowH + 2.0 {
                    break;
                }
                let lx = match cell.align {
                    HorizontalAlign::Left => cx + padX,
                    HorizontalAlign::Center => cx + padX + ((innerW - line.width) * 0.5).max(0.0),
                    HorizontalAlign::Right => cx + padX + (innerW - line.width).max(0.0),
                };
                let baselineY = ty + line.ascent.max(fontSize * 0.82);
                for run in line.runs {
                    let runText = raw[run.textRange.clone()].to_owned();
                    engine.pushItem(PageDrawItem::GlyphRun {
                        x: lx + run.xOffset,
                        baselineY,
                        fontId: run.shaped.font.fontId,
                        fontData: Arc::clone(&run.shaped.font.data),
                        faceIndex: run.shaped.font.faceIndex,
                        fontSize: run.shaped.fontSize,
                        color: cell.textColor.unwrap_or([30, 36, 46]),
                        text: runText,
                        glyphs: run.shaped.glyphs,
                    });
                }
                ty += line.height.max(lineH);
            }
        }
    }
    engine.cursorY += maxRowH;
    Ok(())
}

struct PdfTableCellData {
    text: String,
    colSpan: usize,
    bold: bool,
    italic: bool,
    align: HorizontalAlign,
    bgColor: Option<[u8; 3]>,
    textColor: Option<[u8; 3]>,
}

type MeasuredCellLines = Vec<(String, Vec<crate::text::LayoutLine>)>;
type PreparedTableCell<'a> = (usize, usize, f32, MeasuredCellLines, &'a PdfTableCellData);

struct PdfTableRowData {
    cells: Vec<PdfTableCellData>,
}

fn buildRectPath(x: f32, y: f32, w: f32, h: f32) -> Option<krilla::geom::Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(x, y);
    pb.line_to(x + w, y);
    pb.line_to(x + w, y + h);
    pb.line_to(x, y + h);
    pb.close();
    pb.finish()
}

/// 1. 从 Markdown（含协作空间在线文档）生成带中文字体子集与大纲书签的 PDF。
pub fn buildPdfFromMarkdown(
    markdown: &str,
    title: Option<&str>,
    opts: &PdfExportOptions,
) -> Result<Vec<u8>, DocError> {
    let mut effectiveOpts = opts.clone();
    if effectiveOpts.title.is_none()
        && let Some(t) = title.map(str::trim).filter(|s| !s.is_empty())
    {
        effectiveOpts.title = Some(t.to_owned());
    }
    if effectiveOpts.headerText.is_none()
        && let Some(t) = effectiveOpts.title.clone()
    {
        effectiveOpts.headerText = Some(t);
    }

    let mut engine = PdfLayoutEngine::new(effectiveOpts);
    if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
        // 若 Markdown 开头没有 H1，先输出文档标题
        let startsWithH1 = markdown
            .lines()
            .find(|l| !l.trim().is_empty())
            .is_some_and(|l| l.trim_start().starts_with("# "));
        if !startsWithH1 {
            engine.drawHeading(1, t)?;
        }
    }

    let lines: Vec<&str> = markdown.lines().collect();
    let mut idx = 0usize;
    let mut inCode = false;
    let mut codeBuf = Vec::<&str>::new();

    while idx < lines.len() {
        let line = lines[idx];
        let trimmed = line.trim();

        if trimmed.starts_with("```") {
            if inCode {
                engine.drawCodeBlock(&codeBuf.join("\n"))?;
                codeBuf.clear();
                inCode = false;
            } else {
                inCode = true;
            }
            idx += 1;
            continue;
        }
        if inCode {
            codeBuf.push(line);
            idx += 1;
            continue;
        }

        if trimmed.is_empty() {
            idx += 1;
            continue;
        }

        // 水平分隔线
        if (trimmed.len() >= 3
            && (trimmed.chars().all(|c| c == '-' || c == ' ')
                || trimmed.chars().all(|c| c == '*' || c == ' ')
                || trimmed.chars().all(|c| c == '_' || c == ' ')))
            && trimmed.chars().filter(|c| !c.is_whitespace()).count() >= 3
        {
            engine.drawHorizontalRule()?;
            idx += 1;
            continue;
        }

        // 标题 #..######
        if let Some((lvl, headingText)) = parseMdHeading(trimmed) {
            engine.drawHeading(lvl, &stripMdInlineMarkers(headingText))?;
            idx += 1;
            continue;
        }

        // GFM 表格
        if trimmed.starts_with('|')
            && idx + 1 < lines.len()
            && isMdTableSeparator(lines[idx + 1].trim())
        {
            let headerCells = splitMdTableRow(trimmed);
            let colCount = headerCells.len().clamp(1, maxTableColsPerPdf);
            let mut tableRows = Vec::new();
            tableRows.push(PdfTableRowData {
                cells: headerCells
                    .into_iter()
                    .take(colCount)
                    .map(|c| PdfTableCellData {
                        text: stripMdInlineMarkers(&c),
                        colSpan: 1,
                        bold: true,
                        italic: false,
                        align: HorizontalAlign::Left,
                        bgColor: Some([241, 245, 249]),
                        textColor: Some([20, 26, 36]),
                    })
                    .collect(),
            });
            idx += 2;
            while idx < lines.len() && lines[idx].trim().starts_with('|') {
                let rowVals = splitMdTableRow(lines[idx].trim());
                let mut cells = Vec::with_capacity(colCount);
                for c in 0..colCount {
                    let txt = rowVals
                        .get(c)
                        .map(|s| stripMdInlineMarkers(s))
                        .unwrap_or_default();
                    cells.push(PdfTableCellData {
                        text: txt,
                        colSpan: 1,
                        bold: false,
                        italic: false,
                        align: HorizontalAlign::Left,
                        bgColor: None,
                        textColor: None,
                    });
                }
                tableRows.push(PdfTableRowData { cells });
                idx += 1;
            }
            let widths = vec![1.0f32; colCount];
            engine.drawSimpleTable(&tableRows, &widths, true, 9.5)?;
            continue;
        }

        // 引用块 >
        if let Some(quoteBody) = trimmed.strip_prefix('>') {
            let mut quoteLines = vec![stripMdInlineMarkers(quoteBody.trim())];
            idx += 1;
            while idx < lines.len() {
                if let Some(nextQ) = lines[idx].trim().strip_prefix('>') {
                    quoteLines.push(stripMdInlineMarkers(nextQ.trim()));
                    idx += 1;
                } else {
                    break;
                }
            }
            let startY = engine.cursorY;
            let startPage = engine.currentPageIdx();
            engine.drawWrappedText(
                &quoteLines.join("\n"),
                14.0,
                4.0,
                10.5,
                1.48,
                false,
                true,
                false,
                [87, 96, 106],
                HorizontalAlign::Left,
                false,
                false,
                8.0,
            )?;
            if engine.currentPageIdx() == startPage {
                let barH = (engine.cursorY - startY - 6.0).max(12.0);
                engine.pushItem(PageDrawItem::RectFill {
                    x: engine.opts.marginLeftPt + 2.0,
                    y: startY,
                    w: 2.5,
                    h: barH,
                    color: [160, 174, 192],
                    opacity: 1.0,
                });
            }
            continue;
        }

        // 无序 / 有序列表
        if let Some((indentLvl, marker, itemText)) = parseMdListLine(line) {
            let indent = 12.0 + (indentLvl as f32) * 14.0;
            let display = format!("{marker} {}", stripMdInlineMarkers(itemText));
            engine.drawWrappedText(
                &display,
                indent,
                0.0,
                10.5,
                1.48,
                false,
                false,
                false,
                [30, 36, 46],
                HorizontalAlign::Left,
                false,
                false,
                3.5,
            )?;
            idx += 1;
            continue;
        }

        // 普通段落（合并连续普通文本行）
        let mut para = vec![stripMdInlineMarkers(trimmed)];
        idx += 1;
        while idx < lines.len() {
            let nxt = lines[idx].trim();
            if nxt.is_empty()
                || nxt.starts_with('#')
                || nxt.starts_with("```")
                || nxt.starts_with('|')
                || nxt.starts_with('>')
                || parseMdListLine(lines[idx]).is_some()
            {
                break;
            }
            para.push(stripMdInlineMarkers(nxt));
            idx += 1;
        }
        engine.drawWrappedText(
            &para.join(" "),
            0.0,
            0.0,
            10.5,
            1.52,
            false,
            false,
            false,
            [30, 36, 46],
            HorizontalAlign::Left,
            false,
            false,
            7.0,
        )?;
    }

    if inCode && !codeBuf.is_empty() {
        engine.drawCodeBlock(&codeBuf.join("\n"))?;
    }

    engine.finish()
}

/// 2. 从 Word `WordDocumentIr` 导出保真排版 PDF（含标题大纲、样式、图片、表格、分页符与页码）。
#[cfg(feature = "word")]
pub fn buildPdfFromWordIr(
    ir: &WordDocumentIr,
    title: Option<&str>,
    assets: &BTreeMap<String, Vec<u8>>,
    opts: &PdfExportOptions,
) -> Result<Vec<u8>, DocError> {
    let mut effectiveOpts = opts.clone();
    // 继承 Word PageSetup（twips / 20 = pt）
    if ir.pageSetup.widthTwips > 0 && ir.pageSetup.heightTwips > 0 {
        effectiveOpts.pageWidthPt = (ir.pageSetup.widthTwips as f32) / 20.0;
        effectiveOpts.pageHeightPt = (ir.pageSetup.heightTwips as f32) / 20.0;
        effectiveOpts.landscape = ir.pageSetup.landscape;
        effectiveOpts.marginTopPt = (ir.pageSetup.marginTopTwips as f32) / 20.0;
        effectiveOpts.marginBottomPt = (ir.pageSetup.marginBottomTwips as f32) / 20.0;
        effectiveOpts.marginLeftPt = (ir.pageSetup.marginLeftTwips as f32) / 20.0;
        effectiveOpts.marginRightPt = (ir.pageSetup.marginRightTwips as f32) / 20.0;
    }
    if effectiveOpts.title.is_none()
        && let Some(t) = title.map(str::trim).filter(|s| !s.is_empty())
    {
        effectiveOpts.title = Some(t.to_owned());
    }
    if effectiveOpts.headerText.is_none()
        && let Some(hdr) = ir.headers.first()
    {
        let hdrText = hdr
            .blocks
            .iter()
            .map(crate::word::ir::blockPlainText)
            .collect::<Vec<_>>()
            .join(" ");
        if !hdrText.trim().is_empty() {
            effectiveOpts.headerText = Some(hdrText.trim().to_owned());
        }
    }
    if effectiveOpts.footerText.is_none()
        && let Some(ftr) = ir.footers.first()
    {
        let ftrText = ftr
            .blocks
            .iter()
            .map(crate::word::ir::blockPlainText)
            .collect::<Vec<_>>()
            .join(" ");
        if !ftrText.trim().is_empty() {
            effectiveOpts.footerText = Some(ftrText.trim().to_owned());
        }
    }

    let mut engine = PdfLayoutEngine::new(effectiveOpts);
    for block in &ir.blocks {
        renderWordBlockToPdf(&mut engine, block, assets)?;
    }
    engine.finish()
}

#[cfg(feature = "word")]
fn renderWordBlockToPdf(
    engine: &mut PdfLayoutEngine,
    block: &WordBlock,
    assets: &BTreeMap<String, Vec<u8>>,
) -> Result<(), DocError> {
    match block {
        WordBlock::Paragraph {
            headingLevel,
            listInfo,
            align,
            indent,
            spacing,
            sectionBreak,
            inlines,
            ..
        } => {
            if *sectionBreak && engine.cursorY > engine.contentTop + 1.0 {
                engine.startNewPage()?;
            }
            // 先绘制段落内嵌图片
            for imgId in collectInlineImageIds(inlines) {
                if let Some(bytes) = assets.get(&imgId) {
                    engine.drawImageBytes(bytes, 0.55)?;
                }
            }
            let plain = inlinesPlainText(inlines, false);
            let trimmed = plain.trim();
            if trimmed.is_empty() {
                engine.cursorY += 6.0;
                return Ok(());
            }
            if let Some(lvl) = headingLevel {
                return engine.drawHeading(*lvl, trimmed);
            }
            let styleSummary = summarizeParagraphRunStyle(inlines);
            let fontSize = styleSummary.fontSizePt.unwrap_or(10.5).clamp(7.0, 48.0);
            let leftIndent = ((indent.leftTwips.max(0) as f32) / 20.0).min(engine.contentW * 0.4)
                + listInfo
                    .as_ref()
                    .map(|l| 12.0 + (l.ilvl.min(6) as f32) * 14.0)
                    .unwrap_or(0.0);
            let rightIndent = ((indent.rightTwips.max(0) as f32) / 20.0).min(engine.contentW * 0.3);
            let beforePt = spacing
                .beforeTwips
                .map(|t| ((t as f32) / 20.0).min(36.0))
                .unwrap_or(0.0);
            let afterPt = spacing
                .afterTwips
                .map(|t| ((t as f32) / 20.0).min(36.0))
                .unwrap_or(6.0);
            if beforePt > 0.0 && engine.cursorY > engine.contentTop + 1.0 {
                engine.cursorY += beforePt;
            }
            let displayText = if let Some(li) = listInfo {
                let prefix = if li.ordered { "1. " } else { "• " };
                format!("{prefix}{trimmed}")
            } else {
                trimmed.to_owned()
            };
            let hAlign = match align {
                TextAlign::Center => HorizontalAlign::Center,
                TextAlign::Right => HorizontalAlign::Right,
                TextAlign::Left | TextAlign::Justify => HorizontalAlign::Left,
            };
            engine.drawWrappedText(
                &displayText,
                leftIndent,
                rightIndent,
                fontSize,
                1.48,
                styleSummary.bold,
                styleSummary.italic,
                styleSummary.code,
                styleSummary.color.unwrap_or([30, 36, 46]),
                hAlign,
                styleSummary.underline,
                styleSummary.strike,
                afterPt,
            )
        }
        WordBlock::Table {
            colWidthsTwips,
            rows,
            ..
        } => {
            if rows.is_empty() {
                return Ok(());
            }
            let maxCols = rows
                .iter()
                .map(|r| r.cells.iter().map(|c| c.gridSpan.max(1) as usize).sum::<usize>())
                .max()
                .unwrap_or(1)
                .clamp(1, maxTableColsPerPdf);
            let widths: Vec<f32> = if colWidthsTwips.len() >= maxCols {
                colWidthsTwips
                    .iter()
                    .take(maxCols)
                    .map(|&tw| ((tw as f32) / 20.0).max(24.0))
                    .collect()
            } else {
                vec![1.0f32; maxCols]
            };
            let hasHeader = rows.first().is_some_and(|r| r.isHeader);
            let tableRows: Vec<PdfTableRowData> = rows
                .iter()
                .take(maxTableRowsPerPdf)
                .map(|row| PdfTableRowData {
                    cells: row
                        .cells
                        .iter()
                        .map(|cell| {
                            let cellTxt = cell
                                .blocks
                                .iter()
                                .map(crate::word::ir::blockPlainText)
                                .collect::<Vec<_>>()
                                .join("\n");
                            PdfTableCellData {
                                text: cellTxt.trim().to_owned(),
                                colSpan: cell.gridSpan.max(1) as usize,
                                bold: row.isHeader,
                                italic: false,
                                align: HorizontalAlign::Left,
                                bgColor: cell.shading.as_deref().and_then(parseHexColorRgb),
                                textColor: None,
                            }
                        })
                        .collect(),
                })
                .collect();
            engine.drawSimpleTable(&tableRows, &widths, hasHeader, 9.5)
        }
        WordBlock::ContentControl { children, .. } => {
            for child in children {
                renderWordBlockToPdf(engine, child, assets)?;
            }
            Ok(())
        }
        WordBlock::PageBreak { .. } => engine.startNewPage(),
        WordBlock::PreservedOpaque {
            reason,
            fallbackText,
            ..
        } => {
            let label = fallbackText
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("[{}]", reason.labelZh()));
            engine.drawWrappedText(
                &label,
                8.0,
                8.0,
                9.5,
                1.4,
                false,
                true,
                false,
                [100, 110, 125],
                HorizontalAlign::Left,
                false,
                false,
                6.0,
            )
        }
    }
}

#[cfg(feature = "word")]
struct ParaRunSummary {
    fontSizePt: Option<f32>,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    code: bool,
    color: Option<[u8; 3]>,
}

#[cfg(feature = "word")]
fn summarizeParagraphRunStyle(inlines: &[WordInline]) -> ParaRunSummary {
    for inl in inlines {
        match inl {
            WordInline::Run { text, style } if !text.trim().is_empty() => {
                return ParaRunSummary {
                    fontSizePt: style.fontSizeHalfPt.map(|h| (h as f32) / 2.0),
                    bold: style.bold == Some(true),
                    italic: style.italic == Some(true),
                    underline: style.underline == Some(true),
                    strike: style.strike == Some(true),
                    code: style.code == Some(true),
                    color: style.color.as_deref().and_then(parseHexColorRgb),
                };
            }
            WordInline::Hyperlink { children, .. } => {
                let mut inner = summarizeParagraphRunStyle(children);
                inner.underline = true;
                if inner.color.is_none() {
                    inner.color = Some([9, 105, 218]);
                }
                return inner;
            }
            WordInline::RevisionIns { children, .. } => {
                return summarizeParagraphRunStyle(children);
            }
            _ => {}
        }
    }
    ParaRunSummary {
        fontSizePt: None,
        bold: false,
        italic: false,
        underline: false,
        strike: false,
        code: false,
        color: None,
    }
}

#[cfg(feature = "word")]
fn collectInlineImageIds(inlines: &[WordInline]) -> Vec<String> {
    let mut out = Vec::new();
    for inl in inlines {
        match inl {
            WordInline::Image { assetId, .. } if !assetId.is_empty() => out.push(assetId.clone()),
            WordInline::Hyperlink { children, .. } | WordInline::RevisionIns { children, .. } => {
                out.extend(collectInlineImageIds(children));
            }
            _ => {}
        }
    }
    out
}

/// 3. 从内存 Excel `WorkbookModel` 导出打印排版 PDF（支持宽表横向分页与表头重复）。
#[cfg(feature = "excel")]
pub fn buildPdfFromWorkbook(
    model: &mut WorkbookModel,
    sheetIdx: Option<usize>,
    opts: &PdfExportOptions,
) -> Result<Vec<u8>, DocError> {
    if model.sheets.is_empty() {
        return Err(DocError::bad("工作簿不包含可导出的工作表"));
    }
    let idx = sheetIdx.unwrap_or(model.activeSheet).min(model.sheets.len() - 1);
    ensureSheetLoaded(model, idx)?;

    let sheetName = model.sheets[idx].name.clone();
    let maxRow = model.sheets[idx].maxRow.min(maxTableRowsPerPdf as u32);
    let maxCol = model.sheets[idx].maxCol.min(maxTableColsPerPdf as u32);

    let mut effectiveOpts = opts.clone();
    if maxCol > 6 {
        effectiveOpts.landscape = true;
    }
    effectiveOpts.marginLeftPt = effectiveOpts.marginLeftPt.min(36.0);
    effectiveOpts.marginRightPt = effectiveOpts.marginRightPt.min(36.0);
    if effectiveOpts.title.is_none() {
        effectiveOpts.title = Some(sheetName.clone());
    }
    if effectiveOpts.headerText.is_none() {
        effectiveOpts.headerText = Some(sheetName.clone());
    }

    let mut engine = PdfLayoutEngine::new(effectiveOpts);
    engine.drawHeading(2, &sheetName)?;

    if maxRow == 0 || maxCol == 0 {
        engine.drawWrappedText(
            "（空白工作表）",
            0.0,
            0.0,
            10.0,
            1.4,
            false,
            true,
            false,
            [110, 119, 129],
            HorizontalAlign::Left,
            false,
            false,
            0.0,
        )?;
        return engine.finish();
    }

    let colsPerBand = 12usize;
    let totalCols = maxCol as usize;
    let mut bandStart = 0usize;
    while bandStart < totalCols {
        let bandEnd = (bandStart + colsPerBand).min(totalCols);
        if bandStart > 0 {
            engine.startNewPage()?;
            engine.drawHeading(3, &format!("{sheetName}（列 {}–{}）", bandStart + 1, bandEnd))?;
        }
        let colWidths: Vec<f32> = (bandStart..bandEnd)
            .map(|c| {
                model.sheets[idx]
                    .colWidthsPx
                    .get(&(c as u32))
                    .copied()
                    .unwrap_or(model.sheets[idx].defaultColWidthPx)
                    .clamp(32.0, 260.0)
            })
            .collect();

        let mut tableRows = Vec::with_capacity(maxRow as usize);
        for r in 0..maxRow {
            let mut cells = Vec::with_capacity(bandEnd - bandStart);
            for c in bandStart..bandEnd {
                let rawCell = model.sheets[idx].getCell(r, c as u32);
                let styleId = rawCell.style;
                let style = model.styles.get(styleId);
                let val = rawCell.unpack(&model.strings);
                let display = formatCellValue(&val, &style.numFmtCode, model.date1904).text;
                let align = match style.align.horizontal.as_deref() {
                    Some("center") => HorizontalAlign::Center,
                    Some("right") => HorizontalAlign::Right,
                    Some("left") => HorizontalAlign::Left,
                    _ => match val {
                        CellValue::Number(_) => HorizontalAlign::Right,
                        CellValue::Bool(_) | CellValue::Error(_) => HorizontalAlign::Center,
                        _ => HorizontalAlign::Left,
                    },
                };
                cells.push(PdfTableCellData {
                    text: display,
                    colSpan: 1,
                    bold: style.font.bold || r == 0,
                    italic: style.font.italic,
                    align,
                    bgColor: style.fill.bgRgb.as_deref().and_then(parseHexColorRgb),
                    textColor: style.font.colorRgb.as_deref().and_then(parseHexColorRgb),
                });
            }
            tableRows.push(PdfTableRowData { cells });
        }
        engine.drawSimpleTable(&tableRows, &colWidths, true, 8.5)?;
        bandStart = bandEnd;
    }

    engine.finish()
}

/// 4. 从结构化 `CreateWorkbookSpec`（供 `/api/docs/create` 与 `docCreate` 创建表格 PDF）生成 PDF。
#[cfg(feature = "excel")]
pub fn buildPdfFromSheetsSpec(
    spec: &CreateWorkbookSpec,
    title: Option<&str>,
    opts: &PdfExportOptions,
) -> Result<Vec<u8>, DocError> {
    let mut effectiveOpts = opts.clone();
    let maxCols = spec
        .sheets
        .iter()
        .map(|s| {
            s.headers
                .len()
                .max(s.rows.iter().map(Vec::len).max().unwrap_or(0))
        })
        .max()
        .unwrap_or(1);
    if maxCols > 6 {
        effectiveOpts.landscape = true;
    }
    if effectiveOpts.title.is_none()
        && let Some(t) = title.map(str::trim).filter(|s| !s.is_empty())
    {
        effectiveOpts.title = Some(t.to_owned());
    }
    let mut engine = PdfLayoutEngine::new(effectiveOpts);
    if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
        engine.drawHeading(1, t)?;
    }

    for (sIdx, sheet) in spec.sheets.iter().enumerate() {
        if sIdx > 0 {
            engine.startNewPage()?;
        }
        let name = if sheet.name.trim().is_empty() {
            format!("Sheet{}", sIdx + 1)
        } else {
            sheet.name.trim().to_owned()
        };
        engine.drawHeading(2, &name)?;

        let totalCols = sheet
            .headers
            .len()
            .max(sheet.rows.iter().map(Vec::len).max().unwrap_or(0))
            .clamp(1, maxTableColsPerPdf);
        let colsPerBand = 12usize;
        let hasHeader = !sheet.headers.is_empty();
        let mut bandStart = 0usize;
        while bandStart < totalCols {
            let bandEnd = (bandStart + colsPerBand).min(totalCols);
            let bandCols = bandEnd - bandStart;
            if bandStart > 0 {
                engine.startNewPage()?;
                engine.drawHeading(3, &format!("{name}（列 {}–{}）", bandStart + 1, bandEnd))?;
            }
            let mut tableRows = Vec::new();
            if hasHeader {
                let mut cells = Vec::with_capacity(bandCols);
                for c in bandStart..bandEnd {
                    cells.push(PdfTableCellData {
                        text: sheet.headers.get(c).cloned().unwrap_or_default(),
                        colSpan: 1,
                        bold: true,
                        italic: false,
                        align: HorizontalAlign::Left,
                        bgColor: Some([241, 245, 249]),
                        textColor: Some([20, 26, 36]),
                    });
                }
                tableRows.push(PdfTableRowData { cells });
            }
            for row in sheet.rows.iter().take(maxTableRowsPerPdf) {
                let mut cells = Vec::with_capacity(bandCols);
                for c in bandStart..bandEnd {
                    let (txt, align) = match row.get(c) {
                        Some(serde_json::Value::Null) | None => (String::new(), HorizontalAlign::Left),
                        Some(serde_json::Value::String(s)) => (s.clone(), HorizontalAlign::Left),
                        Some(serde_json::Value::Number(n)) => (n.to_string(), HorizontalAlign::Right),
                        Some(serde_json::Value::Bool(b)) => {
                            (if *b { "TRUE" } else { "FALSE" }.to_owned(), HorizontalAlign::Center)
                        }
                        Some(other) => (other.to_string(), HorizontalAlign::Left),
                    };
                    cells.push(PdfTableCellData {
                        text: txt,
                        colSpan: 1,
                        bold: false,
                        italic: false,
                        align,
                        bgColor: None,
                        textColor: None,
                    });
                }
                tableRows.push(PdfTableRowData { cells });
            }
            let widths = vec![1.0f32; bandCols];
            engine.drawSimpleTable(&tableRows, &widths, hasHeader, 9.0)?;
            bandStart = bandEnd;
        }
    }

    engine.finish()
}

/// 将 HarfRust 整形字形安全转换为 `krilla` 字形序列：
/// - 将字节簇边界对齐到合法 UTF-8 字符边界，防越界或切半字节 panic；
/// - 同一簇内的多字形共享一致的 `start..end` 文本区间（`krilla` 自动生成 `/ActualText`）；
/// - 同时兼容 LTR（递增簇）与 RTL（递减簇）。
fn buildKrillaGlyphs(text: &str, glyphs: &[ShapedGlyph], fontSize: f32) -> Vec<KrillaGlyph> {
    let snapFloor = |pos: usize| -> usize {
        let mut idx = pos.min(text.len());
        while idx > 0 && !text.is_char_boundary(idx) {
            idx -= 1;
        }
        idx
    };

    let mut sortedClusters: Vec<usize> = glyphs
        .iter()
        .map(|g| snapFloor(g.cluster as usize))
        .collect();
    sortedClusters.sort_unstable();
    sortedClusters.dedup();

    let mut kGlyphs = Vec::with_capacity(glyphs.len());
    for g in glyphs {
        let start = snapFloor(g.cluster as usize);
        let end = match sortedClusters.binary_search(&start) {
            Ok(pos) => sortedClusters.get(pos + 1).copied().unwrap_or(text.len()),
            Err(pos) => sortedClusters.get(pos).copied().unwrap_or(text.len()),
        };
        let safeEnd = end.max(start);
        kGlyphs.push(KrillaGlyph::new(
            GlyphId::new(g.glyphId),
            g.xAdvance / fontSize,
            g.xOffset / fontSize,
            g.yOffset / fontSize,
            0.0,
            start..safeEnd,
            None,
        ));
    }
    kGlyphs
}

#[cfg(any(feature = "word", feature = "excel"))]
fn parseHexColorRgb(raw: &str) -> Option<[u8; 3]> {
    let clean = raw.trim().trim_start_matches('#');
    if !clean.is_ascii() {
        return None;
    }
    let hex = if clean.len() == 8 { &clean[2..] } else { clean };
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b])
}

fn parseMdHeading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes)
        && let Some(rest) = line[hashes..].strip_prefix(' ')
    {
        return Some((hashes as u8, rest.trim()));
    }
    None
}

fn parseMdListLine(line: &str) -> Option<(usize, String, &str)> {
    let leadingSpaces = line.bytes().take_while(|&b| b == b' ').count();
    let indentLvl = (leadingSpaces / 2).min(6);
    let trimmed = &line[leadingSpaces..];
    for prefix in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return Some((indentLvl, "•".to_owned(), rest.trim()));
        }
    }
    let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0
        && let Some(rest) = trimmed[digits..].strip_prefix(". ")
    {
        return Some((indentLvl, format!("{}.", &trimmed[..digits]), rest.trim()));
    }
    None
}

fn isMdTableSeparator(line: &str) -> bool {
    line.starts_with('|')
        && line.contains('-')
        && line
            .bytes()
            .all(|b| matches!(b, b'|' | b'-' | b':' | b' ' | b'\t'))
}

fn splitMdTableRow(line: &str) -> Vec<String> {
    line.trim()
        .trim_start_matches('|')
        .trim_end_matches('|')
        .split('|')
        .map(|s| s.trim().replace("\\|", "|"))
        .collect()
}

fn stripMdInlineMarkers(raw: &str) -> String {
    let mut s = raw.to_owned();
    // 把 [label](url) 规范为 label
    while let Some(openB) = s.find('[') {
        if let Some(closeBRel) = s[openB + 1..].find("](") {
            let closeB = openB + 1 + closeBRel;
            if let Some(closePRel) = s[closeB + 2..].find(')') {
                let closeP = closeB + 2 + closePRel;
                let label = s[openB + 1..closeB].to_owned();
                let prefixStart = if openB > 0 && s.as_bytes()[openB - 1] == b'!' {
                    openB - 1
                } else {
                    openB
                };
                s.replace_range(prefixStart..=closeP, &label);
                continue;
            }
        }
        break;
    }
    s.replace("**", "")
        .replace("__", "")
        .replace("~~", "")
        .replace('`', "")
}
