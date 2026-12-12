//! 基于 `hayro 0.10` 的 `PdfBackend` 纯 Rust 实现（D1 查看与页面光栅化）。
//!
//! - 密码解锁与 xref 损坏重建由 `hayro-syntax` 承担；
//! - CJK 预定义 CMap（`Adobe-GB1`/`CNS1`/`Japan1`/`Korea1`）及未嵌入字体经 `SystemFontProvider` 回退到系统字体；
//! - 渲染采用 `hayro::render_into` + `Affine` 视口裁剪，支持 0.5× 低清全页预渲染与 512×512 高清 Tile；
//! - 文本层与扫描检测通过自定义 `hayro_interpret::Device` 共用同一套页面解析。

use crate::{
    error::DocError,
    pdf::{
        PdfBackend, PdfDocInfo, PdfEmbeddedFile, PdfFormField, PdfOutlineResult, PdfPageMeta,
        PdfPageOverlay, PdfTileRequest,
        annot::extractPageAnnotationsAndLinks,
        form::extractAcroFormFields,
        outline::{
            buildPageIdMap, extractDocInfo, extractEmbeddedFiles, extractNamedDests,
            extractOutlineAndLabels,
        },
        scanDetect::evaluateScanPage,
        signature::{PdfSignatureSummary, inspectPdfSignatures},
        textLayer::{PdfTextLayer, RawGlyphSample, buildTextLayer},
    },
    render::{
        RenderedTile, TileFormat, chooseOptimalTileFormat, encodeTileBytes,
    },
    text::{CidCollection, FontDescriptor, FontProvider, FontStyleKind, SystemFontProvider},
};
use hayro::{RenderCache, RenderSettings, render_into};
use hayro_cmap::{BfString, CidFamily};
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterSettings, SoftMask,
    font::{FontData, FontQuery, GlyphRun},
    interpret_page,
    util::TransformExt,
};
use hayro_syntax::{LoadPdfError, Pdf, object::ObjectIdentifier, page::Rotation};
use kurbo::{Affine, BezPath, Point, Rect};
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use vello_cpu::{Pixmap, RenderContext, Resources, color::palette::css::WHITE, peniko::ImageAlphaType};

const maxPageOperators: usize = 500_000;
const maxTilePixelDim: u32 = 2048;
const previewScaleFactor: f32 = 0.5;
const maxPreviewEdgePx: u32 = 768;

/// `hayro 0.10` PDF 后端适配器。
pub struct HayroPdfBackend {
    pdf: Pdf,
    encrypted: bool,
    interpreterSettings: InterpreterSettings,
    pageMap: HashMap<ObjectIdentifier, u32>,
    namedDests: HashMap<String, u32>,
    pageLabels: Vec<String>,
    scanCache: HashMap<u32, bool>,
    signatureSummary: PdfSignatureSummary,
}

impl HayroPdfBackend {
    pub fn openBytes(
        bytes: Arc<Vec<u8>>,
        password: &str,
        fontCachePath: Option<&Path>,
    ) -> Result<Self, DocError> {
        let encryptedHint = !password.is_empty() || detectEncryptTrailer(&bytes);
        let pdf = Pdf::new_with_password(bytes, password).map_err(|err| match err {
            LoadPdfError::Decryption(_) => {
                if password.is_empty() {
                    DocError::encrypted("PDF 已加密，请输入打开密码")
                } else {
                    DocError::encrypted("PDF 密码不正确，请重新输入")
                }
            }
            LoadPdfError::Invalid => {
                DocError::new(400, "MALFORMED", "PDF 文件结构损坏或不受支持，无法解析")
            }
        })?;

        let fontProvider = Arc::new(SystemFontProvider::new(fontCachePath));
        let interpreterSettings = buildInterpreterSettings(fontProvider);
        let pageMap = buildPageIdMap(&pdf);
        let namedDests = extractNamedDests(&pdf, &pageMap);
        let outlineRes = extractOutlineAndLabels(&pdf);
        let signatureSummary = inspectPdfSignatures(&pdf);

        Ok(Self {
            pdf,
            encrypted: encryptedHint,
            interpreterSettings,
            pageMap,
            namedDests,
            pageLabels: outlineRes.pageLabels,
            scanCache: HashMap::new(),
            signatureSummary,
        })
    }

