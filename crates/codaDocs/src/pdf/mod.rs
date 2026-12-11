//! Coda 原生 PDF 查看、编辑与生成引擎（D1 / D4：`codaDocs::pdf`）。
//!
//! 遵循 `docs/codaDocsPdfDesign.md`：
//! - 底层解析与渲染封装在 `PdfBackend` trait 之后，当前实现为纯 Rust `HayroPdfBackend`（`hayro 0.10`）；
//! - D4 增量编辑与写回基于 `lopdf 0.45` `IncrementalDocument`（默认 `WriteMode::Append` 追加，支持加密重加密与 DocMDP 签名检测），删除页面默认走 `rewrite.rs` 整份重写彻底清除页面内容；
//! - 忽略 `/JS`、`/JavaScript`、`/Launch`、`/SubmitForm`、`/ImportData` 动作，不自动出网；不提供脱敏（Redaction）。

pub mod annot;
pub mod backend;
pub mod form;
pub mod incremental;
pub mod outline;
pub mod pageOps;
pub mod rewrite;
pub mod scanDetect;
pub mod signature;
pub mod textLayer;
pub mod writer;

use crate::{
    error::DocError,
    render::{RenderedTile, TileCache, TileFormat, TileKey},
    session::{CommittedOp, DocSaveMode},
    text::{HarfRustShaper, SystemFontProvider},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};

pub use annot::{PdfAnnotation, PdfLinkRegion, PdfLinkTarget};
pub use backend::HayroPdfBackend;
pub use form::{PdfFormField, PdfFormFieldKind};
pub use incremental::{IncrementalBuildOutput, applyPdfOpsIncremental};
pub use outline::{PdfDocInfo, PdfEmbeddedFile, PdfOutlineNode, PdfOutlineResult};
pub use pageOps::{PdfAnnotKind, PdfAnnotPatch, PdfFormFillItem, PdfOp, PdfPageDeleteMode};
pub use rewrite::{
    MergePdfSource, extractPagesToNewPdf, mergePdfDocuments, rewritePdfClean, splitPdfByRanges,
};
pub use scanDetect::PdfScanStats;
pub use signature::{PdfEditImpact, PdfSignatureSummary, inspectPdfSignatures};
pub use textLayer::{
    NormalizedRect, PdfSearchHit, PdfSearchOptions, PdfSearchResult, PdfTextChar, PdfTextLayer,
    PdfTextLine, PdfTextWord, compilePdfSearchRegex, searchSingleTextLayer, searchTextLayers,
};
pub use writer::{PdfExportOptions, buildPdfFromMarkdown};
#[cfg(feature = "word")]
pub use writer::buildPdfFromWordIr;
#[cfg(feature = "excel")]
pub use writer::{buildPdfFromSheetsSpec, buildPdfFromWorkbook};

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
    fn signatureSummary(&self) -> PdfSignatureSummary;
}

/// PDF 保存阶段生成的落盘负载形态（区分纯追加尾段与整份重写）。
#[derive(Debug, Clone)]
pub enum PdfSavePayload {
    /// 无需写入（无变更）
    Unchanged,
    /// `WriteMode::Append` 增量尾段字节（原文件前段字节一字不改）
    AppendTail(Vec<u8>),
    /// 整份文件字节（用于默认删除页面 Full Rewrite、另存副本或确认后另存未加密副本）
    FullFile(Vec<u8>),
}

/// 会话子进程持有的 PDF 查看与编辑会话状态（封装后端、增量写回状态、Tile 缓存与逐页文本层缓存）。
pub struct PdfSession {
    backend: Box<dyn PdfBackend>,
    tileCache: TileCache,
    textLayers: HashMap<u32, PdfTextLayer>,
    revision: String,
    tileSize: u32,
    baseBytes: Arc<Vec<u8>>,
    workingBytes: Arc<Vec<u8>>,
    password: String,
    fontCachePath: Option<PathBuf>,
    fontProvider: SystemFontProvider,
    shaper: HarfRustShaper,
    appliedOps: Vec<PdfOp>,
    pendingAppendTail: Option<Vec<u8>>,
    needsFullRewrite: bool,
    hasFastDeletedPages: bool,
    maxSignatureImpact: PdfEditImpact,
    baseSignatureSummary: PdfSignatureSummary,
    editGeneration: u64,
}

