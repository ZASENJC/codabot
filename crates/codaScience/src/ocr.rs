use crate::{
    bibtex::{deriveCiteKey, syncReferencesBib},
    error::{ScienceError, ScienceResult},
    outbound::ScienceOutbound,
    paperIndex::syncWorkspaceIndex,
    process::{applySanitizedBaseEnv, maxProcessOutputBytes, runSupervisedProcess},
    prompts::visionOcrSystemPrompt,
    sources::{
        PaperCandidate,
        biorxiv::lookupEuropePmcByDoi,
        normalizeDoi,
        openalex::{extractDoiFromPdfBytes, lookupByDoi},
        pubmed::fetchEuropePmcFullTextMarkdown,
        sanitizeHttpsUrl,
    },
    workspace::{
        PaperMeta, deriveUniquePaperSlug, ensureWorkspaceDirs, isSymlinkMeta, listPaperMetas,
        maxWorkspaceReadBytes, nowIsoUtc, readPaperMeta, readWorkspaceBytes, readWorkspaceText,
        requireValidProjectManifest, resolveExistingDirectory, resolveSafeWorkspacePath, sha256Hex,
        validateSlug, writePaperMeta, writeWorkspaceBytes, writeWorkspaceText,
    },
    zotero::{queryZoteroLibrary, readZoteroAttachmentPdfBytes},
};
use base64::{Engine, engine::general_purpose::STANDARD as base64Standard};
use coda_core::storage::WriteMode;
use image::{GenericImageView, ImageFormat, imageops::FilterType};
use serde::{Deserialize, Serialize};
use futures_util::stream::{FuturesUnordered, StreamExt};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    pin::Pin,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};
use tempfile::TempDir;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

pub type BoxFuture<'a, T> = Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

pub const maxPdfFileBytes: usize = 150 * 1024 * 1024;
pub const maxRasterEdgePx: u32 = 2048;
pub const defaultOcrConcurrency: usize = 3;
const rasterBatchPages: u32 = 8;
const rasterBatchTimeout: Duration = Duration::from_secs(90);

pub struct VisionPageRequest<'a> {
    pub modelId: &'a str,
    pub customProviderId: Option<&'a str>,
    pub pageNumber: u32,
    pub totalPages: u32,
    pub pngBase64: &'a str,
    pub systemPrompt: &'a str,
    pub paperTitle: Option<&'a str>,
    pub cancel: &'a CancellationToken,
}

#[derive(Debug, Clone)]
pub struct VisionPageOutput {
    pub markdown: String,
}

