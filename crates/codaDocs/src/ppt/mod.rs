//! 原生 PPT 引擎（D5：`codaDocs::ppt`）。
//!
//! 遵循 `docs/codaDocsPptDesign.md`：
//! - `PptSession`：实现 `DocSession`，统一封装 `.pptx`/`.pptm`/`.ppsx`/`.ppsm`/`.potx` 原生会话
//!   与 `.ppt`/`.pps`/`.pot`/`.odp` 只读大纲会话；
//! - 支持按页懒加载（`CDT-D8`）、四级继承（`CDT-D1`）、187 种 ECMA-376 预设几何（`CDT-D4`）、
//!   SmartArt 与复杂对象原样保留（`CDT-D5`）、全部 8 组 `ppt.*` 局部写回操作（`CDT-D2`）、
//!   `SlideIR → DisplayList → VelloRasterizer` 瓦片/PNG 渲染与 `krilla` PDF 导出（`CDT-D6`）、
//!   4 主题 × 8 版式模板化生成与溢出检测（`CDT-D7`）。

pub mod cascade;
pub mod compat;
pub mod ir;
pub mod pptxGenerator;
pub mod pptxPatcher;
pub mod pptxReader;
pub mod pptxRender;
pub mod presetGeom;
pub mod smartArt;

use crate::{
    container::{ZipPackage, normalizeOpcPartName},
    error::DocError,
    ooxml::{
        DocProps, DocPropsPatch, Relationships, opc::relsPathForPart, readDocProps,
    },
    ppt::{
        compat::{LegacyPresentation, readLegacyPptOutline, readOdpOutline},
        ir::{
            AddSlideElementSpec, ElementKey, FillStyle, PptSearchHit, PresentationIr, SlideElement,
            SlideIr, SlideSummary, StrokeStyle, TextBodyIr, TransformEmu, defaultSlideHeightEmu,
            defaultSlideWidthEmu,
        },
        pptxGenerator::{
            CreatePresentationSpec, PptGenerationSummary, buildPptxFromSpec,
            parseMarkdownToPresentationSpec, upgradeLegacyPresentationToPptx,
        },
        pptxPatcher::{
            addInternalRelAlways, allocatePartName, buildElementFromAddSpec, buildMinimalNewSlideXml,
            buildPptPatchPlan, detectSafeImageMagic, ensureSlideLayoutRel, relativeMediaTarget,
            relativeSlideTargetFromPres,
        },
        pptxReader::{
            LoadedSlide, ParsedPresentationShell, SlideSlot, buildSlideSummary, imageRelType,
            loadSlideFromZip, parsePresentationShell, slideRelType,
        },
        pptxRender::{renderSlidePngBytes, renderSlideTileEncoded},
        presetGeom::buildShapeGeometry,
    },
    render::{TileCache, VelloRasterizer, defaultTileCacheBytes},
    session::{CommittedOp, DocSession},
    text::{HarfRustShaper, SystemFontProvider},
};
use base64::{Engine as _, engine::general_purpose::STANDARD as base64Std};
use regex::RegexBuilder;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    io::Write,
    path::{Path, PathBuf},
};

pub use pptxGenerator::{
    CreateSlideSpec, buildPptxFromSpec as generatePptxFromSpec,
    parseMarkdownToPresentationSpec as markdownToPresentationSpec,
};

enum PptBackendState {
    Native {
        shell: Box<ParsedPresentationShell>,
        presentationDirty: bool,
        removedParts: HashSet<String>,
        pendingMedia: BTreeMap<String, Vec<u8>>,
        pendingRawParts: BTreeMap<String, Vec<u8>>,
    },
    LegacyReadOnly {
        legacy: LegacyPresentation,
        summaries: Vec<SlideSummary>,
        slides: Vec<SlideIr>,
    },
}

/// 单个打开的 PPT 演示文稿会话（运行在 `--coda-doc-session-worker` 隔离子进程内）。
pub struct PptSession {
    sourcePath: PathBuf,
    formatTag: String,
    isTemplate: bool,
    isLegacyReadOnly: bool,
    readOnly: bool,
    readOnlyReason: Option<String>,
    docProps: DocProps,
    docPropsPatch: Option<DocPropsPatch>,
    partCount: usize,
    revisionCounter: u64,
    state: PptBackendState,
    tileCache: TileCache,
    fontProvider: SystemFontProvider,
    shaper: HarfRustShaper,
    rasterizer: VelloRasterizer,
}

impl PptSession {
    pub fn open(
        path: &Path,
        formatTag: &str,
        readOnly: bool,
        readOnlyReason: Option<String>,
        fontCachePath: Option<&Path>,
    ) -> Result<Self, DocError> {
        let fmt = formatTag.trim().trim_start_matches('.').to_ascii_lowercase();
        let fontProvider = SystemFontProvider::new(fontCachePath);
        let shaper = HarfRustShaper::default();
        let rasterizer = VelloRasterizer;
        let tileCache = TileCache::new(defaultTileCacheBytes);

        // 旧版 .ppt / .pps / .pot 与 .odp：只读大纲 + 可升级为 .pptx 副本
        if matches!(fmt.as_str(), "ppt" | "pps" | "pot" | "odp") {
            let legacy = if fmt == "odp" {
                readOdpOutline(path)?
            } else {
                readLegacyPptOutline(path, &fmt)?
            };
            let (summaries, slides) = legacy.toReadOnlySlides();
            let reason = Some(format!(
                "{} 为只读兼容格式，可预览大纲或一键升级为可编辑 .pptx 副本",
                fmt.to_ascii_uppercase()
            ));
            return Ok(Self {
                sourcePath: path.to_path_buf(),
                formatTag: fmt,
                isTemplate: false,
                isLegacyReadOnly: true,
                readOnly: true,
                readOnlyReason: reason,
                docProps: DocProps {
                    slides: Some(slides.len() as u32),
                    ..Default::default()
                },
                docPropsPatch: None,
                partCount: slides.len(),
                revisionCounter: 1,
                state: PptBackendState::LegacyReadOnly {
                    legacy,
                    summaries,
                    slides,
                },
                tileCache,
                fontProvider,
                shaper,
                rasterizer,
            });
        }

        // 原生 OOXML（.pptx / .pptm / .ppsx / .ppsm / .potx）
        let file = File::open(path)
            .map_err(|_| DocError::new(404, "NOT_FOUND", "无法打开演示文稿文件"))?;
        let mut zip = ZipPackage::open(file)?;
        let partCount = zip.entries().len();
        let mut docProps = readDocProps(&mut zip).unwrap_or_default();
        let shell = parsePresentationShell(&mut zip)?;
        docProps.slides = Some(shell.slideSlots.len() as u32);

        let isTemplate = fmt == "potx";
        let effectiveReadOnly = readOnly;
        let effectiveReason = if isTemplate && readOnlyReason.is_none() {
            Some("模板文件（.potx）：建议按模板新建 .pptx 副本后编辑".to_owned())
        } else {
            readOnlyReason
        };

        Ok(Self {
            sourcePath: path.to_path_buf(),
            formatTag: fmt,
            isTemplate,
            isLegacyReadOnly: false,
            readOnly: effectiveReadOnly,
            readOnlyReason: effectiveReason,
            docProps,
            docPropsPatch: None,
            partCount,
            revisionCounter: 1,
            state: PptBackendState::Native {
                shell: Box::new(shell),
                presentationDirty: false,
                removedParts: HashSet::new(),
                pendingMedia: BTreeMap::new(),
                pendingRawParts: BTreeMap::new(),
            },
            tileCache,
            fontProvider,
            shaper,
            rasterizer,
        })
    }

    pub fn rebindSource(&mut self, newPath: &Path) -> Result<(), DocError> {
        self.sourcePath = newPath.to_path_buf();
        Ok(())
    }

    pub fn formatTag(&self) -> &str {
        &self.formatTag
    }

    pub fn canEditInPlace(&self) -> bool {
        !self.readOnly && !self.isLegacyReadOnly
    }

    pub fn readOnlyReason(&self) -> Option<String> {
        self.readOnlyReason.clone()
    }

    pub fn canExportFormats(&self) -> Vec<String> {
        #[allow(unused_mut)]
        let mut out = vec!["pptx".to_owned()];
        #[cfg(feature = "pdf")]
        out.push("pdf".to_owned());
        out
    }

    pub fn slideCount(&self) -> u32 {
        match &self.state {
            PptBackendState::Native { shell, .. } => shell.slideSlots.len() as u32,
            PptBackendState::LegacyReadOnly { slides, .. } => slides.len() as u32,
        }
    }

    pub fn partCount(&self) -> usize {
        self.partCount
    }

    pub fn docProps(&self) -> DocProps {
        self.docProps.clone()
    }

