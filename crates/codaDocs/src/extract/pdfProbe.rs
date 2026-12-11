//! Science PDF 检测、逐页文本层与 DOI 线索抽取（统一在隔离抽取子进程内执行）。

use crate::error::DocError;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

/// Science PDF 探测允许的最大单文件大小（150 MiB，对齐 `coda-science`）。
pub const maxPdfProbeInputBytes: usize = 150 * 1024 * 1024;
/// 逐页文本层抽取的最大输出上限（16 MiB）。
pub const maxPdfTextLayerOutputBytes: usize = 16 * 1024 * 1024;
/// DOI 线索文本的最大输出上限（512 KiB）。
pub const maxPdfDoiTextBytes: usize = 512 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdfBookmark {
    pub level: usize,
    pub title: String,
    pub page: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdfInspection {
    pub pageCount: u32,
    pub pdfSha256: String,
    pub isScanned: bool,
    pub pagesNeedingOcr: Vec<u32>,
    pub bookmarks: Vec<PdfBookmark>,
}

#[cfg(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
))]
fn validatePdfHeader(pdfBytes: &[u8]) -> Result<(), DocError> {
    if pdfBytes.is_empty() || pdfBytes.len() > maxPdfProbeInputBytes {
        return Err(DocError::tooLarge("PDF 文件大小无效或超过 150 MiB 上限"));
    }
    if !pdfBytes[..pdfBytes.len().min(1024)]
        .windows(5)
        .any(|w| w == b"%PDF-")
    {
        return Err(DocError::bad("输入文件不是有效的 PDF 文档"));
    }
    Ok(())
}

#[cfg(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
))]
pub(crate) mod workerOps {
    use super::*;
    use sha2::{Digest, Sha256};

