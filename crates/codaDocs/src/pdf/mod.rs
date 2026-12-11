//! Coda 原生 PDF 查看引擎（D1：`codaDocs::pdf`）。
//!
//! 遵循 `docs/codaDocsPdfDesign.md`：
//! - 底层解析与渲染封装在 `PdfBackend` trait 之后，当前实现为纯 Rust `HayroPdfBackend`（`hayro 0.10`）；
//! - 渲染与文本层共用同一页解析结果，在会话子进程内缓存 128 MiB Tile 与逐页文本层；
//! - 忽略 `/JS`、`/JavaScript`、`/Launch`、`/SubmitForm`、`/ImportData` 动作，不自动出网。

pub mod annot;
pub mod backend;
pub mod form;
pub mod outline;
pub mod scanDetect;
pub mod textLayer;

use crate::{
    error::DocError,
    render::{RenderedTile, TileCache, TileFormat, TileKey},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, atomic::AtomicBool},
};

pub use annot::{PdfAnnotation, PdfLinkRegion, PdfLinkTarget};
pub use backend::HayroPdfBackend;
pub use form::{PdfFormField, PdfFormFieldKind};
pub use outline::{PdfDocInfo, PdfEmbeddedFile, PdfOutlineNode, PdfOutlineResult};
pub use scanDetect::PdfScanStats;
pub use textLayer::{
    NormalizedRect, PdfSearchHit, PdfSearchOptions, PdfSearchResult, PdfTextChar, PdfTextLayer,
    PdfTextLine, PdfTextWord, compilePdfSearchRegex, searchSingleTextLayer, searchTextLayers,
};

/// 单页元信息（尺寸单位 pt，旋转角 0/90/180/270）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfPageMeta {
    pub page: u32,
    pub widthPt: f32,
    pub heightPt: f32,
    pub rotation: u16,
    pub label: Option<String>,
    pub suspectedScan: bool,
}

/// 单页只读叠加层（已有批注 + AcroForm 控件）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfPageOverlay {
    pub page: u32,
    pub annotations: Vec<PdfAnnotation>,
    pub formFields: Vec<PdfFormField>,
}

/// 单个 PDF Tile 渲染请求参数。
#[derive(Debug, Clone)]
pub struct PdfTileRequest {
    pub page: u32,
    pub zoom: f32,
    pub dpr: u8,
    pub tileSize: u32,
    pub tileX: u32,
    pub tileY: u32,
    pub preview: bool,
    pub format: Option<TileFormat>,
    pub revision: String,
}

/// PDF 后端抽象接口（隔离 `hayro` 以便后续替换或 fork 演进）。
pub trait PdfBackend: Send {
    fn pageCount(&self) -> u32;
    fn isEncrypted(&self) -> bool;
    fn docInfo(&self) -> PdfDocInfo;
    fn pageMeta(&mut self, page: u32) -> Result<PdfPageMeta, DocError>;
    fn allPagesMeta(&mut self) -> Vec<PdfPageMeta>;
    fn renderTile(
        &mut self,
        req: &PdfTileRequest,
        cancelled: &AtomicBool,
    ) -> Result<RenderedTile, DocError>;
    fn renderPagePng(
        &mut self,
        page: u32,
        dpi: f32,
        maxEdgePx: u32,
        cancelled: &AtomicBool,
    ) -> Result<(u32, u32, Vec<u8>), DocError>;
    fn extractTextLayer(&mut self, page: u32) -> Result<PdfTextLayer, DocError>;
    fn outlineAndLabels(&self) -> PdfOutlineResult;
    fn pageOverlay(&self, page: u32) -> Result<PdfPageOverlay, DocError>;
    fn allFormFields(&self) -> Vec<PdfFormField>;
    fn embeddedFiles(&self) -> Vec<PdfEmbeddedFile>;
}

/// 会话子进程持有的 PDF 查看会话状态（封装后端、Tile 缓存与逐页文本层缓存）。
pub struct PdfSession {
    backend: Box<dyn PdfBackend>,
    tileCache: TileCache,
    textLayers: HashMap<u32, PdfTextLayer>,
    revision: String,
    tileSize: u32,
}

impl PdfSession {
    pub fn openBytes(
        bytes: Arc<Vec<u8>>,
        password: &str,
        revision: String,
        tileSize: u32,
        fontCachePath: Option<&std::path::Path>,
    ) -> Result<Self, DocError> {
        let backend = HayroPdfBackend::openBytes(bytes, password, fontCachePath)?;
        Ok(Self {
            backend: Box::new(backend),
            tileCache: TileCache::default(),
            textLayers: HashMap::new(),
            revision,
            tileSize: tileSize.clamp(128, 1024),
        })
    }