    pub fn presentationIr(&self) -> PresentationIr {
        match &self.state {
            PptBackendState::Native { shell, .. } => PresentationIr {
                slideWidthEmu: shell.slideWidthEmu,
                slideHeightEmu: shell.slideHeightEmu,
                themePalette: shell.cascade.primaryThemePalette(),
                layouts: shell.layouts.clone(),
                slides: shell.slideSummaries.clone(),
                isTemplate: self.isTemplate,
                isLegacyReadOnly: false,
                format: self.formatTag.clone(),
            },
            PptBackendState::LegacyReadOnly {
                legacy, summaries, ..
            } => PresentationIr {
                slideWidthEmu: defaultSlideWidthEmu,
                slideHeightEmu: defaultSlideHeightEmu,
                themePalette: legacy.themePalette(),
                layouts: Vec::new(),
                slides: summaries.clone(),
                isTemplate: false,
                isLegacyReadOnly: true,
                format: self.formatTag.clone(),
            },
        }
    }

    /// 结构化探测摘要（供 `docInspect` 与前端大纲初始化使用）。
    pub fn inspect(&mut self) -> Result<Value, DocError> {
        let total = self.slideCount() as usize;
        // 为保证 inspect 的标题和保留对象数准确，懒加载前 12 页
        let probeCount = total.min(12);
        for i in 0..probeCount {
            let _ = self.ensureSlideByIndexLoaded(i);
        }

        let ir = self.presentationIr();
        let mut slideDetails = Vec::with_capacity(ir.slides.len());
        let mut totalPreserved = 0usize;
        let mut anyAnimations = false;

        for (idx, sum) in ir.slides.iter().enumerate() {
            if sum.hasPreservedAnimations {
                anyAnimations = true;
            }
            totalPreserved += sum.preservedObjectCount;

            let elemCount = self.slideElementCount(sum.slideId);
            slideDetails.push(json!({
                "index": idx + 1,
                "slideId": sum.slideId,
                "title": sum.titlePreview,
                "layoutName": sum.layoutName,
                "hasNotes": sum.hasNotes,
                "elementCount": elemCount,
                "hasPreservedAnimations": sum.hasPreservedAnimations,
                "preservedObjectCount": sum.preservedObjectCount,
            }));
        }

        Ok(json!({
            "kind": "ppt",
            "format": ir.format,
            "slideCount": ir.slides.len(),
            "slideWidthEmu": ir.slideWidthEmu,
            "slideHeightEmu": ir.slideHeightEmu,
            "aspectRatio": format!("{:.2}", ir.slideWidthEmu as f64 / ir.slideHeightEmu.max(1) as f64),
            "themeName": ir.themePalette.name,
            "isTemplate": ir.isTemplate,
            "isLegacyReadOnly": ir.isLegacyReadOnly,
            "hasPreservedAnimations": anyAnimations,
            "preservedObjectCount": totalPreserved,
            "layouts": ir.layouts,
            "slides": slideDetails,
            "docProps": self.docProps,
        }))
    }

    fn slideElementCount(&self, slideId: u32) -> Option<usize> {
        match &self.state {
            PptBackendState::Native { shell, .. } => {
                shell.loadedSlides.get(&slideId).map(|s| s.ir.elements.len())
            }
            PptBackendState::LegacyReadOnly { slides, .. } => slides
                .iter()
                .find(|s| s.slideId == slideId)
                .map(|s| s.elements.len()),
        }
    }

    /// 懒加载指定 0-based 索引的幻灯片并返回其只读引用。
    fn ensureSlideByIndexLoaded(&mut self, index: usize) -> Result<u32, DocError> {
        match &mut self.state {
            PptBackendState::LegacyReadOnly { slides, .. } => slides
                .get(index)
                .map(|s| s.slideId)
                .ok_or_else(|| DocError::new(404, "NOT_FOUND", "幻灯片页码越界")),
            PptBackendState::Native { shell, .. } => {
                let slot = shell
                    .slideSlots
                    .get(index)
                    .cloned()
                    .ok_or_else(|| DocError::new(404, "NOT_FOUND", "幻灯片页码越界"))?;
                if !shell.loadedSlides.contains_key(&slot.slideId) {
                    let file = File::open(&self.sourcePath)
                        .map_err(|_| DocError::new(404, "NOT_FOUND", "无法读取源 PPT 文件"))?;
                    let mut zip = ZipPackage::open(file)?;
                    let loaded = loadSlideFromZip(&mut zip, &slot, index, &shell.cascade)?;
                    let summary = buildSlideSummary(&loaded.ir);
                    if let Some(s) = shell.slideSummaries.get_mut(index) {
                        *s = summary;
                    }
                    shell.loadedSlides.insert(slot.slideId, loaded);
                }
                Ok(slot.slideId)
            }
        }
    }

    fn ensureSlideByIdLoaded(&mut self, slideId: u32) -> Result<usize, DocError> {
        let idx = match &self.state {
            PptBackendState::LegacyReadOnly { slides, .. } => slides
                .iter()
                .position(|s| s.slideId == slideId)
                .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标幻灯片不存在"))?,
            PptBackendState::Native { shell, .. } => shell
                .slideSlots
                .iter()
                .position(|s| s.slideId == slideId)
                .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标幻灯片不存在"))?,
        };
        let _ = self.ensureSlideByIndexLoaded(idx)?;
        Ok(idx)
    }

    pub fn getSlideIr(&mut self, index: usize) -> Result<SlideIr, DocError> {
        let sid = self.ensureSlideByIndexLoaded(index)?;
        match &self.state {
            PptBackendState::LegacyReadOnly { slides, .. } => slides
                .get(index)
                .cloned()
                .ok_or_else(|| DocError::new(404, "NOT_FOUND", "幻灯片不存在")),
            PptBackendState::Native { shell, .. } => shell
                .loadedSlides
                .get(&sid)
                .map(|l| {
                    let mut ir = l.ir.clone();
                    ir.index = index;
                    ir
                })
                .ok_or_else(|| DocError::new(404, "NOT_FOUND", "幻灯片未加载")),
        }
    }

    /// 读取内嵌媒体字节（拒绝 SVG/HTML/XML/脚本类资源，且受 32 MiB 有界读取约束）。
    pub fn readAsset(&self, assetId: &str) -> Result<(String, Vec<u8>), DocError> {
        const maxPptAssetBytes: usize = 32 * 1024 * 1024;
        let norm = normalizeOpcPartName(assetId)?;
        if norm.ends_with(".svg")
            || norm.ends_with(".svgz")
            || norm.ends_with(".html")
            || norm.ends_with(".htm")
            || norm.ends_with(".xhtml")
            || norm.ends_with(".xml")
            || norm.ends_with(".js")
            || norm.ends_with(".mjs")
            || norm.ends_with(".css")
            || norm.ends_with(".swf")
        {
            return Err(DocError::forbidden(
                "已禁止直接读取 SVG / HTML / XML / 脚本类内嵌资源",
            ));
        }

        let bytes = if let PptBackendState::Native { pendingMedia, .. } = &self.state
            && let Some((_, v)) = pendingMedia
                .iter()
                .find(|(k, _)| normalizeOpcPartName(k).is_ok_and(|nk| nk == norm))
        {
            if v.len() > maxPptAssetBytes {
                return Err(DocError::tooLarge("内嵌资源超过 32 MiB 读取上限"));
            }
            v.clone()
        } else {
            let file = File::open(&self.sourcePath)
                .map_err(|_| DocError::new(404, "NOT_FOUND", "无法读取源 PPT 文件"))?;
            let mut zip = ZipPackage::open(file)?;
            zip.readEntryBounded(&norm, maxPptAssetBytes)?
                .ok_or_else(|| DocError::new(404, "NOT_FOUND", "内嵌媒体资源不存在"))?
        };

        let probeLen = bytes.len().min(512);
        let head = String::from_utf8_lossy(&bytes[..probeLen])
            .trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
            .to_ascii_lowercase();
        if head.starts_with("<svg")
            || head.starts_with("<html")
            || head.starts_with("<!doctype")
            || head.starts_with("<?xml")
            || head.starts_with("<script")
        {
            return Err(DocError::forbidden(
                "检测到受限标记语言资源（SVG / HTML / XML），已拒绝返回",
            ));
        }

        let ct = if let Ok((_, safeCt)) = detectSafeImageMagic(&bytes) {
            safeCt.to_owned()
        } else {
            guessMediaContentType(&norm)
        };
        Ok((ct, bytes))
    }