    fn sha256Hex(bytes: &[u8]) -> String {
        let digest = Sha256::digest(bytes);
        let mut hex = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write as _;
            let _ = write!(&mut hex, "{b:02x}");
        }
        hex
    }

    pub(crate) fn inspectPdfInWorker(pdfBytes: &[u8]) -> Result<Vec<u8>, DocError> {
        validatePdfHeader(pdfBytes)?;
        let pdfSha256 = sha256Hex(pdfBytes);
        let doc = lopdf::Document::load_mem(pdfBytes)
            .map_err(|err| DocError::bad(format!("无法读取 PDF 结构：{err}")))?;
        let pageCount = u32::try_from(doc.get_pages().len()).unwrap_or(0);
        if pageCount == 0 {
            return Err(DocError::bad("PDF 文档页数为 0"));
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

        let inspection = PdfInspection {
            pageCount,
            pdfSha256,
            isScanned,
            pagesNeedingOcr,
            bookmarks,
        };
        serde_json::to_vec(&inspection)
            .map_err(|_| DocError::bad("序列化 PDF 探测结果失败"))
    }

    pub(crate) fn extractPdfTextLayerInWorker(
        pdfBytes: &[u8],
        titleHint: Option<&str>,
    ) -> Result<Vec<u8>, DocError> {
        validatePdfHeader(pdfBytes)?;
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
                if out.len() > maxPdfTextLayerOutputBytes {
                    return Err(DocError::tooLarge("PDF 文本层超过安全长度上限"));
                }
            }
            if anyText {
                return Ok(out.into_bytes());
            }
        }

        let md = anydoc::to_markdown_bytes(pdfBytes, anydoc::Format::Pdf)
            .map_err(|err| DocError::bad(format!("PDF 文本层抽取失败：{err}")))?;
        let mut out = String::new();
        if let Some(title) = titleHint.map(str::trim).filter(|s| !s.is_empty()) {
            out.push_str("# ");
            out.push_str(title);
            out.push_str("\n\n");
        }
        out.push_str("<!-- page: 1 -->\n\n");
        out.push_str(md.trim());
        out.push('\n');
        if out.len() > maxPdfTextLayerOutputBytes {
            return Err(DocError::tooLarge("PDF 文本层超过安全长度上限"));
        }
        Ok(out.into_bytes())
    }

    fn pushBoundedClue(buf: &mut String, piece: &str) {
        let trimmed = piece.trim();
        if trimmed.is_empty() || buf.len() >= maxPdfDoiTextBytes {
            return;
        }
        if !buf.is_empty() {
            buf.push('\n');
        }
        let remain = maxPdfDoiTextBytes.saturating_sub(buf.len());
        if trimmed.len() <= remain {
            buf.push_str(trimmed);
        } else {
            let mut end = remain;
            while end > 0 && !trimmed.is_char_boundary(end) {
                end -= 1;
            }
            buf.push_str(&trimmed[..end]);
        }
    }

    fn decodePdfString(obj: &lopdf::Object) -> Option<String> {
        match obj {
            lopdf::Object::String(bytes, _) => {
                if bytes.starts_with(&[0xFE, 0xFF]) {
                    let (decoded, _, _) = encoding_rs::UTF_16BE.decode(&bytes[2..]);
                    Some(decoded.into_owned())
                } else if bytes.starts_with(&[0xFF, 0xFE]) {
                    let (decoded, _, _) = encoding_rs::UTF_16LE.decode(&bytes[2..]);
                    Some(decoded.into_owned())
                } else {
                    Some(String::from_utf8_lossy(bytes).into_owned())
                }
            }
            lopdf::Object::Name(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
            _ => None,
        }
    }

    /// 抽取 PDF 元数据字典与前 3 页文本，供上层提取 DOI 线索。
    pub(crate) fn probePdfDoiTextInWorker(pdfBytes: &[u8]) -> Result<Vec<u8>, DocError> {
        validatePdfHeader(pdfBytes)?;
        let mut combined = String::new();

        if let Ok(pages) = pdf_inspector::extract_pages_markdown_mem(pdfBytes, Some(&[0, 1, 2])) {
            for p in pages.pages {
                pushBoundedClue(&mut combined, &p.markdown);
            }
        }

        if let Ok(doc) = lopdf::Document::load_mem(pdfBytes) {
            if let Ok(infoRef) = doc.trailer.get(b"Info")
                && let Some(infoDict) = match infoRef {
                    lopdf::Object::Reference(id) => doc.get_dictionary(*id).ok(),
                    lopdf::Object::Dictionary(dict) => Some(dict),
                    _ => None,
                }
            {
                for key in [
                    b"DOI".as_slice(),
                    b"doi".as_slice(),
                    b"WPS-ARTICLEDOI".as_slice(),
                    b"Subject".as_slice(),
                    b"Keywords".as_slice(),
                    b"Title".as_slice(),
                ] {
                    if let Ok(val) = infoDict.get(key)
                        && let Some(text) = decodePdfString(val)
                    {
                        pushBoundedClue(&mut combined, &text);
                    }
                }
            }
            let pageNums: Vec<u32> = doc.get_pages().keys().copied().take(3).collect();
            if let Ok(text) = doc.extract_text(&pageNums) {
                pushBoundedClue(&mut combined, &text);
            }
        }

        Ok(combined.into_bytes())
    }
}

#[cfg(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
))]
pub async fn inspectPdf(
    pdfBytes: Vec<u8>,
    cancel: Option<&CancellationToken>,
) -> Result<PdfInspection, DocError> {
    validatePdfHeader(&pdfBytes)?;
    let raw = super::worker::runWorkerOpAsync(
        super::worker::WorkerOp::PdfInspect,
        0,
        "paper.pdf",
        pdfBytes,
        cancel,
    )
    .await?;
    serde_json::from_slice(&raw).map_err(|_| DocError::bad("解析 PDF 探测结果失败"))
}

#[cfg(not(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
)))]
pub async fn inspectPdf(
    _pdfBytes: Vec<u8>,
    _cancel: Option<&CancellationToken>,
) -> Result<PdfInspection, DocError> {
    Err(DocError::forbidden("当前平台不支持原生 PDF 解析"))
}