pub trait ScienceVisionClient: Send + Sync {
    fn transcribePage<'a>(
        &'a self,
        request: VisionPageRequest<'a>,
    ) -> BoxFuture<'a, ScienceResult<VisionPageOutput>>;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfBookmark {
    pub level: usize,
    pub title: String,
    pub page: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfInspection {
    pub pageCount: u32,
    pub pdfSha256: String,
    pub isScanned: bool,
    pub pagesNeedingOcr: Vec<u32>,
    pub bookmarks: Vec<PdfBookmark>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OcrMode {
    None,
    TextLayer,
    System,
    Vision,
}

impl OcrMode {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::TextLayer => "textLayer",
            Self::System => "system",
            Self::Vision => "vision",
        }
    }

    pub fn fromStr(raw: &str) -> Option<Self> {
        match raw.trim() {
            "none" => Some(Self::None),
            "textLayer" => Some(Self::TextLayer),
            "system" => Some(Self::System),
            "vision" => Some(Self::Vision),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum PaperImportSource {
    Candidate(Box<PaperCandidate>),
    Doi(String),
    ArxivId(String),
    Zotero {
        zoteroDir: Option<PathBuf>,
        itemKey: String,
        attachmentKey: Option<String>,
    },
    LocalPdf {
        pdfPath: PathBuf,
        title: Option<String>,
        doi: Option<String>,
    },
    ExistingPaper {
        paperSlug: String,
    },
}

#[derive(Debug, Clone)]
pub struct ImportPaperOptions {
    pub ocrMode: OcrMode,
    pub visionModelId: Option<String>,
    pub visionCustomProviderId: Option<String>,
    pub systemOcrBin: Option<PathBuf>,
    pub ocrLanguage: Option<String>,
    pub startPage: Option<u32>,
    pub endPage: Option<u32>,
    pub concurrency: Option<usize>,
    pub forceReocr: bool,
    pub copyPdfToWorkspace: bool,
}

impl Default for ImportPaperOptions {
    fn default() -> Self {
        Self {
            ocrMode: OcrMode::TextLayer,
            visionModelId: None,
            visionCustomProviderId: None,
            systemOcrBin: None,
            ocrLanguage: None,
            startPage: None,
            endPage: None,
            concurrency: Some(defaultOcrConcurrency),
            forceReocr: false,
            copyPdfToWorkspace: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPaperResult {
    pub meta: PaperMeta,
    pub fulltextRelPath: Option<String>,
    pub cachedPagesReused: u32,
    pub processedPages: u32,
    pub totalChunksIndexed: usize,
}

#[derive(Debug, Clone)]
pub struct OcrProgressUpdate {
    pub paperSlug: String,
    pub completedPages: u32,
    pub totalPages: u32,
    pub latestPage: Option<u32>,
    pub latestMarkdown: Option<String>,
}

pub type OcrProgressCallback = Arc<dyn Fn(OcrProgressUpdate) + Send + Sync>;

#[derive(Default)]
pub struct PaperImportServices<'a> {
    pub outbound: Option<&'a ScienceOutbound>,
    pub visionClient: Option<&'a dyn ScienceVisionClient>,
    pub progress: Option<OcrProgressCallback>,
}

pub fn inspectPdfBytes(pdfBytes: &[u8]) -> ScienceResult<PdfInspection> {
    if pdfBytes.is_empty() || pdfBytes.len() > maxPdfFileBytes {
        return Err(ScienceError::tooLarge("PDF 文件大小无效或超过 150 MiB 上限"));
    }
    if !pdfBytes.windows(5).take(1024).any(|w| w == b"%PDF-") {
        return Err(ScienceError::bad("输入文件不是有效的 PDF 文档"));
    }
    let pdfSha256 = sha256Hex(pdfBytes);

    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    {
        let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> ScienceResult<PdfInspection> {
            let doc = lopdf::Document::load_mem(pdfBytes)
                .map_err(|err| ScienceError::bad(format!("无法读取 PDF 结构：{err}")))?;
            let pageCount = u32::try_from(doc.get_pages().len()).unwrap_or(0);
            if pageCount == 0 {
                return Err(ScienceError::bad("PDF 文档页数为 0"));
            }
            let bookmarks = doc
                .get_toc()
                .map(|toc| {
                    toc.toc
                        .into_iter()
                        .map(|t| PdfBookmark {
                            level: t.level,
                            title: t.title,
                            page: t.page,
                        })
                        .collect()
                })
                .unwrap_or_default();

            let (isScanned, pagesNeedingOcr) = match pdf_inspector::classify_pdf_mem(pdfBytes) {
                Ok(cls) => {
                    let scanned = !cls.pages_needing_ocr.is_empty()
                        && cls.pages_needing_ocr.len() * 2 >= cls.page_count as usize;
                    let pages = cls.pages_needing_ocr.into_iter().map(|p| p + 1).collect();
                    (scanned, pages)
                }
                Err(_) => (false, Vec::new()),
            };

            Ok(PdfInspection {
                pageCount,
                pdfSha256,
                isScanned,
                pagesNeedingOcr,
                bookmarks,
            })
        }));
        match attempt {
            Ok(res) => res,
            Err(_) => Err(ScienceError::bad("PDF 解析过程遇到损坏对象")),
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        let _ = pdfSha256;
        Err(ScienceError::forbidden("当前平台不支持原生 PDF 解析"))
    }
}

pub fn extractPdfTextLayerMarkdown(pdfBytes: &[u8], titleHint: Option<&str>) -> ScienceResult<String> {
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    {
        let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if let Ok(pagesRes) = pdf_inspector::extract_pages_markdown_mem(pdfBytes, None)
                && !pagesRes.pages.is_empty()
            {
                let mut out = String::new();
                if let Some(title) = titleHint.map(str::trim).filter(|s| !s.is_empty()) {
                    out.push_str("# ");
                    out.push_str(title);
                    out.push_str("\n\n");
                }
                let mut anyText = false;
                for page in pagesRes.pages {
                    let pageNum = page.page + 1;
                    let body = page.markdown.trim();
                    if !body.is_empty() {
                        anyText = true;
                    }
                    out.push_str(&format!("<!-- page: {pageNum} -->\n\n"));
                    if !body.is_empty() {
                        out.push_str(body);
                        out.push_str("\n\n");
                    } else {
                        out.push_str("_(本页无内嵌可选中文本，建议触发多模态视觉 OCR 转写)_\n\n");
                    }
                }
                if anyText {
                    return Ok(out);
                }
            }
            let md = anydoc::to_markdown_bytes(pdfBytes, anydoc::Format::Pdf)
                .map_err(|err| ScienceError::bad(format!("PDF 文本层抽取失败：{err}")))?;
            let mut out = String::new();
            if let Some(title) = titleHint.map(str::trim).filter(|s| !s.is_empty()) {
                out.push_str("# ");
                out.push_str(title);
                out.push_str("\n\n");
            }
            out.push_str("<!-- page: 1 -->\n\n");
            out.push_str(md.trim());
            out.push('\n');
            Ok(out)
        }));
        match attempt {
            Ok(res) => res,
            Err(_) => Err(ScienceError::bad("PDF 文本层解析遇到异常对象")),
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        let _ = (pdfBytes, titleHint);
        Err(ScienceError::forbidden("当前平台不支持原生 PDF 文本抽取"))
    }
}

fn clampPngToMaxEdge(pngBytes: &[u8]) -> ScienceResult<Vec<u8>> {
    let img = image::load_from_memory(pngBytes)
        .map_err(|err| ScienceError::internal(format!("解码渲染页 PNG 失败：{err}")))?;
    let (w, h) = img.dimensions();
    if w <= maxRasterEdgePx && h <= maxRasterEdgePx {
        return Ok(pngBytes.to_vec());
    }
    let resized = img.resize(maxRasterEdgePx, maxRasterEdgePx, FilterType::Lanczos3);
    let mut out = io::Cursor::new(Vec::new());
    resized
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|err| ScienceError::internal(format!("重编码 PNG 失败：{err}")))?;
    Ok(out.into_inner())
}