    /// 渲染单页 Tile 或缩略图（带 128 MiB LRU Tile 缓存）。
    #[allow(clippy::too_many_arguments)]
    pub fn renderTile(
        &mut self,
        page: u32,
        zoom: f32,
        dpr: u8,
        tileX: u32,
        tileY: u32,
        preview: bool,
        requestedFormat: Option<&str>,
    ) -> Result<(u32, u32, String, String, Vec<u8>), DocError> {
        let idx = (page.saturating_sub(1)) as usize;
        let slide = self.getSlideIr(idx)?;
        let (wEmu, hEmu) = self.slideDimensionsEmu();

        let revTag = format!("ppt-v{}-s{}", self.revisionCounter, slide.slideId);
        let reqFmt = requestedFormat
            .and_then(crate::render::TileFormat::parse)
            .unwrap_or(crate::render::TileFormat::Png);
        let cacheKey = crate::render::TileKey {
            page: slide.slideId,
            zoomMilli: (zoom * 1000.0).round().max(1.0) as u32,
            dpr,
            tileX,
            tileY,
            preview,
            format: reqFmt,
            revision: revTag.clone(),
        };

        if let Some(hit) = self.tileCache.get(&cacheKey) {
            return Ok((hit.width, hit.height, hit.contentType, hit.revision, hit.bytes));
        }

        let sourcePath = self.sourcePath.clone();
        let pendingMediaSnap = match &self.state {
            PptBackendState::Native { pendingMedia, .. } => pendingMedia.clone(),
            PptBackendState::LegacyReadOnly { .. } => BTreeMap::new(),
        };
        let mut zipOpt: Option<ZipPackage<File>> = None;
        let mut loadAsset = |assetId: &str| -> Option<Vec<u8>> {
            let norm = normalizeOpcPartName(assetId).ok()?;
            for (k, v) in &pendingMediaSnap {
                if normalizeOpcPartName(k).ok().as_deref() == Some(norm.as_str()) {
                    return Some(v.clone());
                }
            }
            if zipOpt.is_none() {
                zipOpt = File::open(&sourcePath).ok().and_then(|f| ZipPackage::open(f).ok());
            }
            zipOpt.as_mut()?.readEntry(assetId).ok().flatten()
        };

        let (w, h, ct, bytes) = renderSlideTileEncoded(
            &slide,
            wEmu,
            hEmu,
            zoom,
            dpr,
            tileX,
            tileY,
            preview,
            requestedFormat,
            &mut loadAsset,
            &self.fontProvider,
            &self.shaper,
            &self.rasterizer,
        )?;

        let fmt = match ct.as_str() {
            "image/png" => crate::render::TileFormat::Png,
            "image/jpeg" => crate::render::TileFormat::Jpeg,
            _ => crate::render::TileFormat::Rgba,
        };
        self.tileCache.insert(
            cacheKey,
            crate::render::RenderedTile {
                width: w,
                height: h,
                format: fmt,
                contentType: ct.clone(),
                revision: revTag.clone(),
                bytes: bytes.clone(),
            },
        );

        Ok((w, h, ct, revTag, bytes))
    }

    /// 渲染指定页（1-based）为完整 PNG（供 `docRender` 与缩略图使用）。
    pub fn renderPagePng(
        &mut self,
        page: u32,
        dpi: f32,
        maxEdgePx: u32,
    ) -> Result<(u32, u32, Vec<u8>), DocError> {
        let idx = (page.saturating_sub(1)) as usize;
        let slide = self.getSlideIr(idx)?;
        let (wEmu, hEmu) = self.slideDimensionsEmu();

        let sourcePath = self.sourcePath.clone();
        let pendingMediaSnap = match &self.state {
            PptBackendState::Native { pendingMedia, .. } => pendingMedia.clone(),
            PptBackendState::LegacyReadOnly { .. } => BTreeMap::new(),
        };
        let mut zipOpt: Option<ZipPackage<File>> = None;
        let mut loadAsset = |assetId: &str| -> Option<Vec<u8>> {
            let norm = normalizeOpcPartName(assetId).ok()?;
            for (k, v) in &pendingMediaSnap {
                if normalizeOpcPartName(k).ok().as_deref() == Some(norm.as_str()) {
                    return Some(v.clone());
                }
            }
            if zipOpt.is_none() {
                zipOpt = File::open(&sourcePath).ok().and_then(|f| ZipPackage::open(f).ok());
            }
            zipOpt.as_mut()?.readEntry(assetId).ok().flatten()
        };

        renderSlidePngBytes(
            &slide,
            wEmu,
            hEmu,
            dpi,
            maxEdgePx,
            &mut loadAsset,
            &self.fontProvider,
            &self.shaper,
            &self.rasterizer,
        )
    }

    /// 全文 / 正则检索所有幻灯片正文、表格与演讲者备注。
    pub fn search(
        &mut self,
        query: &str,
        useRegex: bool,
        caseSensitive: bool,
        maxHits: usize,
    ) -> Result<Vec<PptSearchHit>, DocError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let cap = maxHits.clamp(1, 500);
        let pattern = if useRegex {
            trimmed.to_owned()
        } else {
            regex::escape(trimmed)
        };
        let re = RegexBuilder::new(&pattern)
            .case_insensitive(!caseSensitive)
            .size_limit(2 * 1024 * 1024)
            .build()
            .map_err(|_| DocError::bad("搜索表达式无效"))?;

        let total = self.slideCount() as usize;
        let mut hits = Vec::new();

        for idx in 0..total {
            if hits.len() >= cap {
                break;
            }
            let slide = self.getSlideIr(idx)?;
            for el in &slide.elements {
                if hits.len() >= cap {
                    break;
                }
                collectElementSearchHits(el, slide.slideId, idx, &re, cap, &mut hits);
            }
            if hits.len() < cap && !slide.notesText.is_empty() {
                for m in re.find_iter(&slide.notesText) {
                    if hits.len() >= cap {
                        break;
                    }
                    hits.push(PptSearchHit {
                        slideId: slide.slideId,
                        slideIndex: idx,
                        source: "notes".to_owned(),
                        key: None,
                        snippet: makeSnippet(&slide.notesText, m.start(), m.end()),
                        matchText: m.as_str().to_owned(),
                    });
                }
            }
        }