#[cfg(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
))]
pub fn inspectPdfBlocking(pdfBytes: Vec<u8>) -> Result<PdfInspection, DocError> {
    validatePdfHeader(&pdfBytes)?;
    let raw = super::worker::runWorkerOpBlocking(
        super::worker::WorkerOp::PdfInspect,
        0,
        "paper.pdf",
        pdfBytes,
    )?;
    serde_json::from_slice(&raw).map_err(|_| DocError::bad("解析 PDF 探测结果失败"))
}

#[cfg(not(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
)))]
pub fn inspectPdfBlocking(_pdfBytes: Vec<u8>) -> Result<PdfInspection, DocError> {
    Err(DocError::forbidden("当前平台不支持原生 PDF 解析"))
}

#[cfg(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
))]
pub async fn extractPdfTextLayer(
    pdfBytes: Vec<u8>,
    titleHint: Option<&str>,
    cancel: Option<&CancellationToken>,
) -> Result<String, DocError> {
    validatePdfHeader(&pdfBytes)?;
    let raw = super::worker::runWorkerOpAsync(
        super::worker::WorkerOp::PdfTextLayer,
        0,
        titleHint.unwrap_or(""),
        pdfBytes,
        cancel,
    )
    .await?;
    String::from_utf8(raw).map_err(|_| DocError::bad("PDF 文本层解析结果无效"))
}

#[cfg(not(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
)))]
pub async fn extractPdfTextLayer(
    _pdfBytes: Vec<u8>,
    _titleHint: Option<&str>,
    _cancel: Option<&CancellationToken>,
) -> Result<String, DocError> {
    Err(DocError::forbidden("当前平台不支持原生 PDF 文本抽取"))
}

#[cfg(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
))]
pub fn extractPdfTextLayerBlocking(
    pdfBytes: Vec<u8>,
    titleHint: Option<&str>,
) -> Result<String, DocError> {
    validatePdfHeader(&pdfBytes)?;
    let raw = super::worker::runWorkerOpBlocking(
        super::worker::WorkerOp::PdfTextLayer,
        0,
        titleHint.unwrap_or(""),
        pdfBytes,
    )?;
    String::from_utf8(raw).map_err(|_| DocError::bad("PDF 文本层解析结果无效"))
}

#[cfg(not(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
)))]
pub fn extractPdfTextLayerBlocking(
    _pdfBytes: Vec<u8>,
    _titleHint: Option<&str>,
) -> Result<String, DocError> {
    Err(DocError::forbidden("当前平台不支持原生 PDF 文本抽取"))
}

#[cfg(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
))]
pub async fn probePdfDoiText(
    pdfBytes: Vec<u8>,
    cancel: Option<&CancellationToken>,
) -> Result<Option<String>, DocError> {
    if validatePdfHeader(&pdfBytes).is_err() {
        return Ok(None);
    }
    let raw = super::worker::runWorkerOpAsync(
        super::worker::WorkerOp::PdfDoiProbe,
        0,
        "paper.pdf",
        pdfBytes,
        cancel,
    )
    .await?;
    let text = String::from_utf8(raw).unwrap_or_default();
    Ok((!text.trim().is_empty()).then_some(text))
}

#[cfg(not(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
)))]
pub async fn probePdfDoiText(
    _pdfBytes: Vec<u8>,
    _cancel: Option<&CancellationToken>,
) -> Result<Option<String>, DocError> {
    Ok(None)
}

#[cfg(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
))]
pub fn probePdfDoiTextBlocking(pdfBytes: Vec<u8>) -> Result<Option<String>, DocError> {
    if validatePdfHeader(&pdfBytes).is_err() {
        return Ok(None);
    }
    let raw = super::worker::runWorkerOpBlocking(
        super::worker::WorkerOp::PdfDoiProbe,
        0,
        "paper.pdf",
        pdfBytes,
    )?;
    let text = String::from_utf8(raw).unwrap_or_default();
    Ok((!text.trim().is_empty()).then_some(text))
}

#[cfg(not(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
)))]
pub fn probePdfDoiTextBlocking(_pdfBytes: Vec<u8>) -> Result<Option<String>, DocError> {
    Ok(None)
}