    fn pageRef(&self, pageNum: u32) -> Result<&hayro_syntax::page::Page<'_>, DocError> {
        if pageNum == 0 {
            return Err(DocError::bad("PDF 页码必须从 1 开始"));
        }
        let idx = (pageNum - 1) as usize;
        self.pdf
            .pages()
            .get(idx)
            .ok_or_else(|| DocError::notFound("请求的 PDF 页码超出文档总页数"))
    }

    fn checkPageOperatorBudget(page: &hayro_syntax::page::Page<'_>) -> Result<(), DocError> {
        let mut iter = page.operations();
        let mut count = 0usize;
        while iter.next().is_some() {
            count += 1;
            if count > maxPageOperators {
                return Err(DocError::new(
                    400,
                    "RESOURCE_LIMIT",
                    "PDF 单页图形指令数量超过安全上限",
                ));
            }
        }
        Ok(())
    }
}

impl PdfBackend for HayroPdfBackend {
    fn pageCount(&self) -> u32 {
        self.pdf.pages().len() as u32
    }

    fn isEncrypted(&self) -> bool {
        self.encrypted
    }

    fn docInfo(&self) -> PdfDocInfo {
        extractDocInfo(&self.pdf)
    }

    fn pageMeta(&mut self, pageNum: u32) -> Result<PdfPageMeta, DocError> {
        let (widthPt, heightPt, rotation) = {
            let page = self.pageRef(pageNum)?;
            let (w, h) = page.render_dimensions();
            let rot = match page.rotation() {
                Rotation::None => 0,
                Rotation::Horizontal => 90,
                Rotation::Flipped => 180,
                Rotation::FlippedHorizontal => 270,
            };
            (w, h, rot)
        };
        let label = self.pageLabels.get((pageNum - 1) as usize).cloned();
        let suspectedScan = self.scanCache.get(&pageNum).copied().unwrap_or(false);
        Ok(PdfPageMeta {
            page: pageNum,
            widthPt,
            heightPt,
            rotation,
            label,
            suspectedScan,
        })
    }

    fn allPagesMeta(&mut self) -> Vec<PdfPageMeta> {
        let count = self.pageCount();
        let mut out = Vec::with_capacity(count as usize);
        for pageNum in 1..=count {
            if let Ok(meta) = self.pageMeta(pageNum) {
                out.push(meta);
            }
        }
        out
    }

    fn renderTile(
        &mut self,
        req: &PdfTileRequest,
        cancelled: &AtomicBool,
    ) -> Result<RenderedTile, DocError> {
        if cancelled.load(Ordering::Acquire) {
            return Err(DocError::cancelled());
        }
        let page = self.pageRef(req.page)?;
        Self::checkPageOperatorBudget(page)?;
        let (pageW, pageH) = page.render_dimensions();
        if pageW <= 0.0 || pageH <= 0.0 {
            return Err(DocError::bad("PDF 页面尺寸无效"));
        }

        let (outW, outH, transform) = if req.preview {
            let maxSide = pageW.max(pageH);
            let scale = previewScaleFactor.min((maxPreviewEdgePx as f32) / maxSide);
            let w = ((pageW * scale).ceil() as u32).clamp(1, maxPreviewEdgePx);
            let h = ((pageH * scale).ceil() as u32).clamp(1, maxPreviewEdgePx);
            let tf = Affine::scale(scale as f64) * page.initial_transform(true).to_kurbo();
            (w, h, tf)
        } else {
            let scale = (req.zoom.clamp(0.25, 4.0) * (req.dpr.clamp(1, 3) as f32)) as f64;
            let fullW = ((pageW as f64) * scale).ceil().max(1.0) as u32;
            let fullH = ((pageH as f64) * scale).ceil().max(1.0) as u32;
            let tileSize = req.tileSize.clamp(128, 1024);
            let originX = req.tileX.saturating_mul(tileSize);
            let originY = req.tileY.saturating_mul(tileSize);
            if originX >= fullW || originY >= fullH {
                return Err(DocError::bad("请求的 Tile 坐标超出页面范围"));
            }
            let w = (fullW - originX).min(tileSize).min(maxTilePixelDim);
            let h = (fullH - originY).min(tileSize).min(maxTilePixelDim);
            let tf = Affine::translate((-(originX as f64), -(originY as f64)))
                * Affine::scale(scale)
                * page.initial_transform(true).to_kurbo();
            (w, h, tf)
        };

        if cancelled.load(Ordering::Acquire) {
            return Err(DocError::cancelled());
        }

        let mut ctx = RenderContext::new(outW as u16, outH as u16);
        let cache = RenderCache::new();
        let renderSettings = RenderSettings::default();
        render_into(
            page,
            &cache,
            &self.interpreterSettings,
            &renderSettings,
            &mut ctx,
            transform,
        );
        ctx.flush();

        if cancelled.load(Ordering::Acquire) {
            return Err(DocError::cancelled());
        }

        let mut pixmap = Pixmap::new(outW as u16, outH as u16);
        ctx.render_with(
            &mut pixmap,
            &mut Resources::default(),
            vello_cpu::RasterizerSettings {
                target_init: vello_cpu::TargetInit::Clear(WHITE),
                ..Default::default()
            },
        );
        let rgba = pixmap.take_rgba8(ImageAlphaType::Alpha);
        let chosenFmt = chooseOptimalTileFormat(&rgba, outW, outH, req.format);
        let bytes = encodeTileBytes(&rgba, outW, outH, chosenFmt)?;

        Ok(RenderedTile {
            width: outW,
            height: outH,
            format: chosenFmt,
            contentType: chosenFmt.contentType().to_owned(),
            revision: req.revision.clone(),
            bytes,
        })
    }