        Ok(hits)
    }

    /// 局部写回保存至流式输出（仅压缩脏部件，未改幻灯片与媒体原样 `raw_copy_file`，不整包驻留内存）。
    pub fn serializeToWriter<W: Write>(&mut self, writer: W) -> Result<W, DocError> {
        self.serializeToWriterForTarget(None, writer)
    }

    /// 按目标格式流式写回：支持 `.ppt`/`.odp` 另存升级为 `.pptx`，以及 `.pptm`/`.ppsm`/`.potx`/`.ppsx` 转 `.pptx` 时剥离 VBA 宏并修正主文档 ContentType。
    pub fn serializeToWriterForTarget<W: Write>(
        &mut self,
        targetFormat: Option<&str>,
        mut writer: W,
    ) -> Result<W, DocError> {
        let normTarget = targetFormat
            .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let targetIsPptx = normTarget.as_deref() == Some("pptx");

        match &self.state {
            PptBackendState::LegacyReadOnly { legacy, .. } => {
                if targetIsPptx {
                    let (bytes, _) = upgradeLegacyPresentationToPptx(legacy, None)?;
                    writer
                        .write_all(&bytes)
                        .map_err(|_| DocError::bad("流式输出升级后的 .pptx 失败"))?;
                    Ok(writer)
                } else {
                    Err(DocError::new(
                        409,
                        "LOSSY_ROUNDTRIP_BLOCKED",
                        "旧版只读格式不支持原位覆写，请使用另存为或导出功能生成 .pptx 副本",
                    ))
                }
            }
            PptBackendState::Native {
                shell,
                presentationDirty,
                removedParts,
                pendingMedia,
                pendingRawParts,
            } => {
                let stripToStandardPptx = targetIsPptx
                    && matches!(
                        self.formatTag.as_str(),
                        "pptm" | "ppsm" | "potx" | "ppsx"
                    );
                let file = File::open(&self.sourcePath)
                    .map_err(|_| DocError::new(404, "NOT_FOUND", "无法读取源 PPT 文件以保存"))?;
                let mut zip = ZipPackage::open(file)?;
                let plan = buildPptPatchPlan(
                    &mut zip,
                    shell,
                    *presentationDirty,
                    removedParts,
                    pendingMedia,
                    pendingRawParts,
                    Some(&self.docProps),
                    self.docPropsPatch.as_ref(),
                    stripToStandardPptx,
                )?;
                zip.writePatchedToStream(&plan, writer)
            }
        }
    }

    /// 导出为 `.pptx`（含旧版升级、`.potx` 按模板新建与 `.pptm`/`.ppsm` 剥离宏）或 `.pdf`（经 `krilla`）。
    pub fn export(&mut self, targetFormat: &str) -> Result<(String, Vec<u8>), DocError> {
        let fmt = targetFormat.trim().trim_start_matches('.').to_ascii_lowercase();
        match fmt.as_str() {
            "pptx" => {
                let mut buf = std::io::Cursor::new(Vec::new());
                self.serializeToWriterForTarget(Some("pptx"), &mut buf)?;
                Ok((
                    "application/vnd.openxmlformats-officedocument.presentationml.presentation"
                        .to_owned(),
                    buf.into_inner(),
                ))
            }
            #[cfg(feature = "pdf")]
            "pdf" => {
                let total = self.slideCount() as usize;
                let mut allSlides = Vec::with_capacity(total);
                for idx in 0..total {
                    allSlides.push(self.getSlideIr(idx)?);
                }
                let (wEmu, hEmu) = self.slideDimensionsEmu();
                let sourcePath = self.sourcePath.clone();
                let pendingMediaSnap = match &self.state {
                    PptBackendState::Native { pendingMedia, .. } => pendingMedia.clone(),
                    PptBackendState::LegacyReadOnly { .. } => BTreeMap::new(),
                };
                let mut zipOpt: Option<ZipPackage<File>> = None;
                let mut loadAsset = |assetId: &str| -> Option<Vec<u8>> {
                    let norm = normalizeOpcPartName(assetId).ok()?;
                    for (k, v) in &pendingMediaSnap {
                        if normalizeOpcPartName(k).ok().as_deref() == Some(norm.as_str()) {
                            return Some(v.clone());
                        }
                    }
                    if zipOpt.is_none() {
                        zipOpt = File::open(&sourcePath)
                            .ok()
                            .and_then(|f| ZipPackage::open(f).ok());
                    }
                    zipOpt.as_mut()?.readEntry(assetId).ok().flatten()
                };
                let bytes = pptxRender::exportSlidesToPdfBytes(
                    &allSlides,
                    wEmu,
                    hEmu,
                    self.docProps.title.as_deref(),
                    self.docProps.creator.as_deref(),
                    self.docProps.subject.as_deref(),
                    &mut loadAsset,
                    &self.fontProvider,
                    &self.shaper,
                    &self.rasterizer,
                )?;
                Ok(("application/pdf".to_owned(), bytes))
            }
            _ => Err(DocError::bad(format!("演示文稿不支持导出为 {fmt} 格式"))),
        }
    }

    fn slideDimensionsEmu(&self) -> (i64, i64) {
        match &self.state {
            PptBackendState::Native { shell, .. } => (shell.slideWidthEmu, shell.slideHeightEmu),
            PptBackendState::LegacyReadOnly { .. } => {
                (defaultSlideWidthEmu, defaultSlideHeightEmu)
            }
        }
    }

    /// 应用单条 `ppt.*` 编辑操作（详见 `docs/codaDocsPptDesign.md` §3）。
    pub fn applyPptOp(&mut self, val: &Value) -> Result<Vec<String>, DocError> {
        if self.readOnly || self.isLegacyReadOnly {
            return Err(DocError::forbidden(
                self.readOnlyReason
                    .clone()
                    .unwrap_or_else(|| "当前演示文稿为只读状态，不能编辑".to_owned()),
            ));
        }

        let opName = val
            .get("op")
            .and_then(Value::as_str)
            .ok_or_else(|| DocError::bad("缺少 op 字段"))?;

        let affected = match opName {
            "ppt.updateText" => self.opUpdateText(val)?,
            "ppt.transform" => self.opTransform(val)?,
            "ppt.updateStyle" => self.opUpdateStyle(val)?,
            "ppt.updateTableCell" => self.opUpdateTableCell(val)?,
            "ppt.addElement" => self.opAddElement(val)?,
            "ppt.deleteElement" => self.opDeleteElement(val)?,
            "ppt.replaceImage" => self.opReplaceImage(val)?,
            "ppt.updateNotes" => self.opUpdateNotes(val)?,
            "ppt.slideManage" => self.opSlideManage(val)?,
            other => return Err(DocError::bad(format!("不支持的 PPT 操作：{other}"))),
        };

        self.revisionCounter = self.revisionCounter.saturating_add(1);
        self.tileCache.clear();
        Ok(affected)
    }

    fn opUpdateText(&mut self, val: &Value) -> Result<Vec<String>, DocError> {
        let slideId = reqU32(val, "slideId")?;
        let key: ElementKey = parseField(val, "key")?;
        let textBody: TextBodyIr = parseField(val, "textBody")?;

        let slideIdx = self.ensureSlideByIdLoaded(slideId)?;
        let PptBackendState::Native { shell, .. } = &mut self.state else {
            return Err(DocError::forbidden("只读格式不支持编辑"));
        };
        let loaded = shell
            .loadedSlides
            .get_mut(&slideId)
            .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标幻灯片不存在"))?;
        let hasDup = loaded.ir.hasDuplicateShapeIds;
        let el = findElementMut(&mut loaded.ir.elements, key, hasDup)
            .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标文本元素不存在"))?;

        match el {
            SlideElement::Shape {
                key: realKey,
                textBody: tbSlot,
                ..
            } => {
                *tbSlot = Some(Box::new(textBody));
                loaded.dirtyElementKeys.insert(*realKey);
            }
            _ => return Err(DocError::bad("目标元素不是支持文本编辑的形状/文本框")),
        }

        refreshSummary(shell, slideId, slideIdx);
        Ok(vec![format!("slide:{slideId}")])
    }

    fn opTransform(&mut self, val: &Value) -> Result<Vec<String>, DocError> {
        let slideId = reqU32(val, "slideId")?;
        let key: ElementKey = parseField(val, "key")?;
        let transform: TransformEmu = parseField(val, "transform")?;
        if transform.cx <= 0 || transform.cy <= 0 {
            return Err(DocError::bad("元素宽高必须大于 0"));
        }

        let _ = self.ensureSlideByIdLoaded(slideId)?;
        let PptBackendState::Native { shell, .. } = &mut self.state else {
            return Err(DocError::forbidden("只读格式不支持编辑"));
        };
        let loaded = shell
            .loadedSlides
            .get_mut(&slideId)
            .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标幻灯片不存在"))?;
        let hasDup = loaded.ir.hasDuplicateShapeIds;
        let el = findElementMut(&mut loaded.ir.elements, key, hasDup)
            .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标元素不存在"))?;

        let realKey = el.key();
        match el {
            SlideElement::Shape {
                transform: t,
                geometry,
                ..
            } => {
                *t = transform;
                // 宽高变化时同步重算预设几何 SVG 路径
                let recomputed = buildShapeGeometry(
                    &geometry.preset,
                    geometry.adjustValues.clone(),
                    geometry.customGeomXml.clone(),
                    transform.cx,
                    transform.cy,
                );
                **geometry = recomputed;
            }
            SlideElement::Image { transform: t, .. }
            | SlideElement::Table { transform: t, .. }
            | SlideElement::Group { transform: t, .. } => {
                *t = transform;
            }
            SlideElement::SmartArt { .. } | SlideElement::PreservedObject { .. } => {
                return Err(DocError::bad("原生复杂对象不支持直接改写位置尺寸"));
            }
        }
        loaded.dirtyElementKeys.insert(realKey);
        Ok(vec![format!("slide:{slideId}")])
    }

    fn opUpdateStyle(&mut self, val: &Value) -> Result<Vec<String>, DocError> {
        let slideId = reqU32(val, "slideId")?;
        let key: ElementKey = parseField(val, "key")?;
        let hasFill = val.get("fill").is_some();
        let newFill: Option<FillStyle> = if hasFill {
            serde_json::from_value(val.get("fill").cloned().unwrap_or(Value::Null))
                .map_err(|_| DocError::bad("fill 参数无效"))?
        } else {
            None
        };
        let hasStroke = val.get("stroke").is_some();
        let newStroke: Option<StrokeStyle> = if hasStroke {
            serde_json::from_value(val.get("stroke").cloned().unwrap_or(Value::Null))
                .map_err(|_| DocError::bad("stroke 参数无效"))?
        } else {
            None
        };
        let newAdjust: Option<BTreeMap<String, i64>> = val
            .get("adjust")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| DocError::bad("adjust 参数无效"))?;
        let newPreset = val
            .get("preset")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let hasCropRect = val.get("cropRect").is_some();
        let newCropRect: Option<crate::ppt::ir::CropRect> = if hasCropRect {
            serde_json::from_value(val.get("cropRect").cloned().unwrap_or(Value::Null))
                .map_err(|_| DocError::bad("cropRect 参数无效"))?
        } else {
            None
        };

        let _ = self.ensureSlideByIdLoaded(slideId)?;
        let PptBackendState::Native { shell, .. } = &mut self.state else {
            return Err(DocError::forbidden("只读格式不支持编辑"));
        };
        let loaded = shell
            .loadedSlides
            .get_mut(&slideId)
            .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标幻灯片不存在"))?;
        let hasDup = loaded.ir.hasDuplicateShapeIds;
        let el = findElementMut(&mut loaded.ir.elements, key, hasDup)
            .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标形状不存在"))?;

        match el {
            SlideElement::Shape {
                key: realKey,
                transform,
                geometry,
                fill,
                stroke,
                ..
            } => {
                if hasFill {
                    *fill = newFill;
                }
                if hasStroke {
                    *stroke = newStroke;
                }
                if newAdjust.is_some() || newPreset.is_some() {
                    let preset = newPreset.unwrap_or_else(|| geometry.preset.clone());
                    let adj = newAdjust.unwrap_or_else(|| geometry.adjustValues.clone());
                    **geometry = buildShapeGeometry(
                        &preset,
                        adj,
                        if preset == "custom" {
                            geometry.customGeomXml.clone()
                        } else {
                            None
                        },
                        transform.cx,
                        transform.cy,
                    );
                }
                loaded.dirtyElementKeys.insert(*realKey);
            }
            SlideElement::Image {
                key: realKey,
                cropRect,
                ..
            } if hasCropRect => {
                *cropRect = newCropRect;
                loaded.dirtyElementKeys.insert(*realKey);
            }
            _ => return Err(DocError::bad("只有形状支持样式与预设调整值更新，或图片支持裁剪更新")),
        }

        Ok(vec![format!("slide:{slideId}")])
    }

    fn opUpdateTableCell(&mut self, val: &Value) -> Result<Vec<String>, DocError> {
        let slideId = reqU32(val, "slideId")?;
        let key: ElementKey = parseField(val, "key")?;
        let rowIdx = reqU32(val, "row")? as usize;
        let colIdx = reqU32(val, "col")? as usize;
        let textBody: Option<TextBodyIr> = val
            .get("textBody")
            .cloned()
            .filter(|v| !v.is_null())
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| DocError::bad("textBody 参数无效"))?;
        let hasFill = val.get("fill").is_some();
        let newFill: Option<FillStyle> = if hasFill {
            serde_json::from_value(val.get("fill").cloned().unwrap_or(Value::Null))
                .map_err(|_| DocError::bad("fill 参数无效"))?
        } else {
            None
        };

        let _ = self.ensureSlideByIdLoaded(slideId)?;
        let PptBackendState::Native { shell, .. } = &mut self.state else {
            return Err(DocError::forbidden("只读格式不支持编辑"));
        };
        let loaded = shell
            .loadedSlides
            .get_mut(&slideId)
            .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标幻灯片不存在"))?;
        let hasDup = loaded.ir.hasDuplicateShapeIds;
        let el = findElementMut(&mut loaded.ir.elements, key, hasDup)
            .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标表格不存在"))?;

        match el {
            SlideElement::Table {
                key: realKey, rows, ..
            } => {
                let cell = rows
                    .get_mut(rowIdx)
                    .and_then(|r| r.cells.get_mut(colIdx))
                    .ok_or_else(|| DocError::bad("表格行列坐标越界"))?;
                if let Some(tb) = textBody {
                    cell.textBody = tb;
                }
                if hasFill {
                    cell.fill = newFill;
                }
                loaded.dirtyElementKeys.insert(*realKey);
            }
            _ => return Err(DocError::bad("目标元素不是表格")),
        }

        Ok(vec![format!("slide:{slideId}")])
    }

    fn opAddElement(&mut self, val: &Value) -> Result<Vec<String>, DocError> {
        let slideId = reqU32(val, "slideId")?;
        let spec: AddSlideElementSpec = parseField(val, "element")?;

        let slideIdx = self.ensureSlideByIdLoaded(slideId)?;
        let sourcePath = self.sourcePath.clone();
        let PptBackendState::Native {
            shell,
            pendingMedia,
            ..
        } = &mut self.state
        else {
            return Err(DocError::forbidden("只读格式不支持编辑"));
        };
        let slotPart = shell
            .slideSlots
            .get(slideIdx)
            .map(|s| s.partPath.clone())
            .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标幻灯片不存在"))?;

        let file = File::open(&sourcePath)
            .map_err(|_| DocError::new(404, "NOT_FOUND", "无法打开源 PPT 文件"))?;
        let zip = ZipPackage::open(file)?;

        let loaded = shell
            .loadedSlides
            .get_mut(&slideId)
            .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标幻灯片不存在"))?;

        // 取全部存活元素（递归含 Group/SmartArt 子树）、原 span 记录与已删除键的最大 ID/order + 1，防止删后再加碰撞导致保存静默丢弃
        let mut maxShapeId = 1u32;
        for el in &loaded.ir.elements {
            maxShapeId = maxShapeId.max(maxShapeIdInElement(el));
        }
        for sp in &loaded.elementSpans {
            maxShapeId = maxShapeId.max(sp.key.shapeId);
        }
        for dk in &loaded.deletedElementKeys {
            maxShapeId = maxShapeId.max(dk.shapeId);
        }
        let nextShapeId = maxShapeId.saturating_add(1).max(2);

        let mut maxOrder: Option<u32> = None;
        for el in &loaded.ir.elements {
            let o = el.key().order;
            maxOrder = Some(maxOrder.map_or(o, |m| m.max(o)));
        }
        for sp in &loaded.elementSpans {
            let o = sp.key.order;
            maxOrder = Some(maxOrder.map_or(o, |m| m.max(o)));
        }
        for dk in &loaded.deletedElementKeys {
            let o = dk.order;
            maxOrder = Some(maxOrder.map_or(o, |m| m.max(o)));
        }
        let nextOrder = maxOrder.map(|m| m.saturating_add(1)).unwrap_or(0);

        let (el, relsChanged) = buildElementFromAddSpec(
            spec,
            nextShapeId,
            nextOrder,
            &slotPart,
            &mut loaded.rels,
            &zip,
            pendingMedia,
        )?;
        if relsChanged {
            loaded.relsDirty = true;
        }
        loaded.addedElements.push(el.clone());
        loaded.ir.elements.push(el);
        refreshSummary(shell, slideId, slideIdx);
        Ok(vec![format!("slide:{slideId}")])
    }

    fn opDeleteElement(&mut self, val: &Value) -> Result<Vec<String>, DocError> {
        let slideId = reqU32(val, "slideId")?;
        let key: ElementKey = parseField(val, "key")?;
        let confirmPreserved = val
            .get("confirmPreserved")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let slideIdx = self.ensureSlideByIdLoaded(slideId)?;
        let PptBackendState::Native { shell, .. } = &mut self.state else {
            return Err(DocError::forbidden("只读格式不支持编辑"));
        };
        let loaded = shell
            .loadedSlides
            .get_mut(&slideId)
            .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标幻灯片不存在"))?;
        let hasDup = loaded.ir.hasDuplicateShapeIds;

        let pos = findElementPos(&loaded.ir.elements, key, hasDup)
            .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标元素不存在"))?;
        let target = &loaded.ir.elements[pos];
        if target.isProtectedNative() && !confirmPreserved {
            return Err(DocError::new(
                409,
                "LOSSY_ROUNDTRIP_BLOCKED",
                "该元素为 SmartArt 或原生复杂对象（图表/OLE/3D），删除后不可恢复，需显式确认（confirmPreserved: true）",
            ));
        }
        let realKey = target.key();
        loaded.ir.elements.remove(pos);
        loaded.deletedElementKeys.insert(realKey);
        loaded.dirtyElementKeys.remove(&realKey);
        loaded.addedElements.retain(|e| e.key() != realKey);

        refreshSummary(shell, slideId, slideIdx);
        Ok(vec![format!("slide:{slideId}")])
    }

    fn opReplaceImage(&mut self, val: &Value) -> Result<Vec<String>, DocError> {
        let slideId = reqU32(val, "slideId")?;
        let key: ElementKey = parseField(val, "key")?;
        let b64 = val
            .get("assetBytesBase64")
            .or_else(|| val.get("assetBytes"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DocError::bad("替换图片缺少有效图片字节（assetBytesBase64）"))?;

        let bytes = base64Std
            .decode(b64)
            .map_err(|_| DocError::bad("替换图片 Base64 编码无效"))?;
        let (ext, _) = detectSafeImageMagic(&bytes)?;

        let slideIdx = self.ensureSlideByIdLoaded(slideId)?;
        let sourcePath = self.sourcePath.clone();
        let PptBackendState::Native {
            shell,
            pendingMedia,
            ..
        } = &mut self.state
        else {
            return Err(DocError::forbidden("只读格式不支持编辑"));
        };
        let slotPart = shell
            .slideSlots
            .get(slideIdx)
            .map(|s| s.partPath.clone())
            .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标幻灯片不存在"))?;

        let file = File::open(&sourcePath)
            .map_err(|_| DocError::new(404, "NOT_FOUND", "无法打开源 PPT 文件"))?;
        let zip = ZipPackage::open(file)?;

        let loaded = shell
            .loadedSlides
            .get_mut(&slideId)
            .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标幻灯片不存在"))?;
        let hasDup = loaded.ir.hasDuplicateShapeIds;
        let el = findElementMut(&mut loaded.ir.elements, key, hasDup)
            .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标图片元素不存在"))?;

        let mediaPart = allocatePartName(&zip, pendingMedia, "ppt/media/image", &format!(".{ext}"));
        match el {
            SlideElement::Image {
                key: realKey,
                assetId,
                ..
            } => {
                pendingMedia.insert(mediaPart.clone(), bytes);
                let relTarget = relativeMediaTarget(&slotPart, &mediaPart);
                let _ = addInternalRelAlways(&mut loaded.rels, imageRelType, &relTarget);
                *assetId = mediaPart;
                loaded.relsDirty = true;
                loaded.dirtyElementKeys.insert(*realKey);
            }
            _ => return Err(DocError::bad("目标元素不是图片")),
        }

        Ok(vec![format!("slide:{slideId}")])
    }

    fn opUpdateNotes(&mut self, val: &Value) -> Result<Vec<String>, DocError> {
        let slideId = reqU32(val, "slideId")?;
        let notesText = val
            .get("notesText")
            .and_then(Value::as_str)
            .ok_or_else(|| DocError::bad("缺少 notesText 字符串"))?
            .to_owned();

        let slideIdx = self.ensureSlideByIdLoaded(slideId)?;
        let PptBackendState::Native { shell, .. } = &mut self.state else {
            return Err(DocError::forbidden("只读格式不支持编辑"));
        };
        let loaded = shell
            .loadedSlides
            .get_mut(&slideId)
            .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标幻灯片不存在"))?;
        loaded.ir.notesText = notesText;
        loaded.notesDirty = true;
        refreshSummary(shell, slideId, slideIdx);
        Ok(vec![format!("slide:{slideId}"), "notes".to_owned()])
    }

    fn opSlideManage(&mut self, val: &Value) -> Result<Vec<String>, DocError> {
        let action = val
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| DocError::bad("缺少 slideManage action"))?;

        match action {
            "add" => {
                let targetIndex = val
                    .get("targetIndex")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize);
                let title = val.get("title").and_then(Value::as_str);
                let layoutParam = val.get("layout").and_then(Value::as_str);
                let sourcePath = self.sourcePath.clone();

                let PptBackendState::Native {
                    shell,
                    presentationDirty,
                    pendingRawParts,
                    ..
                } = &mut self.state
                else {
                    return Err(DocError::forbidden("只读格式不支持编辑"));
                };

                let file = File::open(&sourcePath)
                    .map_err(|_| DocError::new(404, "NOT_FOUND", "无法打开源 PPT 文件"))?;
                let zip = ZipPackage::open(file)?;

                let newSlideId = shell
                    .slideSlots
                    .iter()
                    .map(|s| s.slideId)
                    .max()
                    .unwrap_or(255)
                    .saturating_add(1)
                    .max(256);
                let newPart = allocatePartName(&zip, pendingRawParts, "ppt/slides/slide", ".xml");
                let layoutPart = layoutParam
                    .and_then(|lp| {
                        shell
                            .cascade
                            .layouts
                            .keys()
                            .find(|k| k.as_str() == lp || k.ends_with(lp))
                            .cloned()
                    })
                    .or_else(|| shell.cascade.layoutOrder.first().cloned())
                    .unwrap_or_else(|| "ppt/slideLayouts/slideLayout1.xml".to_owned());

                let newXml = buildMinimalNewSlideXml(title);
                let mut slideRels = Relationships::default();
                ensureSlideLayoutRel(&mut slideRels, &newPart, &layoutPart);
                let relTarget = relativeSlideTargetFromPres(&shell.presentationPart, &newPart);
                let relId = addInternalRelAlways(&mut shell.presentationRels, slideRelType, &relTarget);

                let insertIdx = targetIndex
                    .unwrap_or(shell.slideSlots.len())
                    .min(shell.slideSlots.len());
                let slot = SlideSlot {
                    slideId: newSlideId,
                    relId,
                    partPath: newPart.clone(),
                    layoutPart: Some(layoutPart.clone()),
                    notesPart: None,
                };

                // 直接解析新建 XML 为 LoadedSlide，后续立即支持编辑与渲染
                let mut zipForParse = ZipPackage::open(
                    File::open(&sourcePath)
                        .map_err(|_| DocError::new(404, "NOT_FOUND", "无法打开源 PPT 文件"))?,
                )?;
                let ctx = shell.cascade.resolveContext(Some(&layoutPart), None);
                let background = ctx.resolveBackground(None);
                let (elements, elementSpans, hasDup) = pptxReader::parseShapeTreeXml(
                    &newXml,
                    &newPart,
                    &slideRels,
                    &mut zipForParse,
                    &ctx,
                    false,
                )?;
                let spTreeEndOffset = newXml
                    .windows(11)
                    .position(|w| w == b"</p:spTree>")
                    .unwrap_or(newXml.len());
                let layoutName = shell
                    .cascade
                    .layouts
                    .get(&layoutPart)
                    .map(|l| if l.name.is_empty() { l.kind.clone() } else { l.name.clone() })
                    .unwrap_or_else(|| "空白版式".to_owned());
                let ir = SlideIr {
                    slideId: newSlideId,
                    index: insertIdx,
                    layoutName,
                    background,
                    elements,
                    notesText: String::new(),
                    hasPreservedAnimations: false,
                    hasDuplicateShapeIds: hasDup,
                };
                let summary = buildSlideSummary(&ir);
                let loaded = LoadedSlide {
                    ir,
                    rawXml: newXml.clone(),
                    rels: slideRels.clone(),
                    elementSpans,
                    spTreeEndOffset,
                    dirtyElementKeys: HashSet::new(),
                    deletedElementKeys: HashSet::new(),
                    addedElements: Vec::new(),
                    notesDirty: false,
                    relsDirty: true,
                    fullRebuildRequired: true,
                };

                pendingRawParts.insert(newPart.clone(), newXml);
                pendingRawParts.insert(relsPathForPart(&newPart), slideRels.toXmlBytes());
                shell.slideSlots.insert(insertIdx, slot);
                shell.slideSummaries.insert(insertIdx, summary);
                shell.loadedSlides.insert(newSlideId, loaded);
                reindexSlides(shell);
                *presentationDirty = true;
                self.docProps.slides = Some(shell.slideSlots.len() as u32);
                Ok(vec!["slides".to_owned(), format!("slide:{newSlideId}")])
            }
            "duplicate" => {
                let slideId = reqU32(val, "slideId")?;
                let srcIdx = self.ensureSlideByIdLoaded(slideId)?;
                let sourcePath = self.sourcePath.clone();

                let PptBackendState::Native {
                    shell,
                    presentationDirty,
                    pendingRawParts,
                    ..
                } = &mut self.state
                else {
                    return Err(DocError::forbidden("只读格式不支持编辑"));
                };

                let srcSlot = shell.slideSlots[srcIdx].clone();
                let srcLoaded = shell
                    .loadedSlides
                    .get(&slideId)
                    .cloned()
                    .ok_or_else(|| DocError::new(404, "NOT_FOUND", "源幻灯片不存在"))?;

                // 阻止浅拷贝不可跨页共享的专有部件（图表 / SmartArt / OLE / VML / 批注），避免写坏 OPC 包
                let hasExclusivePartRel = srcLoaded.rels.items.iter().any(|r| {
                    let t = r.relType.to_ascii_lowercase();
                    t.ends_with("/chart")
                        || t.ends_with("/chartex")
                        || t.contains("/diagram")
                        || t.ends_with("/oleobject")
                        || t.ends_with("/vmldrawing")
                        || t.ends_with("/comments")
                });
                if hasExclusivePartRel {
                    return Err(DocError::new(
                        409,
                        "LOSSY_ROUNDTRIP_BLOCKED",
                        "该幻灯片包含图表、SmartArt、OLE 或批注等不可跨页共享的专有部件，暂不支持直接复制页面",
                    ));
                }

                let file = File::open(&sourcePath)
                    .map_err(|_| DocError::new(404, "NOT_FOUND", "无法打开源 PPT 文件"))?;
                let zip = ZipPackage::open(file)?;

                let newSlideId = shell
                    .slideSlots
                    .iter()
                    .map(|s| s.slideId)
                    .max()
                    .unwrap_or(255)
                    .saturating_add(1)
                    .max(256);
                let newPart = allocatePartName(&zip, pendingRawParts, "ppt/slides/slide", ".xml");

                // 复制关系表时剔除旧的 notesSlide 关系（若源页有备注则另建独立 notesSlide）
                let mut clonedRels = srcLoaded.rels.clone();
                clonedRels
                    .items
                    .retain(|r| !r.relType.eq_ignore_ascii_case(pptxReader::notesSlideRelType));

                let mut clonedNotesPart = None;
                let hasNotes = !srcLoaded.ir.notesText.trim().is_empty();
                if hasNotes {
                    let np = allocatePartName(&zip, pendingRawParts, "ppt/notesSlides/notesSlide", ".xml");
                    let nFile = np.rsplit('/').next().unwrap_or("notesSlide1.xml");
                    let _ = addInternalRelAlways(
                        &mut clonedRels,
                        pptxReader::notesSlideRelType,
                        &format!("../notesSlides/{nFile}"),
                    );
                    let nXml = buildMinimalNewNotesWithSlideRef(&srcLoaded.ir.notesText);
                    let mut nRels = Relationships::default();
                    let sFile = newPart.rsplit('/').next().unwrap_or("slide1.xml");
                    let _ = addInternalRelAlways(&mut nRels, slideRelType, &format!("../slides/{sFile}"));
                    pendingRawParts.insert(np.clone(), nXml);
                    pendingRawParts.insert(relsPathForPart(&np), nRels.toXmlBytes());
                    clonedNotesPart = Some(np);
                }

                // 若源页存在未保存的脏改动，直接按单页局部写回物化 XML，并在副本上重算 elementSpans 与清空脏集合
                let hasSourceDirty = !srcLoaded.dirtyElementKeys.is_empty()
                    || !srcLoaded.deletedElementKeys.is_empty()
                    || !srcLoaded.addedElements.is_empty();
                let clonedXml = if hasSourceDirty {
                    pptxPatcher::patchSlideXmlBytes(&srcLoaded, &srcSlot.partPath)?
                } else {
                    srcLoaded.rawXml.clone()
                };

                let mut zipForReparse = ZipPackage::open(
                    File::open(&sourcePath)
                        .map_err(|_| DocError::new(404, "NOT_FOUND", "无法打开源 PPT 文件"))?,
                )?;
                let ctx = shell
                    .cascade
                    .resolveContext(srcSlot.layoutPart.as_deref(), None);
                let (reparsedElements, reparsedSpans, reparsedDup) = pptxReader::parseShapeTreeXml(
                    &clonedXml,
                    &newPart,
                    &clonedRels,
                    &mut zipForReparse,
                    &ctx,
                    false,
                )?;
                let reparsedSpTreeEnd = clonedXml
                    .windows(11)
                    .position(|w| w == b"</p:spTree>")
                    .unwrap_or(clonedXml.len());

                let relTarget = relativeSlideTargetFromPres(&shell.presentationPart, &newPart);
                let relId = addInternalRelAlways(&mut shell.presentationRels, slideRelType, &relTarget);
                let insertIdx = srcIdx + 1;

                let mut newLoaded = srcLoaded;
                newLoaded.ir.slideId = newSlideId;
                newLoaded.ir.index = insertIdx;
                newLoaded.ir.elements = reparsedElements;
                newLoaded.ir.hasDuplicateShapeIds = reparsedDup;
                newLoaded.rawXml = clonedXml.clone();
                newLoaded.rels = clonedRels.clone();
                newLoaded.elementSpans = reparsedSpans;
                newLoaded.spTreeEndOffset = reparsedSpTreeEnd;
                newLoaded.dirtyElementKeys.clear();
                newLoaded.deletedElementKeys.clear();
                newLoaded.addedElements.clear();
                newLoaded.notesDirty = false;
                newLoaded.relsDirty = true;
                newLoaded.fullRebuildRequired = true;

                let summary = buildSlideSummary(&newLoaded.ir);
                let newSlot = SlideSlot {
                    slideId: newSlideId,
                    relId,
                    partPath: newPart.clone(),
                    layoutPart: srcSlot.layoutPart.clone(),
                    notesPart: clonedNotesPart,
                };

                pendingRawParts.insert(newPart.clone(), clonedXml);
                pendingRawParts.insert(relsPathForPart(&newPart), clonedRels.toXmlBytes());
                shell.slideSlots.insert(insertIdx, newSlot);
                shell.slideSummaries.insert(insertIdx, summary);
                shell.loadedSlides.insert(newSlideId, newLoaded);
                reindexSlides(shell);
                *presentationDirty = true;
                self.docProps.slides = Some(shell.slideSlots.len() as u32);
                Ok(vec!["slides".to_owned(), format!("slide:{newSlideId}")])
            }
            "delete" => {
                let slideId = reqU32(val, "slideId")?;
                let confirmPreserved = val
                    .get("confirmPreserved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                // 先加载目标页以检测是否包含 SmartArt / 原生复杂对象 / 原生动画（CDT-D5 保护）
                let _ = self.ensureSlideByIdLoaded(slideId)?;
                let PptBackendState::Native {
                    shell,
                    presentationDirty,
                    removedParts,
                    pendingRawParts,
                    ..
                } = &mut self.state
                else {
                    return Err(DocError::forbidden("只读格式不支持编辑"));
                };
                if shell.slideSlots.len() <= 1 {
                    return Err(DocError::bad("演示文稿至少需要保留 1 张幻灯片"));
                }
                if !confirmPreserved
                    && let Some(loaded) = shell.loadedSlides.get(&slideId)
                    && (loaded.ir.hasPreservedAnimations
                        || loaded.ir.elements.iter().any(SlideElement::isProtectedNative))
                {
                    return Err(DocError::new(
                        409,
                        "LOSSY_ROUNDTRIP_BLOCKED",
                        "该幻灯片包含 SmartArt、原生复杂对象或动画/切换，整页删除不可恢复，需显式确认（confirmPreserved: true）",
                    ));
                }
                let pos = shell
                    .slideSlots
                    .iter()
                    .position(|s| s.slideId == slideId)
                    .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标幻灯片不存在"))?;
                let removed = shell.slideSlots.remove(pos);
                shell.slideSummaries.remove(pos);
                shell.loadedSlides.remove(&slideId);
                shell.presentationRels.removeById(&removed.relId);

                removedParts.insert(removed.partPath.clone());
                removedParts.insert(relsPathForPart(&removed.partPath));
                pendingRawParts.remove(&removed.partPath);
                pendingRawParts.remove(&relsPathForPart(&removed.partPath));
                if let Some(np) = removed.notesPart {
                    removedParts.insert(np.clone());
                    removedParts.insert(relsPathForPart(&np));
                }
                reindexSlides(shell);
                *presentationDirty = true;
                self.docProps.slides = Some(shell.slideSlots.len() as u32);
                Ok(vec!["slides".to_owned()])
            }
            "reorder" => {
                let slideId = reqU32(val, "slideId")?;
                let targetIndex = reqU32(val, "targetIndex")? as usize;
                let PptBackendState::Native {
                    shell,
                    presentationDirty,
                    ..
                } = &mut self.state
                else {
                    return Err(DocError::forbidden("只读格式不支持编辑"));
                };
                let fromIdx = shell
                    .slideSlots
                    .iter()
                    .position(|s| s.slideId == slideId)
                    .ok_or_else(|| DocError::new(404, "NOT_FOUND", "目标幻灯片不存在"))?;
                let toIdx = targetIndex.min(shell.slideSlots.len().saturating_sub(1));
                if fromIdx != toIdx {
                    let slot = shell.slideSlots.remove(fromIdx);
                    let sum = shell.slideSummaries.remove(fromIdx);
                    shell.slideSlots.insert(toIdx, slot);
                    shell.slideSummaries.insert(toIdx, sum);
                    reindexSlides(shell);
                    *presentationDirty = true;
                }
                Ok(vec!["slides".to_owned()])
            }
            other => Err(DocError::bad(format!("不支持的 slideManage 动作：{other}"))),
        }
    }
}