impl PdfSession {
    pub fn openBytes(
        bytes: Arc<Vec<u8>>,
        password: &str,
        revision: String,
        tileSize: u32,
        fontCachePath: Option<&std::path::Path>,
    ) -> Result<Self, DocError> {
        let backend = HayroPdfBackend::openBytes(Arc::clone(&bytes), password, fontCachePath)?;
        let baseSignatureSummary = backend.signatureSummary();
        let fontProvider = SystemFontProvider::new(fontCachePath);
        Ok(Self {
            backend: Box::new(backend),
            tileCache: TileCache::default(),
            textLayers: HashMap::new(),
            revision,
            tileSize: tileSize.clamp(128, 1024),
            baseBytes: Arc::clone(&bytes),
            workingBytes: bytes,
            password: password.to_owned(),
            fontCachePath: fontCachePath.map(std::path::Path::to_path_buf),
            fontProvider,
            shaper: HarfRustShaper::default(),
            appliedOps: Vec::new(),
            pendingAppendTail: None,
            needsFullRewrite: false,
            hasFastDeletedPages: false,
            maxSignatureImpact: PdfEditImpact::None,
            baseSignatureSummary,
            editGeneration: 0,
        })
    }

    pub fn signatureSummary(&self) -> PdfSignatureSummary {
        self.baseSignatureSummary.clone()
    }

    pub fn workingPdfBytes(&self) -> Arc<Vec<u8>> {
        Arc::clone(&self.workingBytes)
    }

    pub fn password(&self) -> &str {
        &self.password
    }

    pub fn hasFastDeletedPages(&self) -> bool {
        self.hasFastDeletedPages
    }

    pub fn needsFullRewrite(&self) -> bool {
        self.needsFullRewrite
    }

    /// 供会话 `patch` 应用一批已提交编辑操作（支持 `pdf.*` 与 `setDocProps`），并立即重建内存渲染后端。
    pub fn applyOps(&mut self, ops: &[CommittedOp]) -> Result<Vec<String>, DocError> {
        if ops.is_empty() {
            return Ok(Vec::new());
        }
        let parsed = parseCommittedPdfOps(ops)?;
        let mut candidateOps = self.appliedOps.clone();
        candidateOps.extend(parsed);
        let affected = self.rebuildFromBaseWithOps(candidateOps)?;
        Ok(affected)
    }

    /// 供撤销/重做与子进程崩溃恢复重放完整活跃操作日志。
    pub fn replayOps(&mut self, ops: &[CommittedOp]) -> Result<(), DocError> {
        let parsed = parseCommittedPdfOps(ops)?;
        let _ = self.rebuildFromBaseWithOps(parsed)?;
        Ok(())
    }

    fn rebuildFromBaseWithOps(&mut self, ops: Vec<PdfOp>) -> Result<Vec<String>, DocError> {
        // 先释放可重建的 Tile 与文本层缓存，避免在 512 MiB 子进程预算内与 lopdf/hayro 峰值堆叠加
        self.tileCache = TileCache::default();
        self.textLayers.clear();

        if ops.is_empty() {
            let backend = HayroPdfBackend::openBytes(
                Arc::clone(&self.baseBytes),
                &self.password,
                self.fontCachePath.as_deref(),
            )?;
            self.backend = Box::new(backend);
            self.workingBytes = Arc::clone(&self.baseBytes);
            self.appliedOps.clear();
            self.pendingAppendTail = None;
            self.needsFullRewrite = false;
            self.hasFastDeletedPages = false;
            self.maxSignatureImpact = PdfEditImpact::None;
            self.editGeneration = self.editGeneration.wrapping_add(1);
            return Ok(vec!["pdf:reverted".to_owned()]);
        }

        let incOut = applyPdfOpsIncremental(
            &self.baseBytes,
            &self.password,
            &ops,
            &self.fontProvider,
            &self.shaper,
        )?;
        let nextWorking = Arc::new(incOut.fullPreviewBytes);
        let nextBackend = HayroPdfBackend::openBytes(
            Arc::clone(&nextWorking),
            &self.password,
            self.fontCachePath.as_deref(),
        )?;

        let mut needsRewrite = false;
        let mut fastDel = false;
        let mut maxImpact = PdfEditImpact::None;
        for op in &ops {
            if op.requiresFullRewrite() {
                needsRewrite = true;
            }
            if op.isFastPageDelete() {
                fastDel = true;
            }
            maxImpact = maxImpact.max(op.signatureImpact());
        }

        self.backend = Box::new(nextBackend);
        self.workingBytes = nextWorking;
        self.appliedOps = ops;
        self.pendingAppendTail = Some(incOut.appendTailBytes);
        self.needsFullRewrite = needsRewrite;
        self.hasFastDeletedPages = fastDel;
        self.maxSignatureImpact = maxImpact;
        self.editGeneration = self.editGeneration.wrapping_add(1);
        Ok(incOut.affected)
    }