    fn renderPagePng(
        &mut self,
        pageNum: u32,
        dpi: f32,
        maxEdgePx: u32,
        cancelled: &AtomicBool,
    ) -> Result<(u32, u32, Vec<u8>), DocError> {
        if cancelled.load(Ordering::Acquire) {
            return Err(DocError::cancelled());
        }
        let page = self.pageRef(pageNum)?;
        Self::checkPageOperatorBudget(page)?;
        let (pageW, pageH) = page.render_dimensions();
        if pageW <= 0.0 || pageH <= 0.0 {
            return Err(DocError::bad("PDF 页面尺寸无效"));
        }
        let targetScale = (dpi.clamp(36.0, 300.0)) / 72.0;
        let maxSide = pageW.max(pageH);
        let clampedEdge = maxEdgePx.clamp(128, 4096) as f32;
        let scale = targetScale.min(clampedEdge / maxSide);
        let outW = ((pageW * scale).ceil() as u32).clamp(1, 4096);
        let outH = ((pageH * scale).ceil() as u32).clamp(1, 4096);

        let transform = Affine::scale(scale as f64) * page.initial_transform(true).to_kurbo();
        let mut ctx = RenderContext::new(outW as u16, outH as u16);
        let cache = RenderCache::new();
        let renderSettings = RenderSettings::default();
        render_into(
            page,
            &cache,
            &self.interpreterSettings,
            &renderSettings,
            &mut ctx,
            transform,
        );
        ctx.flush();

        let mut pixmap = Pixmap::new(outW as u16, outH as u16);
        ctx.render_with(
            &mut pixmap,
            &mut Resources::default(),
            vello_cpu::RasterizerSettings {
                target_init: vello_cpu::TargetInit::Clear(WHITE),
                ..Default::default()
            },
        );
        let rgba = pixmap.take_rgba8(ImageAlphaType::Alpha);
        let pngBytes = encodeTileBytes(&rgba, outW, outH, TileFormat::Png)?;
        Ok((outW, outH, pngBytes))
    }

    fn extractTextLayer(&mut self, pageNum: u32) -> Result<PdfTextLayer, DocError> {
        let page = self.pageRef(pageNum)?;
        Self::checkPageOperatorBudget(page)?;
        let (pageW, pageH) = page.render_dimensions();
        let pageTransform = page.initial_transform(true).to_kurbo();
        let target = Rect::new(0.0, 0.0, pageW as f64, pageH as f64);

        let interpCache = hayro_interpret::InterpreterCache::new();
        let mut ctx = Context::new(
            pageTransform,
            target,
            &interpCache,
            page.xref(),
            self.interpreterSettings.clone(),
        );
        let mut device = TextAndScanDevice::new(pageW, pageH);
        interpret_page(page, &mut ctx, &mut device);

        let pageArea = (pageW * pageH).max(1.0);
        let scanStats = evaluateScanPage(
            device.nonWhitespaceChars,
            device.imageCount,
            device.maxImageArea / pageArea,
            device.totalImageArea / pageArea,
        );
        let (_, links) = extractPageAnnotationsAndLinks(
            page,
            pageNum,
            self.pdf.xref(),
            &self.pageMap,
            &self.namedDests,
        );
        self.scanCache.insert(pageNum, scanStats.suspectedScan);
        Ok(buildTextLayer(
            pageNum,
            pageW,
            pageH,
            device.samples,
            links,
            scanStats.suspectedScan,
        ))
    }