impl DocSession for PptSession {
    fn formatTag(&self) -> &str {
        &self.formatTag
    }

    fn readRange(&mut self, range: &Value) -> Result<Value, DocError> {
        let section = range
            .get("section")
            .and_then(Value::as_str)
            .unwrap_or("meta");
        match section {
            "docProps" => Ok(serde_json::to_value(&self.docProps).unwrap_or(Value::Null)),
            "meta" => Ok(serde_json::to_value(self.presentationIr()).unwrap_or(Value::Null)),
            "slide" => {
                let slide = if let Some(sidRaw) = range.get("slideId").and_then(Value::as_u64) {
                    let sid = u32::try_from(sidRaw)
                        .map_err(|_| DocError::bad("slideId 超出有效范围"))?;
                    let idx = self.ensureSlideByIdLoaded(sid)?;
                    self.getSlideIr(idx)?
                } else {
                    let page = range
                        .get("page")
                        .or_else(|| range.get("slideIndex"))
                        .and_then(Value::as_u64)
                        .unwrap_or(1)
                        .saturating_sub(1) as usize;
                    self.getSlideIr(page)?
                };
                Ok(serde_json::to_value(slide).unwrap_or(Value::Null))
            }
            "slides" => {
                let total = self.slideCount() as usize;
                let start = range
                    .get("startSlide")
                    .or_else(|| range.get("startPage"))
                    .and_then(Value::as_u64)
                    .unwrap_or(1)
                    .saturating_sub(1) as usize;
                let end = range
                    .get("endSlide")
                    .or_else(|| range.get("endPage"))
                    .and_then(Value::as_u64)
                    .map(|v| (v as usize).min(total))
                    .unwrap_or_else(|| start.saturating_add(10).min(total));
                let mut out = Vec::new();
                for i in start..end.min(total) {
                    out.push(self.getSlideIr(i)?);
                }
                Ok(json!({
                    "totalSlides": total,
                    "startSlide": start + 1,
                    "endSlide": end.min(total),
                    "slides": out,
                }))
            }
            "presets" => Ok(json!({
                "count": presetGeom::presetShapeCount(),
                "names": presetGeom::listPresetShapeNames(),
            })),
            other => Err(DocError::bad(format!("不支持的 PPT readRange section：{other}"))),
        }
    }