    /// 构造安全保存负载（落实 `CDP-D4`/`CDP-D5`/`CDP-D6`：增量优先、删除页面默认整份重写、签名与加密确认保护）。
    pub fn prepareSavePayload(
        &self,
        mode: DocSaveMode,
        acceptLossy: bool,
    ) -> Result<PdfSavePayload, DocError> {
        if self.appliedOps.is_empty() && mode == DocSaveMode::InPlace {
            return Ok(PdfSavePayload::Unchanged);
        }

        // 1. 含数字签名的 PDF：绝不在原位做整份重写（会改写已签名字节区间）；超出 DocMDP 许可须主人确认或另存副本
        if self.baseSignatureSummary.hasSignatures {
            if self.needsFullRewrite && mode == DocSaveMode::InPlace {
                return Err(DocError::new(
                    409,
                    "LOSSY_ROUNDTRIP_BLOCKED",
                    "含数字签名的 PDF 不能在原位执行整份重写删除页面（会破坏已签名字节区间），请另存为新副本或改用快速增量删除",
                )
                .withData(json!({
                    "reason": "SIGNED_PDF_FULL_REWRITE_BLOCKED",
                    "blockers": ["含数字签名文档禁止原位整份重写，请另存副本"]
                })));
            }
            if !acceptLossy
                && let Some(warnMsg) = self
                    .baseSignatureSummary
                    .warningForImpact(self.maxSignatureImpact)
            {
                return Err(DocError::new(409, "LOSSY_ROUNDTRIP_BLOCKED", warnMsg.clone()).withData(
                    json!({
                        "reason": "SIGNED_PDF_MODIFIED",
                        "docMdpPermission": self.baseSignatureSummary.docMdpPermission,
                        "blockers": [warnMsg]
                    }),
                ));
            }
        }

        // 1.5 加密 PDF 执行整份重写时无法保留原加密保护：禁止静默明文覆盖，须另存为未加密副本并经主人显式确认
        if self.needsFullRewrite && self.backend.isEncrypted() && (mode == DocSaveMode::InPlace || !acceptLossy) {
            return Err(DocError::new(
                409,
                "LOSSY_ROUNDTRIP_BLOCKED",
                "加密 PDF 执行整份重写删除页面无法保留原加密保护，禁止原位静默明文覆盖；请确认后另存为未加密副本或改用快速增量删除",
            )
            .withData(json!({
                "reason": "ENCRYPTED_FULL_REWRITE_UNSUPPORTED",
                "suggestSaveAsUnencrypted": true,
                "blockers": ["加密 PDF 整份重写会移除加密保护，请确认后另存为未加密副本"]
            })));
        }

        // 2. 删除页面（默认 mode: "rewrite"）执行整份重写彻底清除被删页面内容与流
        if self.needsFullRewrite {
            let cleanBytes = rewritePdfClean(&self.workingBytes, &self.password)?;
            return Ok(PdfSavePayload::FullFile(cleanBytes));
        }

        // 3. 原位保存默认增量追加尾段（WriteMode::Append）
        if mode == DocSaveMode::InPlace {
            if let Some(ref tail) = self.pendingAppendTail {
                return Ok(PdfSavePayload::AppendTail(tail.clone()));
            }
            return Ok(PdfSavePayload::Unchanged);
        }

        // 4. 另存副本：若确认去掉加密则输出干净未加密副本，否则写出当前增量完整字节
        if acceptLossy && self.backend.isEncrypted() {
            let cleanBytes = rewritePdfClean(&self.workingBytes, &self.password)?;
            return Ok(PdfSavePayload::FullFile(cleanBytes));
        }
        Ok(PdfSavePayload::FullFile((*self.workingBytes).clone()))
    }