    fn outlineAndLabels(&self) -> PdfOutlineResult {
        extractOutlineAndLabels(&self.pdf)
    }

    fn pageOverlay(&self, pageNum: u32) -> Result<PdfPageOverlay, DocError> {
        let page = self.pageRef(pageNum)?;
        let (annotations, _) = extractPageAnnotationsAndLinks(
            page,
            pageNum,
            self.pdf.xref(),
            &self.pageMap,
            &self.namedDests,
        );
        let formFields = extractAcroFormFields(&self.pdf)
            .into_iter()
            .filter(|f| f.page == Some(pageNum))
            .collect();
        Ok(PdfPageOverlay {
            page: pageNum,
            annotations,
            formFields,
        })
    }

    fn allFormFields(&self) -> Vec<PdfFormField> {
        extractAcroFormFields(&self.pdf)
    }

    fn embeddedFiles(&self) -> Vec<PdfEmbeddedFile> {
        extractEmbeddedFiles(&self.pdf)
    }

    fn signatureSummary(&self) -> PdfSignatureSummary {
        self.signatureSummary.clone()
    }
}

fn buildInterpreterSettings(provider: Arc<SystemFontProvider>) -> InterpreterSettings {
    let mut settings = InterpreterSettings::default();
    let fontResolver = Arc::new(move |query: &FontQuery| -> Option<(FontData, u32)> {
        match query {
            FontQuery::Standard(stdFont) => Some(stdFont.get_font_data()),
            FontQuery::Fallback(fb) => {
                let weight = if fb.is_bold {
                    700
                } else {
                    (fb.font_weight as u16).clamp(100, 900)
                };
                let style = if fb.is_italic {
                    FontStyleKind::Italic
                } else {
                    FontStyleKind::Normal
                };
                // 1. 优先处理未嵌入 CJK CID 字体的预定义 CMap 字符集
                if let Some(ref cc) = fb.character_collection {
                    let cidCol = match cc.family {
                        CidFamily::AdobeGB1 => Some(CidCollection::AdobeGb1),
                        CidFamily::AdobeCNS1 => Some(CidCollection::AdobeCns1),
                        CidFamily::AdobeJapan1 => Some(CidCollection::AdobeJapan1),
                        CidFamily::AdobeKorea1 => Some(CidCollection::AdobeKorea1),
                        _ => None,
                    };
                    if let Some(col) = cidCol
                        && let Some(loaded) = provider.resolveCidFallback(col, weight)
                    {
                        let data: FontData = loaded.data;
                        return Some((data, loaded.faceIndex));
                    }
                }
                // 2. 按家族名 / PostScript 名走系统字体与度量等价别名链
                let candidateFamily = fb
                    .font_family
                    .as_deref()
                    .or(fb.font_name.as_deref())
                    .or(fb.post_script_name.as_deref())
                    .unwrap_or("");
                if !candidateFamily.is_empty() {
                    let desc = FontDescriptor {
                        family: candidateFamily.to_owned(),
                        weight,
                        style,
                        sampleChar: None,
                    };
                    if let Some(loaded) = provider.resolveFont(&desc) {
                        let data: FontData = loaded.data;
                        return Some((data, loaded.faceIndex));
                    }
                }
                // 3. 退回 hayro 内置 Standard 14 兜底字体
                Some(fb.pick_standard_font().get_font_data())
            }
        }
    });
    settings.font_resolver = fontResolver;
    settings
}

fn detectEncryptTrailer(bytes: &[u8]) -> bool {
    let tailStart = bytes.len().saturating_sub(8192);
    let tail = &bytes[tailStart..];
    tail.windows(8).any(|w| w == b"/Encrypt")
}

/// 轻量 `hayro_interpret::Device`：同步采集定位字形样本与图像覆盖面积，不执行像素光栅化。
struct TextAndScanDevice {
    pageW: f32,
    pageH: f32,
    samples: Vec<RawGlyphSample>,
    nonWhitespaceChars: usize,
    imageCount: usize,
    maxImageArea: f32,
    totalImageArea: f32,
}

impl TextAndScanDevice {
    fn new(pageW: f32, pageH: f32) -> Self {
        Self {
            pageW,
            pageH,
            samples: Vec::new(),
            nonWhitespaceChars: 0,
            imageCount: 0,
            maxImageArea: 0.0,
            totalImageArea: 0.0,
        }
    }
}