    pub fn pageCount(&self) -> u32 {
        self.backend.pageCount()
    }

    pub fn isEncrypted(&self) -> bool {
        self.backend.isEncrypted()
    }

    pub fn docInfo(&self) -> PdfDocInfo {
        self.backend.docInfo()
    }

    pub fn outlineAndLabels(&self) -> PdfOutlineResult {
        self.backend.outlineAndLabels()
    }

    pub fn allFormFields(&self) -> Vec<PdfFormField> {
        self.backend.allFormFields()
    }

    pub fn embeddedFiles(&self) -> Vec<PdfEmbeddedFile> {
        self.backend.embeddedFiles()
    }

    pub fn allPagesMeta(&mut self) -> Vec<PdfPageMeta> {
        self.backend.allPagesMeta()
    }

    pub fn textLayer(&mut self, page: u32) -> Result<PdfTextLayer, DocError> {
        if let Some(cached) = self.textLayers.get(&page) {
            return Ok(cached.clone());
        }
        let layer = self.backend.extractTextLayer(page)?;
        // 限制逐页文本层缓存页数，防止超长 PDF 占用过多堆内存
        if self.textLayers.len() >= 128 {
            self.textLayers.clear();
        }
        self.textLayers.insert(page, layer.clone());
        Ok(layer)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn renderTile(
        &mut self,
        page: u32,
        zoom: f32,
        dpr: u8,
        tileX: u32,
        tileY: u32,
        preview: bool,
        format: Option<TileFormat>,
        cancelled: &AtomicBool,
    ) -> Result<RenderedTile, DocError> {
        let clampedZoom = quantizeZoom(zoom);
        let clampedDpr = dpr.clamp(1, 3);
        let zoomMilli = (clampedZoom * 1000.0).round() as u32;
        if let Some(reqFmt) = format {
            let key = TileKey {
                page,
                zoomMilli,
                dpr: clampedDpr,
                tileX,
                tileY,
                preview,
                format: reqFmt,
                revision: self.revision.clone(),
            };
            if let Some(hit) = self.tileCache.get(&key) {
                return Ok(hit);
            }
        }

        let req = PdfTileRequest {
            page,
            zoom: clampedZoom,
            dpr: clampedDpr,
            tileSize: self.tileSize,
            tileX,
            tileY,
            preview,
            format,
            revision: self.revision.clone(),
        };
        let rendered = self.backend.renderTile(&req, cancelled)?;
        let cacheKey = TileKey {
            page,
            zoomMilli,
            dpr: clampedDpr,
            tileX,
            tileY,
            preview,
            format: rendered.format,
            revision: self.revision.clone(),
        };
        self.tileCache.insert(cacheKey, rendered.clone());
        Ok(rendered)
    }

    pub fn renderPagePng(
        &mut self,
        page: u32,
        dpi: f32,
        maxEdgePx: u32,
        cancelled: &AtomicBool,
    ) -> Result<(u32, u32, Vec<u8>), DocError> {
        self.backend.renderPagePng(page, dpi, maxEdgePx, cancelled)
    }

    pub fn search(&mut self, opts: &PdfSearchOptions) -> Result<PdfSearchResult, DocError> {
        let Some((query, re, maxHits)) = compilePdfSearchRegex(opts)? else {
            return Ok(PdfSearchResult::default());
        };
        let count = self.backend.pageCount();
        let maxPagesToScan = count.min(2000);
        let mut hits = Vec::new();
        let mut truncated = false;
        for page in 1..=maxPagesToScan {
            // 逐页流式检索并在命中数达上限时立即提前终止，避免缓存 2000 页全文占满内存
            let layer = if let Some(cached) = self.textLayers.get(&page) {
                cached.clone()
            } else {
                let extracted = self.backend.extractTextLayer(page)?;
                if self.textLayers.len() < 64 {
                    self.textLayers.insert(page, extracted.clone());
                }
                extracted
            };
            if searchSingleTextLayer(&layer, &re, maxHits, &mut hits) {
                truncated = true;
                break;
            }
        }
        Ok(PdfSearchResult {
            query,
            totalHits: hits.len(),
            truncated,
            hits,
        })
    }

    /// 供 `docInspect` 与 `/api/docs/readRange` 使用的结构摘要。
    pub fn inspectSummary(&mut self) -> Value {
        let info = self.backend.docInfo();
        let outline = self.backend.outlineAndLabels();
        let pages = self.backend.allPagesMeta();
        let forms = self.backend.allFormFields();
        let embedded = self.backend.embeddedFiles();
        let scanPages: Vec<u32> = pages
            .iter()
            .filter(|p| p.suspectedScan)
            .map(|p| p.page)
            .collect();
        json!({
            "kind": "pdf",
            "format": "pdf",
            "pageCount": pages.len(),
            "encrypted": self.backend.isEncrypted(),
            "info": info,
            "pages": pages,
            "outline": outline.items,
            "hasOutline": !outline.items.is_empty(),
            "formFieldCount": forms.len(),
            "formFields": forms.iter().take(64).collect::<Vec<_>>(),
            "scanPages": scanPages,
            "embeddedFiles": embedded,
        })
    }

    /// 响应 `/api/docs/readRange` 的 PDF 范围类型（`pdfPageMeta` / `pdfTextLayer` / `pdfOutline` / `pdfAnnotations` / `pdfPageText` / `pdfEmbeddedFiles`）。
    pub fn readRange(&mut self, range: &Value) -> Result<Value, DocError> {
        let kind = range
            .get("kind")
            .or_else(|| range.get("section"))
            .and_then(Value::as_str)
            .unwrap_or("pdfPageMeta");
        match kind {
            "pdfPageMeta" | "summary" => {
                let pages = self.backend.allPagesMeta();
                Ok(json!({
                    "kind": "pdfPageMeta",
                    "pageCount": pages.len(),
                    "pages": pages,
                }))
            }
            "pdfTextLayer" => {
                let page = range
                    .get("page")
                    .and_then(Value::as_u64)
                    .unwrap_or(1) as u32;
                let layer = self.textLayer(page)?;
                serde_json::to_value(layer)
                    .map_err(|_| DocError::bad("序列化 PDF 文本层失败"))
            }
            "pdfOutline" => {
                let outline = self.backend.outlineAndLabels();
                serde_json::to_value(outline)
                    .map_err(|_| DocError::bad("序列化 PDF 大纲失败"))
            }
            "pdfAnnotations" => {
                let page = range
                    .get("page")
                    .and_then(Value::as_u64)
                    .unwrap_or(1) as u32;
                let overlay = self.backend.pageOverlay(page)?;
                serde_json::to_value(overlay)
                    .map_err(|_| DocError::bad("序列化 PDF 批注与表单失败"))
            }
            "pdfEmbeddedFiles" => {
                let files = self.backend.embeddedFiles();
                Ok(json!({
                    "kind": "pdfEmbeddedFiles",
                    "files": files,
                }))
            }
            "pdfPageText" => {
                let total = self.backend.pageCount();
                let start = (range
                    .get("startPage")
                    .and_then(Value::as_u64)
                    .unwrap_or(1) as u32)
                    .clamp(1, total.max(1));
                let end = (range
                    .get("endPage")
                    .and_then(Value::as_u64)
                    .unwrap_or(start as u64) as u32)
                    .clamp(start, (start + 49).min(total.max(1)));
                let mut pages = Vec::new();
                for p in start..=end {
                    let layer = self.textLayer(p)?;
                    pages.push(json!({
                        "page": p,
                        "suspectedScan": layer.suspectedScan,
                        "text": layer.plainText,
                        "lineCount": layer.lines.len(),
                    }));
                }
                Ok(json!({
                    "kind": "pdfPageText",
                    "pageCount": total,
                    "startPage": start,
                    "endPage": end,
                    "pages": pages,
                }))
            }
            _ => {
                let pages = self.backend.allPagesMeta();
                Ok(json!({
                    "kind": "pdfPageMeta",
                    "pageCount": pages.len(),
                    "pages": pages,
                }))
            }
        }
    }
}

/// 将缩放倍率量化到离散档位（0.25–4.0），防止 Tile 缓存击穿。
pub fn quantizeZoom(zoom: f32) -> f32 {
    const steps: &[f32] = &[
        0.25, 0.33, 0.5, 0.67, 0.75, 0.85, 1.0, 1.15, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0,
    ];
    let clamped = if zoom.is_finite() {
        zoom.clamp(0.25, 4.0)
    } else {
        1.0
    };
    let mut best = 1.0f32;
    let mut bestDiff = f32::MAX;
    for &step in steps {
        let diff = (step - clamped).abs();
        if diff < bestDiff {
            bestDiff = diff;
            best = step;
        }
    }
    best
}