    fn applyOps(&mut self, ops: &[CommittedOp]) -> Result<Vec<String>, DocError> {
        let mut affected = Vec::new();
        for op in ops {
            match op {
                CommittedOp::SetDocProps(patch) => {
                    applyDocPropsPatchLocal(&mut self.docProps, patch);
                    self.docPropsPatch = Some(match self.docPropsPatch.take() {
                        Some(mut prev) => {
                            if patch.title.is_some() {
                                prev.title = patch.title.clone();
                            }
                            if patch.creator.is_some() {
                                prev.creator = patch.creator.clone();
                            }
                            if patch.subject.is_some() {
                                prev.subject = patch.subject.clone();
                            }
                            if patch.keywords.is_some() {
                                prev.keywords = patch.keywords.clone();
                            }
                            if patch.description.is_some() {
                                prev.description = patch.description.clone();
                            }
                            if patch.lastModifiedBy.is_some() {
                                prev.lastModifiedBy = patch.lastModifiedBy.clone();
                            }
                            prev
                        }
                        None => patch.clone(),
                    });
                    affected.push("docProps".to_owned());
                }
                CommittedOp::Custom(val) => {
                    let sub = self.applyPptOp(val)?;
                    affected.extend(sub);
                }
            }
        }
        Ok(affected)
    }
}