fn findBinaryInPath(name: &str) -> Option<PathBuf> {
    let pathEnv = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&pathEnv) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{name}.exe"));
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

async fn rasterizePdfBatch(
    pdfPath: &Path,
    startPage: u32,
    endPage: u32,
    outDir: &Path,
    cancel: &CancellationToken,
) -> ScienceResult<Vec<(u32, Vec<u8>)>> {
    if let Some(pdftoppm) = findBinaryInPath("pdftoppm") {
        let prefix = outDir.join("page");
        let mut cmd = Command::new(pdftoppm);
        applySanitizedBaseEnv(&mut cmd);
        cmd.arg("-png")
            .arg("-r")
            .arg("180")
            .arg("-f")
            .arg(startPage.to_string())
            .arg("-l")
            .arg(endPage.to_string())
            .arg(pdfPath)
            .arg(&prefix);
        let output =
            runSupervisedProcess(cmd, rasterBatchTimeout, maxProcessOutputBytes, cancel).await?;
        if output.status.success() {
            return collectRenderedPngs(outDir, startPage, endPage, false);
        }
    }

    if let Some(mutool) = findBinaryInPath("mutool") {
        let pattern = outDir.join("page-%04d.png");
        let mut cmd = Command::new(mutool);
        applySanitizedBaseEnv(&mut cmd);
        cmd.arg("draw")
            .arg("-F")
            .arg("png")
            .arg("-r")
            .arg("180")
            .arg("-o")
            .arg(&pattern)
            .arg(pdfPath)
            .arg(format!("{startPage}-{endPage}"));
        let output =
            runSupervisedProcess(cmd, rasterBatchTimeout, maxProcessOutputBytes, cancel).await?;
        if output.status.success() {
            return collectRenderedPngs(outDir, startPage, endPage, true);
        }
    }

    #[cfg(target_os = "macos")]
    {
        let swiftBin = Path::new("/usr/bin/swift");
        if swiftBin.is_file() {
            let scriptPath = outDir.join("renderPdf.swift");
            let swiftScript = r#"import Foundation
import PDFKit
import AppKit

let args = CommandLine.arguments
guard args.count >= 5,
      let doc = PDFDocument(url: URL(fileURLWithPath: args[1])),
      let start = Int(args[2]),
      let end = Int(args[3]) else {
    exit(2)
}
let outDir = URL(fileURLWithPath: args[4])
for p in start...end {
    let idx = p - 1
    guard idx >= 0, idx < doc.pageCount, let page = doc.page(at: idx) else { continue }
    let bounds = page.bounds(for: .mediaBox)
    let maxSide = max(bounds.width, bounds.height)
    let scale = maxSide > 0 ? min(2.5, 2048.0 / maxSide) : 2.0
    let w = max(1, Int(ceil(bounds.width * scale)))
    let h = max(1, Int(ceil(bounds.height * scale)))
    let thumb = page.thumbnail(of: NSSize(width: w, height: h), for: .mediaBox)
    guard let tiff = thumb.tiffRepresentation,
          let rep = NSBitmapImageRep(data: tiff),
          let png = rep.representation(using: .png, properties: [:]) else {
        exit(3)
    }
    let fileName = String(format: "page-%04d.png", p)
    try png.write(to: outDir.appendingPathComponent(fileName))
}
"#;
            fs::write(&scriptPath, swiftScript)?;
            let mut cmd = Command::new(swiftBin);
            applySanitizedBaseEnv(&mut cmd);
            cmd.arg(&scriptPath)
                .arg(pdfPath)
                .arg(startPage.to_string())
                .arg(endPage.to_string())
                .arg(outDir);
            let output =
                runSupervisedProcess(cmd, rasterBatchTimeout, maxProcessOutputBytes, cancel).await?;
            let _ = fs::remove_file(&scriptPath);
            if output.status.success() {
                return collectRenderedPngs(outDir, startPage, endPage, false);
            }
        }
    }

    if let Some(magick) = findBinaryInPath("magick") {
        let rangeSpec = format!("{}[{}-{}]", pdfPath.display(), startPage - 1, endPage - 1);
        let pattern = outDir.join("page-%04d.png");
        let mut cmd = Command::new(magick);
        applySanitizedBaseEnv(&mut cmd);
        cmd.arg("-density")
            .arg("180")
            .arg(&rangeSpec)
            .arg("-resize")
            .arg("2048x2048>")
            .arg(&pattern);
        let output =
            runSupervisedProcess(cmd, rasterBatchTimeout, maxProcessOutputBytes, cancel).await?;
        if output.status.success() {
            return collectRenderedPngs(outDir, startPage, endPage, true);
        }
    }

    Err(ScienceError::unavailable(
        "未找到可用的 PDF 页面栅格化工具（请安装 poppler `pdftoppm` 或 `mutool` / `magick`）",
    ))
}

fn collectRenderedPngs(
    outDir: &Path,
    startPage: u32,
    endPage: u32,
    sequentialFromOne: bool,
) -> ScienceResult<Vec<(u32, Vec<u8>)>> {
    let mut files: Vec<(u32, PathBuf)> = Vec::new();
    for entry in fs::read_dir(outDir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("png") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Some(numStr) = stem.strip_prefix("page-")
            && let Ok(num) = numStr.parse::<u32>()
        {
            files.push((num, path));
        }
    }
    files.sort_by_key(|(num, _)| *num);

    let mut pages = Vec::with_capacity(files.len());
    for (idx, (num, path)) in files.into_iter().enumerate() {
        let pageNum = if sequentialFromOne {
            startPage + idx as u32
        } else {
            num
        };
        if pageNum >= startPage && pageNum <= endPage {
            let raw = fs::read(&path)?;
            let clamped = clampPngToMaxEdge(&raw)?;
            pages.push((pageNum, clamped));
        }
    }
    if pages.is_empty() {
        return Err(ScienceError::internal("PDF 页面栅格化未生成有效 PNG 图像"));
    }
    Ok(pages)
}