    /// 供 `saveAs` 遇到不支持原加密增量写回时，在主人确认后生成未加密副本（`CDP-D6`）。
    pub fn exportUnencryptedRewrite(&self) -> Result<Vec<u8>, DocError> {
        rewritePdfClean(&self.workingBytes, &self.password)
    }

    /// 保存成功后将新落盘版本推进为会话新基线并清空增量队列。
    pub fn commitSavedState(&mut self, savedBytes: Arc<Vec<u8>>, newRevision: String) -> Result<(), DocError> {
        let nextBackend = HayroPdfBackend::openBytes(
            Arc::clone(&savedBytes),
            &self.password,
            self.fontCachePath.as_deref(),
        )?;
        self.baseSignatureSummary = nextBackend.signatureSummary();
        self.backend = Box::new(nextBackend);
        self.baseBytes = Arc::clone(&savedBytes);
        self.workingBytes = savedBytes;
        self.revision = newRevision;
        self.appliedOps.clear();
        self.pendingAppendTail = None;
        self.needsFullRewrite = false;
        self.hasFastDeletedPages = false;
        self.maxSignatureImpact = PdfEditImpact::None;
        self.editGeneration = self.editGeneration.wrapping_add(1);
        self.tileCache = TileCache::default();
        self.textLayers.clear();
        Ok(())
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
        let effectiveRev = format!("{}#g{}", self.revision, self.editGeneration);
        if let Some(reqFmt) = format {
            let key = TileKey {
                page,
                zoomMilli,
                dpr: clampedDpr,
                tileX,
                tileY,
                preview,
                format: reqFmt,
                revision: effectiveRev.clone(),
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
            revision: effectiveRev.clone(),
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
            revision: effectiveRev,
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
            "signatures": self.baseSignatureSummary,
            "hasFastDeletedPages": self.hasFastDeletedPages,
            "needsFullRewrite": self.needsFullRewrite,
        })
    }

    /// 响应 `/api/docs/readRange` 的 PDF 范围类型（`pdfPageMeta` / `pdfTextLayer` / `pdfOutline` / `pdfAnnotations` / `pdfPageText` / `pdfEmbeddedFiles` / `pdfSignature`）。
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
                    "info": self.backend.docInfo(),
                    "signatures": self.baseSignatureSummary,
                    "hasFastDeletedPages": self.hasFastDeletedPages,
                    "needsFullRewrite": self.needsFullRewrite,
                }))
            }
            "pdfSignature" => Ok(json!({
                "kind": "pdfSignature",
                "signatures": self.baseSignatureSummary,
                "hasFastDeletedPages": self.hasFastDeletedPages,
                "needsFullRewrite": self.needsFullRewrite,
                "signatureWarning": self.baseSignatureSummary.warningForImpact(self.maxSignatureImpact),
            })),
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

fn parseCommittedPdfOps(ops: &[CommittedOp]) -> Result<Vec<PdfOp>, DocError> {
    let mut out = Vec::with_capacity(ops.len());
    for op in ops {
        match op {
            CommittedOp::SetDocProps(patch) => {
                out.push(PdfOp::MetaUpdate {
                    title: patch.title.clone(),
                    author: patch.creator.clone(),
                    subject: patch.subject.clone(),
                    keywords: patch.keywords.clone(),
                    creator: patch.lastModifiedBy.clone(),
                });
            }
            CommittedOp::Custom(val) => {
                out.push(PdfOp::fromJsonValue(val)?);
            }
        }
    }
    Ok(out)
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