/// 从 Markdown 或结构化 JSON 新建 `.pptx`（供 `/api/docs/create`、`/api/docs/export` 与 `docCreate` 共用）。
pub fn buildPptxFromCreateInput(
    title: Option<&str>,
    markdown: &str,
    presentationJson: Option<&Value>,
    theme: Option<&str>,
) -> Result<(Vec<u8>, PptGenerationSummary), DocError> {
    if let Some(val) = presentationJson
        && !val.is_null()
    {
        let mut spec: CreatePresentationSpec = serde_json::from_value(val.clone())
            .map_err(|e| DocError::bad(format!("演示文稿结构化参数无效：{e}")))?;
        if spec.title.is_none() {
            spec.title = title.map(str::to_owned);
        }
        if spec.theme.is_none() {
            spec.theme = theme.map(str::to_owned);
        }
        return buildPptxFromSpec(&spec);
    }
    let spec = parseMarkdownToPresentationSpec(markdown, title, theme);
    buildPptxFromSpec(&spec)
}

fn applyDocPropsPatchLocal(props: &mut DocProps, patch: &DocPropsPatch) {
    let applyOpt = |slot: &mut Option<String>, val: &Option<String>| {
        if let Some(v) = val {
            if v.trim().is_empty() {
                *slot = None;
            } else {
                *slot = Some(v.clone());
            }
        }
    };
    applyOpt(&mut props.title, &patch.title);
    applyOpt(&mut props.creator, &patch.creator);
    applyOpt(&mut props.subject, &patch.subject);
    applyOpt(&mut props.keywords, &patch.keywords);
    applyOpt(&mut props.description, &patch.description);
    applyOpt(&mut props.lastModifiedBy, &patch.lastModifiedBy);
}