impl Device<'_> for TextAndScanDevice {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'_>, _: &DrawMode) {}

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'_>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }

    fn draw_glyph_run(
        &mut self,
        glyphRun: &GlyphRun<'_, '_>,
        props: DrawProps<'_>,
        _: &DrawMode,
    ) {
        let glyphs = glyphRun.glyphs();
        if glyphs.is_empty() {
            return;
        }
        // hayro-interpret 将每个字形矩阵额外缩放到 1 / UNITS_PER_EM（1/1000）字体单位空间
        const upemScale: f64 = 1000.0;
        for (idx, pg) in glyphs.iter().enumerate() {
            let tf = props.transform * pg.transform();
            let [a, b, c, d, e, f] = tf.as_coeffs();
            let unitScaleX = (a * a + b * b).sqrt();
            let unitScaleY = (c * c + d * d).sqrt();
            let fontH = ((unitScaleY * upemScale) as f32).max(1.0);
            let emScaleX = ((unitScaleX * upemScale) as f32).max(1.0);
            let originX = e as f32;
            let baselineY = f as f32;

            // 优先使用字体真实 advance_width（字体单位 × unitScaleX = 页面 pt），缺失时用相邻字形距离估算
            let exactAdvance = match &**pg {
                hayro_interpret::font::Glyph::Outline(g) => g.advance_width(),
                hayro_interpret::font::Glyph::Type3(g) => g.advance_width(),
            }
            .map(|adv| (adv as f64 * unitScaleX) as f32)
            .filter(|&w| w > 0.1 && w < self.pageW.max(1.0));

            let nextOriginX = glyphs.get(idx + 1).map(|next| {
                let ntf = props.transform * next.transform();
                ntf.as_coeffs()[4] as f32
            });
            let defaultW = (emScaleX * 0.55).clamp(1.0, self.pageW.max(1.0));
            let glyphW = exactAdvance
                .or_else(|| {
                    nextOriginX
                        .map(|nx| (nx - originX).abs())
                        .filter(|&w| w > 0.2 && w < fontH * 2.5)
                })
                .unwrap_or(defaultW);

            let (text, unknown) = match pg.as_unicode() {
                Some(BfString::Char(ch)) => {
                    if !ch.is_whitespace() {
                        self.nonWhitespaceChars += 1;
                    }
                    (ch.to_string(), false)
                }
                Some(BfString::String(s)) => {
                    self.nonWhitespaceChars += s.chars().filter(|ch| !ch.is_whitespace()).count();
                    (s, false)
                }
                None => {
                    // 推断不出 Unicode 的字形在文本层标记为 unknown，不臆造字符
                    let code = pg.char_code();
                    if (0x20..=0x7E).contains(&code) {
                        let ch = code as u8 as char;
                        if !ch.is_whitespace() {
                            self.nonWhitespaceChars += 1;
                        }
                        (ch.to_string(), false)
                    } else {
                        (String::new(), true)
                    }
                }
            };

            let topY = (baselineY - fontH * 0.85).clamp(0.0, self.pageH);
            self.samples.push(RawGlyphSample {
                text,
                unknown,
                x: originX.clamp(0.0, self.pageW),
                y: topY,
                w: glyphW.clamp(0.5, self.pageW),
                h: fontH.clamp(1.0, self.pageH),
                baselineY,
            });
        }
    }

    fn draw_image(&mut self, _: Image<'_, '_>, props: ImageDrawProps<'_>) {
        // PDF 图像位于单位正方形 [0,1]×[0,1]，经 transform 映射到页面空间
        let corners = [
            props.transform * Point::new(0.0, 0.0),
            props.transform * Point::new(1.0, 0.0),
            props.transform * Point::new(0.0, 1.0),
            props.transform * Point::new(1.0, 1.0),
        ];
        let mut minX = f64::MAX;
        let mut minY = f64::MAX;
        let mut maxX = f64::MIN;
        let mut maxY = f64::MIN;
        for pt in corners {
            minX = minX.min(pt.x);
            minY = minY.min(pt.y);
            maxX = maxX.max(pt.x);
            maxY = maxY.max(pt.y);
        }
        let w = (maxX - minX).clamp(0.0, self.pageW as f64) as f32;
        let h = (maxY - minY).clamp(0.0, self.pageH as f64) as f32;
        let area = w * h;
        if area > 16.0 {
            self.imageCount += 1;
            self.maxImageArea = self.maxImageArea.max(area);
            self.totalImageArea += area;
        }
    }

    fn pop_clip(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}