pub async fn importPaperIntoWorkspace(
    workspace: &Path,
    clientId: Option<&str>,
    source: PaperImportSource,
    options: ImportPaperOptions,
    services: PaperImportServices<'_>,
    cancel: &CancellationToken,
) -> ScienceResult<ImportPaperResult> {
    let PaperImportServices {
        outbound,
        visionClient,
        progress,
    } = services;
    let root = resolveExistingDirectory(workspace)?;
    let _ = requireValidProjectManifest(&root)?;

    let mut pdfBytes: Option<Vec<u8>> = None;
    let mut externalPdfPath: Option<String> = None;
    let mut candidateOpt: Option<PaperCandidate> = None;
    let mut existingSlugOpt: Option<String> = None;

    match source {
        PaperImportSource::Candidate(cand) => {
            candidateOpt = Some(*cand);
        }
        PaperImportSource::Doi(rawDoi) => {
            let ob = outbound.ok_or_else(|| ScienceError::unavailable("缺少出站客户端以查询 DOI"))?;
            let mut cand = lookupByDoi(ob, &rawDoi, cancel).await?;
            if cand.pdfUrl.is_none()
                && let Ok(Some(epmc)) = lookupEuropePmcByDoi(ob, &rawDoi, cancel).await
            {
                cand.pdfUrl = epmc.pdfUrl;
                cand.pmcid = cand.pmcid.or(epmc.pmcid);
                cand.fulltextXmlUrl = cand.fulltextXmlUrl.or(epmc.fulltextXmlUrl);
                cand.isOpenAccess |= epmc.isOpenAccess;
            }
            candidateOpt = Some(cand);
        }
        PaperImportSource::ArxivId(rawId) => {
            let cleanId = rawId
                .trim()
                .strip_prefix("arxiv:")
                .or_else(|| rawId.trim().strip_prefix("arXiv:"))
                .unwrap_or(rawId.trim())
                .trim_end_matches(".pdf")
                .to_owned();
            if cleanId.is_empty() {
                return Err(ScienceError::bad("arXiv ID 不能为空"));
            }
            let baseId = match cleanId.rfind('v') {
                Some(idx)
                    if idx > 0
                        && cleanId[idx + 1..].bytes().all(|b| b.is_ascii_digit())
                        && !cleanId[idx + 1..].is_empty() =>
                {
                    &cleanId[..idx]
                }
                _ => cleanId.as_str(),
            };
            let ob = outbound.ok_or_else(|| ScienceError::unavailable("缺少出站客户端以查询 arXiv"))?;
            let doiLookup = lookupByDoi(ob, &format!("10.48550/arXiv.{baseId}"), cancel).await;
            if let Ok(mut found) = doiLookup {
                let pdfUrl = sanitizeHttpsUrl(Some(&format!("https://arxiv.org/pdf/{cleanId}")));
                found.source = "arxiv".to_owned();
                found.sourceId = cleanId.clone();
                found.arxivId = Some(cleanId.clone());
                found.pdfUrl = pdfUrl.clone().or(found.pdfUrl);
                found.oaUrl = found.pdfUrl.clone();
                found.landingUrl = sanitizeHttpsUrl(Some(&format!("https://arxiv.org/abs/{cleanId}")));
                found.isOpenAccess = true;
                candidateOpt = Some(found);
            } else {
                let q = crate::sources::SourceSearchQuery {
                    sources: vec![crate::sources::AcademicSource::Arxiv],
                    query: Some(baseId.to_owned()),
                    limit: Some(1),
                    ..Default::default()
                };
                if let Ok(res) = crate::sources::arxiv::search(ob, &q, 1, cancel).await
                    && let Some(found) = res.into_iter().next()
                {
                    candidateOpt = Some(found);
                } else {
                    let pdfUrl = sanitizeHttpsUrl(Some(&format!("https://arxiv.org/pdf/{cleanId}")));
                    candidateOpt = Some(PaperCandidate {
                        source: "arxiv".to_owned(),
                        sourceId: cleanId.clone(),
                        canonicalKey: format!("arxiv:{}", baseId.to_ascii_lowercase()),
                        arxivId: Some(cleanId.clone()),
                        doi: Some(format!("10.48550/arxiv.{baseId}")),
                        pmid: None,
                        pmcid: None,
                        openalexId: None,
                        title: format!("arXiv:{cleanId}"),
                        abstractText: None,
                        authors: Vec::new(),
                        year: None,
                        publishedAt: None,
                        updatedAt: None,
                        venue: Some("arXiv".to_owned()),
                        categories: Vec::new(),
                        citationCount: None,
                        referencedWorks: Vec::new(),
                        isOpenAccess: true,
                        oaUrl: pdfUrl.clone(),
                        pdfUrl,
                        fulltextXmlUrl: None,
                        landingUrl: sanitizeHttpsUrl(Some(&format!("https://arxiv.org/abs/{cleanId}"))),
                    });
                }
            }
        }
        PaperImportSource::Zotero {
            zoteroDir,
            itemKey,
            attachmentKey,
        } => {
            let zResp = queryZoteroLibrary(zoteroDir.as_deref(), None, None, 5000).await?;
            let zItem = zResp
                .items
                .into_iter()
                .find(|it| it.itemKey == itemKey)
                .ok_or_else(|| ScienceError::notFound(format!("未在 Zotero 中找到条目：{itemKey}")))?;
            let selectedAttachment = if let Some(ak) = attachmentKey.as_deref() {
                zItem.attachments.iter().find(|a| a.attachmentKey == ak).cloned()
            } else {
                zItem
                    .attachments
                    .iter()
                    .find(|a| {
                        a.exists
                            && a.contentType
                                .as_deref()
                                .is_none_or(|c| c.contains("pdf"))
                    })
                    .cloned()
            };
            if let Some(att) = selectedAttachment
                && att.exists
            {
                externalPdfPath = att.resolvedPath.clone();
                if options.copyPdfToWorkspace || options.ocrMode != OcrMode::None {
                    let zDir = zoteroDir.clone();
                    let aKey = att.attachmentKey.clone();
                    let (bytes, _) = tokio::task::spawn_blocking(move || {
                        readZoteroAttachmentPdfBytes(zDir.as_deref(), &aKey, maxPdfFileBytes)
                    })
                    .await
                    .map_err(|_| ScienceError::internal("读取 Zotero 附件任务失败"))??;
                    pdfBytes = Some(bytes);
                }
            }
            candidateOpt = Some(PaperCandidate {
                source: "zotero".to_owned(),
                sourceId: zItem.itemKey.clone(),
                canonicalKey: crate::sources::computeCanonicalKey(
                    zItem.doi.as_deref(),
                    None,
                    None,
                    None,
                    "zotero",
                    &zItem.itemKey,
                ),
                arxivId: None,
                doi: zItem.doi,
                pmid: None,
                pmcid: None,
                openalexId: None,
                title: zItem.title,
                abstractText: zItem.abstractText,
                authors: zItem.authors,
                year: zItem.year,
                publishedAt: zItem.date,
                updatedAt: None,
                venue: zItem.venue,
                categories: zItem.tags,
                citationCount: None,
                referencedWorks: Vec::new(),
                isOpenAccess: pdfBytes.is_some() || externalPdfPath.is_some(),
                oaUrl: zItem.url.clone(),
                pdfUrl: None,
                fulltextXmlUrl: None,
                landingUrl: zItem.url,
            });
        }
        PaperImportSource::LocalPdf {
            pdfPath,
            title,
            doi,
        } => {
            if !pdfPath.is_absolute() {
                return Err(ScienceError::bad("本地 PDF 路径必须是绝对路径"));
            }
            let meta = fs::symlink_metadata(&pdfPath).map_err(|err| match err.kind() {
                io::ErrorKind::NotFound => ScienceError::notFound("指定的本地 PDF 文件不存在"),
                _ => ScienceError::from(err),
            })?;
            if isSymlinkMeta(&meta) || !meta.is_file() {
                return Err(ScienceError::forbidden("本地 PDF 不能是符号链接"));
            }
            if meta.len() > maxPdfFileBytes as u64 {
                return Err(ScienceError::tooLarge("本地 PDF 超过 150 MiB 上限"));
            }
            let bytes = fs::read(&pdfPath)?;
            let detectedDoi = doi
                .as_deref()
                .and_then(normalizeDoi)
                .or_else(|| extractDoiFromPdfBytes(&bytes));

            let mut cand = if let (Some(d), Some(ob)) = (detectedDoi.as_deref(), outbound)
                && let Ok(enriched) = lookupByDoi(ob, d, cancel).await
            {
                enriched
            } else {
                let fallbackTitle = title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .or_else(|| {
                        pdfPath
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .map(str::to_owned)
                    })
                    .unwrap_or_else(|| "未命名文献".to_owned());
                PaperCandidate {
                    source: "local".to_owned(),
                    sourceId: sha256Hex(&bytes)[..16].to_owned(),
                    canonicalKey: crate::sources::computeCanonicalKey(
                        detectedDoi.as_deref(),
                        None,
                        None,
                        None,
                        "local",
                        &sha256Hex(&bytes)[..16],
                    ),
                    arxivId: None,
                    doi: detectedDoi,
                    pmid: None,
                    pmcid: None,
                    openalexId: None,
                    title: fallbackTitle,
                    abstractText: None,
                    authors: Vec::new(),
                    year: None,
                    publishedAt: None,
                    updatedAt: None,
                    venue: None,
                    categories: Vec::new(),
                    citationCount: None,
                    referencedWorks: Vec::new(),
                    isOpenAccess: true,
                    oaUrl: None,
                    pdfUrl: None,
                    fulltextXmlUrl: None,
                    landingUrl: None,
                }
            };
            if let Some(explicitTitle) = title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                cand.title = explicitTitle.to_owned();
            }
            pdfBytes = Some(bytes);
            candidateOpt = Some(cand);
        }
        PaperImportSource::ExistingPaper { paperSlug } => {
            validateSlug(&paperSlug, "paperSlug")?;
            existingSlugOpt = Some(paperSlug);
        }
    }

    let now = nowIsoUtc();
    let existingPapers = listPaperMetas(&root)?;

    let mut meta = if let Some(slug) = existingSlugOpt {
        let m = readPaperMeta(&root, &slug)?;
        if let Some(pdfRel) = m.pdfRelPath.as_deref() {
            pdfBytes = Some(readWorkspaceBytes(&root, pdfRel, maxPdfFileBytes)?);
        } else if let Some(extPath) = m.externalPdfPath.as_deref() {
            let p = Path::new(extPath);
            let fmeta = fs::symlink_metadata(p)?;
            if isSymlinkMeta(&fmeta) || !fmeta.is_file() {
                return Err(ScienceError::forbidden("关联的外部 PDF 不能是符号链接"));
            }
            pdfBytes = Some(fs::read(p)?);
        }
        m
    } else {
        let cand = candidateOpt.ok_or_else(|| ScienceError::internal("缺少待导入文献元数据"))?;

        // 若未传入 PDF 且候选含合法开放 PDF 链接，尝试拉取 OA PDF
        if pdfBytes.is_none()
            && let (Some(pdfUrl), Some(ob)) = (cand.pdfUrl.as_deref(), outbound)
            && options.ocrMode != OcrMode::None
            && let Ok((bytes, _finalUrl)) = ob.downloadOpenAccessPdf(pdfUrl, cancel).await
        {
            pdfBytes = Some(bytes);
        }

        let matchedExisting = existingPapers.iter().find(|p| {
            (cand.doi.is_some()
                && p.doi.as_deref().map(str::to_ascii_lowercase)
                    == cand.doi.as_deref().map(str::to_ascii_lowercase))
                || (cand.arxivId.is_some() && p.arxivId == cand.arxivId)
                || (cand.pmid.is_some() && p.pmid == cand.pmid)
        });

        if let Some(existing) = matchedExisting {
            let mut updated = existing.clone();
            updated.updatedAt = now.clone();
            if updated.abstractText.is_none() {
                updated.abstractText = cand.abstractText;
            }
            if updated.doi.is_none() {
                updated.doi = cand.doi;
            }
            if updated.pmcid.is_none() {
                updated.pmcid = cand.pmcid;
            }
            if externalPdfPath.is_some() {
                updated.externalPdfPath = externalPdfPath.clone();
            }
            updated
        } else {
            let slug = deriveUniquePaperSlug(
                &root,
                &cand.title,
                &cand.authors,
                cand.year,
                &cand.sourceId,
            )?;
            let usedKeys: HashSet<String> = existingPapers.iter().map(|p| p.citeKey.clone()).collect();
            let citeKey = deriveCiteKey(&cand.authors, cand.year, &cand.title, &usedKeys);
            PaperMeta {
                paperSlug: slug,
                citeKey,
                title: cand.title,
                authors: cand.authors,
                year: cand.year,
                venue: cand.venue,
                doi: cand.doi,
                arxivId: cand.arxivId,
                pmid: cand.pmid,
                pmcid: cand.pmcid,
                openalexId: cand.openalexId,
                url: cand.landingUrl.or(cand.oaUrl),
                abstractText: cand.abstractText,
                categories: cand.categories,
                source: cand.source,
                pdfRelPath: None,
                externalPdfPath,
                pdfSha256: None,
                pageCount: None,
                ocrMode: "none".to_owned(),
                status: "metadataOnly".to_owned(),
                addedAt: now.clone(),
                updatedAt: now.clone(),
            }
        }
    };

    let paperDirRel = format!("literature/{}", meta.paperSlug);
    ensureWorkspaceDirs(&root, clientId, &[&paperDirRel])?;

    if let Some(bytes) = pdfBytes.as_deref()
        && options.copyPdfToWorkspace
    {
        let pdfRel = format!("literature/{}/source.pdf", meta.paperSlug);
        writeWorkspaceBytes(&root, clientId, &pdfRel, bytes, WriteMode::Atomic, None)?;
        meta.pdfRelPath = Some(pdfRel);
    }

    let mut cachedPagesReused = 0u32;
    let mut processedPages = 0u32;
    let mut fulltextRelPath: Option<String> = None;

    if let Some(bytes) = pdfBytes.as_deref() {
        let inspection = inspectPdfBytes(bytes)?;
        meta.pdfSha256 = Some(inspection.pdfSha256.clone());
        meta.pageCount = Some(inspection.pageCount);

        match options.ocrMode {
            OcrMode::None => {
                if meta.status == "metadataOnly" {
                    meta.status = "pdfAttached".to_owned();
                }
            }
            OcrMode::TextLayer => {
                let md = extractPdfTextLayerMarkdown(bytes, Some(&meta.title))?;
                let rel = format!("literature/{}/fulltext.md", meta.paperSlug);
                writeWorkspaceText(&root, clientId, &rel, &md, WriteMode::Atomic, None)?;
                meta.ocrMode = "textLayer".to_owned();
                meta.status = "ready".to_owned();
                processedPages = inspection.pageCount;
                fulltextRelPath = Some(rel);
            }
            OcrMode::System => {
                let prevStatus = meta.status.clone();
                meta.status = "processing".to_owned();
                meta.updatedAt = nowIsoUtc();
                writePaperMeta(&root, clientId, &meta)?;

                let startPage = options.startPage.unwrap_or(1).max(1).min(inspection.pageCount);
                let endPage = options
                    .endPage
                    .unwrap_or(inspection.pageCount)
                    .max(startPage)
                    .min(inspection.pageCount);
                let tempDir = TempDir::new()?;
                let tempPdf = tempDir.path().join("source.pdf");
                fs::write(&tempPdf, bytes)?;

                let res = crate::systemOcr::runSystemOcrPdf(
                    options.systemOcrBin.as_deref(),
                    &tempPdf,
                    Some(startPage),
                    Some(endPage),
                    options.ocrLanguage.as_deref(),
                    None,
                    cancel,
                )
                .await;
                let sysOut = match res {
                    Ok(v) => v,
                    Err(err) => {
                        meta.status = if prevStatus == "processing" {
                            "pdfAttached".to_owned()
                        } else {
                            prevStatus
                        };
                        meta.updatedAt = nowIsoUtc();
                        let _ = writePaperMeta(&root, clientId, &meta);
                        return Err(err);
                    }
                };
                let mut assembled = format!("# {}\n\n", meta.title);
                let totalTarget = endPage - startPage + 1;
                for (idx, page) in sysOut.pages.iter().enumerate() {
                    assembled.push_str(&format!("<!-- page: {} -->\n\n{}\n\n", page.page, page.text.trim()));
                    if let Some(cb) = &progress {
                        let snippet: String = page.text.trim().chars().take(320).collect();
                        cb(OcrProgressUpdate {
                            paperSlug: meta.paperSlug.clone(),
                            completedPages: (idx + 1) as u32,
                            totalPages: totalTarget,
                            latestPage: Some(page.page),
                            latestMarkdown: Some(snippet),
                        });
                    }
                }
                processedPages = sysOut.pages.len() as u32;
                let rel = format!("literature/{}/fulltext.md", meta.paperSlug);
                writeWorkspaceText(&root, clientId, &rel, &assembled, WriteMode::Atomic, None)?;
                meta.ocrMode = "system".to_owned();
                meta.status = "ready".to_owned();
                fulltextRelPath = Some(rel);
            }
            OcrMode::Vision => {
                let vision = visionClient.ok_or_else(|| {
                    ScienceError::unavailable("未配置多模态视觉客户端，无法执行视觉 OCR")
                })?;
                let modelId = options
                    .visionModelId
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| ScienceError::bad("视觉 OCR 必须指定 visionModelId"))?;

                let prevStatus = meta.status.clone();
                meta.status = "processing".to_owned();
                meta.updatedAt = nowIsoUtc();
                writePaperMeta(&root, clientId, &meta)?;

                let startPage = options.startPage.unwrap_or(1).max(1).min(inspection.pageCount);
                let endPage = options
                    .endPage
                    .unwrap_or(inspection.pageCount)
                    .max(startPage)
                    .min(inspection.pageCount);
                let cacheDirRel = format!(".coda/science/ocrCache/{}", inspection.pdfSha256);
                ensureWorkspaceDirs(&root, clientId, &[&cacheDirRel])?;

                let concurrency = options.concurrency.unwrap_or(defaultOcrConcurrency).clamp(1, 6);
                let totalTarget = endPage - startPage + 1;
                let mut pageTexts: Vec<(u32, String)> = Vec::new();
                let mut pendingPages: Vec<u32> = Vec::new();

                for p in startPage..=endPage {
                    let cacheRel = format!("{cacheDirRel}/page-{p:04}.md");
                    if !options.forceReocr
                        && let Ok(cached) = readWorkspaceText(&root, &cacheRel, maxWorkspaceReadBytes)
                        && !cached.trim().is_empty()
                    {
                        cachedPagesReused += 1;
                        let snippet: String = cached.trim().chars().take(320).collect();
                        if let Some(cb) = &progress {
                            cb(OcrProgressUpdate {
                                paperSlug: meta.paperSlug.clone(),
                                completedPages: cachedPagesReused,
                                totalPages: totalTarget,
                                latestPage: Some(p),
                                latestMarkdown: Some(snippet),
                            });
                        }
                        pageTexts.push((p, cached));
                        continue;
                    }
                    pendingPages.push(p);
                }

                if !pendingPages.is_empty() {
                    let tempDir = TempDir::new()?;
                    let tempPdf = tempDir.path().join("source.pdf");
                    fs::write(&tempPdf, bytes)?;

                    let completedCounter = Arc::new(AtomicU32::new(cachedPagesReused));
                    let visionLoop: ScienceResult<()> = async {
                        let chunks: Vec<&[u32]> =
                            pendingPages.chunks(rasterBatchPages as usize).collect();
                        for batch in chunks {
                            if cancel.is_cancelled() {
                                return Err(ScienceError::cancelled());
                            }
                            let batchMin = *batch.first().unwrap_or(&startPage);
                            let batchMax = *batch.last().unwrap_or(&endPage);
                            let batchDir =
                                tempDir.path().join(format!("batch-{batchMin}-{batchMax}"));
                            fs::create_dir_all(&batchDir)?;
                            let rendered =
                                rasterizePdfBatch(&tempPdf, batchMin, batchMax, &batchDir, cancel)
                                    .await?;
                            let batchSet: HashSet<u32> = batch.iter().copied().collect();
                            let targets: Vec<(u32, Vec<u8>)> = rendered
                                .into_iter()
                                .filter(|(p, _)| batchSet.contains(p))
                                .collect();

                            let sem = Arc::new(Semaphore::new(concurrency));
                            let mut futs = FuturesUnordered::new();
                            for (pageNum, pngBytes) in targets {
                                let sem = Arc::clone(&sem);
                                let rootRef = &root;
                                let cacheRel = format!("{cacheDirRel}/page-{pageNum:04}.md");
                                let titleRef = meta.title.as_str();
                                let customPid = options.visionCustomProviderId.as_deref();
                                futs.push(async move {
                                    let _permit = sem
                                        .acquire()
                                        .await
                                        .map_err(|_| ScienceError::cancelled())?;
                                    if cancel.is_cancelled() {
                                        return Err(ScienceError::cancelled());
                                    }
                                    let b64 = base64Standard.encode(&pngBytes);
                                    let out = vision
                                        .transcribePage(VisionPageRequest {
                                            modelId,
                                            customProviderId: customPid,
                                            pageNumber: pageNum,
                                            totalPages: inspection.pageCount,
                                            pngBase64: &b64,
                                            systemPrompt: visionOcrSystemPrompt(),
                                            paperTitle: Some(titleRef),
                                            cancel,
                                        })
                                        .await?;
                                    let cleanMd = out.markdown.trim().to_owned();
                                    writeWorkspaceText(
                                        rootRef,
                                        clientId,
                                        &cacheRel,
                                        &cleanMd,
                                        WriteMode::Atomic,
                                        None,
                                    )?;
                                    Ok::<(u32, String), ScienceError>((pageNum, cleanMd))
                                });
                            }

                            while let Some(res) = futs.next().await {
                                let (p, text) = res?;
                                processedPages += 1;
                                let completedNow =
                                    completedCounter.fetch_add(1, Ordering::AcqRel) + 1;
                                if let Some(cb) = &progress {
                                    let snippet: String = text.trim().chars().take(320).collect();
                                    cb(OcrProgressUpdate {
                                        paperSlug: meta.paperSlug.clone(),
                                        completedPages: completedNow,
                                        totalPages: totalTarget,
                                        latestPage: Some(p),
                                        latestMarkdown: Some(snippet),
                                    });
                                }
                                pageTexts.push((p, text));
                            }
                        }
                        Ok(())
                    }
                    .await;

                    if let Err(err) = visionLoop {
                        meta.status = if prevStatus == "processing" {
                            "pdfAttached".to_owned()
                        } else {
                            prevStatus
                        };
                        meta.updatedAt = nowIsoUtc();
                        let _ = writePaperMeta(&root, clientId, &meta);
                        return Err(err);
                    }
                }

                pageTexts.sort_by_key(|(p, _)| *p);
                let mut assembled = format!("# {}\n\n", meta.title);
                for (p, text) in pageTexts {
                    assembled.push_str(&format!("<!-- page: {p} -->\n\n{}\n\n", text.trim()));
                }
                let rel = format!("literature/{}/fulltext.md", meta.paperSlug);
                writeWorkspaceText(&root, clientId, &rel, &assembled, WriteMode::Atomic, None)?;
                meta.ocrMode = "vision".to_owned();
                meta.status = "ready".to_owned();
                fulltextRelPath = Some(rel);
            }
        }
    } else if let (Some(pmcid), Some(ob)) = (meta.pmcid.as_deref(), outbound)
        && options.ocrMode != OcrMode::None
        && let Ok(xmlMd) = fetchEuropePmcFullTextMarkdown(ob, pmcid, cancel).await
        && !xmlMd.trim().is_empty()
    {
        let content = format!("<!-- page: 1 -->\n\n{}\n", xmlMd.trim());
        let rel = format!("literature/{}/fulltext.md", meta.paperSlug);
        writeWorkspaceText(&root, clientId, &rel, &content, WriteMode::Atomic, None)?;
        meta.ocrMode = "textLayer".to_owned();
        meta.status = "ready".to_owned();
        fulltextRelPath = Some(rel);
    } else if let Some(abs) = meta.abstractText.as_deref()
        && options.ocrMode != OcrMode::None
    {
        let absPath = resolveSafeWorkspacePath(
            &root,
            &format!("literature/{}/fulltext.md", meta.paperSlug),
            true,
        )?;
        if !absPath.exists() {
            let content = format!(
                "# {}\n\n<!-- page: 1 -->\n\n## Abstract\n\n{}\n\n_(注：当前尚未获取开放获取 PDF 全文，可通过 Zotero 或本地 PDF 补充后升级全篇 OCR 转写)_\n",
                meta.title,
                abs.trim()
            );
            let rel = format!("literature/{}/fulltext.md", meta.paperSlug);
            writeWorkspaceText(&root, clientId, &rel, &content, WriteMode::Atomic, None)?;
            meta.ocrMode = "none".to_owned();
            meta.status = "metadataOnly".to_owned();
            fulltextRelPath = Some(rel);
        }
    }

    meta.updatedAt = nowIsoUtc();
    writePaperMeta(&root, clientId, &meta)?;
    let _ = syncReferencesBib(&root, clientId)?;
    let idxStats = syncWorkspaceIndex(&root)?;

    Ok(ImportPaperResult {
        meta,
        fulltextRelPath,
        cachedPagesReused,
        processedPages,
        totalChunksIndexed: idxStats.totalChunks,
    })
}