fn buildMinimalNewNotesWithSlideRef(notesText: &str) -> Vec<u8> {
    pptxPatcher::buildMinimalNotesXml(notesText)
}

fn reindexSlides(shell: &mut ParsedPresentationShell) {
    for (idx, slot) in shell.slideSlots.iter().enumerate() {
        if let Some(sum) = shell.slideSummaries.get_mut(idx) {
            sum.index = idx;
        }
        if let Some(loaded) = shell.loadedSlides.get_mut(&slot.slideId) {
            loaded.ir.index = idx;
        }
    }
}

fn refreshSummary(shell: &mut ParsedPresentationShell, slideId: u32, slideIdx: usize) {
    if let Some(loaded) = shell.loadedSlides.get(&slideId) {
        let sum = buildSlideSummary(&loaded.ir);
        if let Some(slotSum) = shell.slideSummaries.get_mut(slideIdx) {
            *slotSum = sum;
        }
    }
}

fn maxShapeIdInElement(el: &SlideElement) -> u32 {
    let mut m = el.key().shapeId;
    match el {
        SlideElement::Group { children, .. } => {
            for c in children {
                m = m.max(maxShapeIdInElement(c));
            }
        }
        SlideElement::SmartArt {
            drawing: Some(children),
            ..
        } => {
            for c in children {
                m = m.max(maxShapeIdInElement(c));
            }
        }
        _ => {}
    }
    m
}

fn findElementPos(
    elements: &[SlideElement],
    key: ElementKey,
    hasDupShapeIds: bool,
) -> Option<usize> {
    if hasDupShapeIds {
        // 同页 shapeId 重复时严格按 (shapeId, order) 消歧（CDT-D3），避免误改同名兄弟元素
        elements.iter().position(|e| e.key() == key)
    } else {
        elements
            .iter()
            .position(|e| e.key() == key)
            .or_else(|| elements.iter().position(|e| e.key().shapeId == key.shapeId))
    }
}

fn findElementMut(
    elements: &mut [SlideElement],
    key: ElementKey,
    hasDupShapeIds: bool,
) -> Option<&mut SlideElement> {
    let pos = findElementPos(elements, key, hasDupShapeIds)?;
    elements.get_mut(pos)
}

fn reqU32(val: &Value, field: &str) -> Result<u32, DocError> {
    val.get(field)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| DocError::bad(format!("缺少或无效的整数字段：{field}")))
}

fn parseField<T: serde::de::DeserializeOwned>(val: &Value, field: &str) -> Result<T, DocError> {
    let sub = val
        .get(field)
        .cloned()
        .ok_or_else(|| DocError::bad(format!("缺少必填字段：{field}")))?;
    serde_json::from_value(sub).map_err(|e| DocError::bad(format!("字段 {field} 解析失败：{e}")))
}

fn guessMediaContentType(normPath: &str) -> String {
    if normPath.ends_with(".png") {
        "image/png".to_owned()
    } else if normPath.ends_with(".jpg") || normPath.ends_with(".jpeg") {
        "image/jpeg".to_owned()
    } else if normPath.ends_with(".gif") {
        "image/gif".to_owned()
    } else if normPath.ends_with(".webp") {
        "image/webp".to_owned()
    } else if normPath.ends_with(".bmp") {
        "image/bmp".to_owned()
    } else {
        "application/octet-stream".to_owned()
    }
}

fn collectElementSearchHits(
    el: &SlideElement,
    slideId: u32,
    slideIndex: usize,
    re: &regex::Regex,
    cap: usize,
    out: &mut Vec<PptSearchHit>,
) {
    if out.len() >= cap {
        return;
    }
    match el {
        SlideElement::Shape {
            key,
            textBody: Some(tb),
            ..
        } => {
            let txt = tb.plainText();
            for m in re.find_iter(&txt) {
                if out.len() >= cap {
                    break;
                }
                out.push(PptSearchHit {
                    slideId,
                    slideIndex,
                    source: "shape".to_owned(),
                    key: Some(*key),
                    snippet: makeSnippet(&txt, m.start(), m.end()),
                    matchText: m.as_str().to_owned(),
                });
            }
        }
        SlideElement::Table { key, rows, .. } => {
            for row in rows {
                for cell in &row.cells {
                    let txt = cell.textBody.plainText();
                    for m in re.find_iter(&txt) {
                        if out.len() >= cap {
                            break;
                        }
                        out.push(PptSearchHit {
                            slideId,
                            slideIndex,
                            source: "table".to_owned(),
                            key: Some(*key),
                            snippet: makeSnippet(&txt, m.start(), m.end()),
                            matchText: m.as_str().to_owned(),
                        });
                    }
                }
            }
        }
        SlideElement::Group { children, .. } => {
            for c in children {
                collectElementSearchHits(c, slideId, slideIndex, re, cap, out);
            }
        }
        SlideElement::SmartArt {
            drawing: Some(children),
            ..
        } => {
            for c in children {
                collectElementSearchHits(c, slideId, slideIndex, re, cap, out);
            }
        }
        _ => {}
    }
}

fn makeSnippet(text: &str, start: usize, end: usize) -> String {
    let mut s = start.saturating_sub(24);
    while s > 0 && !text.is_char_boundary(s) {
        s -= 1;
    }
    let mut e = (end + 24).min(text.len());
    while e < text.len() && !text.is_char_boundary(e) {
        e += 1;
    }
    text[s..e].replace('\n', " ")
}
