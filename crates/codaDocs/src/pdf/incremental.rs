//! PDF 增量保存与内存增量编辑引擎（`docs/codaDocsPdfDesign.md` §4.1、`CDP-D4`、`CDP-D6`）。
//!
//! - 基于 `lopdf 0.45` `IncrementalDocument`：原文件前段字节一字不改，新对象从原最大对象号之后编号，
//!   自动按原文档 xref 形态追加 XRef 表或 XRef 流（带 `/Prev`）；
//! - 加密 PDF 自动使用 `lopdf` 原 `EncryptionState`（RC4 / AES-128 / AES-256）重加密新增对象并恢复 `/Encrypt`，
//!   无法增量加密时返回 `409 LOSSY_ROUNDTRIP_BLOCKED` 引导主人确认另存为未加密副本；
//! - 经 `TailCaptureWriter` 零拷贝跳过原文件前缀，仅捕获数 KB 增量尾段供 `WriteMode::Append` 落盘。

use crate::{
    error::DocError,
    pdf::{
        annot::{
            AnnotAddParams, addAnnotationToIncremental, deleteAnnotationInIncremental,
            updateAnnotationInIncremental,
        },
        form::applyFormFillToIncremental,
        pageOps::{
            PdfOp, applyMetaUpdateIncremental, applyOutlineUpdateIncremental,
            applyPageDeleteLogical, applyPageReorderIncremental, applyPageRotateIncremental,
            applyWatermarkIncremental,
        },
    },
    text::{HarfRustShaper, SystemFontProvider},
};
use lopdf::{Document, IncrementalDocument};
use serde_json::json;
use std::io::{self, Write};

/// 单次增量构建产出：既包含供 `WriteMode::Append` 落盘的纯尾段字节，也包含供 `hayro` 实时重载的完整内存视图。
#[derive(Debug, Clone)]
pub struct IncrementalBuildOutput {
    pub appendTailBytes: Vec<u8>,
    pub fullPreviewBytes: Vec<u8>,
    pub affected: Vec<String>,
}

/// 跳过原 PDF 前缀字节，仅捕获增量更新尾段（避免对 80 MB 原件做无意义整份拷贝）。
struct TailCaptureWriter {
    skipRemaining: usize,
    tail: Vec<u8>,
}

impl Write for TailCaptureWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.skipRemaining >= buf.len() {
            self.skipRemaining -= buf.len();
        } else {
            self.tail.extend_from_slice(&buf[self.skipRemaining..]);
            self.skipRemaining = 0;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 加载并解密源 PDF（使用 `LoadOptions::with_password` 正确解包加密 `/ObjStm`；加密 PDF 若 `lopdf` 无法支持增量重加密，返回 `409 LOSSY_ROUNDTRIP_BLOCKED`）。
pub fn loadLopdfForIncremental(baseBytes: &[u8], password: &str) -> Result<Document, DocError> {
    let mut doc = Document::load_mem_with_options(
        baseBytes,
        lopdf::LoadOptions::with_password(password),
    )
    .map_err(|err| match err {
        lopdf::Error::InvalidPassword
        | lopdf::Error::Decryption(_)
        | lopdf::Error::Unimplemented(_) => DocError::new(
            409,
            "LOSSY_ROUNDTRIP_BLOCKED",
            "当前加密 PDF 暂不支持保留原加密增量写回，请确认后另存为未加密副本",
        )
        .withData(json!({
            "reason": "ENCRYPTED_INCREMENTAL_UNSUPPORTED",
            "suggestSaveAsUnencrypted": true,
            "blockers": ["加密 PDF 增量重加密不受当前安全处理器支持，需另存为未加密副本"]
        })),
        _ => DocError::new(400, "MALFORMED", "PDF 文件结构无法加载，不能执行增量编辑"),
    })?;
    if doc.is_encrypted() {
        let decryptRes = doc.decrypt(password);
        if decryptRes.is_err() {
            return Err(DocError::new(
                409,
                "LOSSY_ROUNDTRIP_BLOCKED",
                "当前加密 PDF 暂不支持保留原加密增量写回，请确认后另存为未加密副本",
            )
            .withData(json!({
                "reason": "ENCRYPTED_INCREMENTAL_UNSUPPORTED",
                "suggestSaveAsUnencrypted": true,
                "blockers": ["加密 PDF 增量重加密不受当前安全处理器支持，需另存为未加密副本"]
            })));
        }
    }
    if let Some(ref encState) = doc.encryption_state
        && encState.encrypt_object_id().is_none()
    {
        return Err(DocError::new(
            409,
            "LOSSY_ROUNDTRIP_BLOCKED",
            "当前加密 PDF 缺少 /Encrypt 间接对象引用，无法保留原加密增量保存，请确认另存为未加密副本",
        )
        .withData(json!({
            "reason": "ENCRYPTED_INCREMENTAL_UNSUPPORTED",
            "suggestSaveAsUnencrypted": true,
            "blockers": ["加密 PDF 缺少 /Encrypt 间接对象引用，需另存为未加密副本"]
        })));
    }
    Ok(doc)
}

/// 将有序的 `PdfOp` 序列增量应用到 `baseBytes` 上，返回纯追加尾段字节与完整预览字节。
pub fn applyPdfOpsIncremental(
    baseBytes: &[u8],
    password: &str,
    ops: &[PdfOp],
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
) -> Result<IncrementalBuildOutput, DocError> {
    if ops.is_empty() {
        return Ok(IncrementalBuildOutput {
            appendTailBytes: Vec::new(),
            fullPreviewBytes: baseBytes.to_vec(),
            affected: Vec::new(),
        });
    }

    let prevDoc = loadLopdfForIncremental(baseBytes, password)?;
    let mut inc = IncrementalDocument::create_from(baseBytes.to_vec(), prevDoc);
    let mut affected = Vec::new();

    for op in ops {
        let partAffected = applySinglePdfOp(&mut inc, op, fontProvider, shaper)?;
        for a in partAffected {
            if !affected.contains(&a) {
                affected.push(a);
            }
        }
    }

    let mut tailWriter = TailCaptureWriter {
        skipRemaining: baseBytes.len(),
        tail: Vec::with_capacity(4096),
    };
    inc.save_to(&mut tailWriter).map_err(|err| {
        if err.kind() == io::ErrorKind::Unsupported {
            DocError::new(
                409,
                "LOSSY_ROUNDTRIP_BLOCKED",
                "该加密 PDF 无法按原加密参数执行增量写回，请确认后另存为未加密副本",
            )
            .withData(json!({
                "reason": "ENCRYPTED_INCREMENTAL_UNSUPPORTED",
                "suggestSaveAsUnencrypted": true,
                "blockers": ["加密 PDF 增量写回受限，需另存为未加密副本"]
            }))
        } else {
            DocError::bad(format!("生成 PDF 增量更新尾段失败：{err}"))
        }
    })?;

    let mut fullPreviewBytes = Vec::with_capacity(baseBytes.len() + tailWriter.tail.len());
    fullPreviewBytes.extend_from_slice(baseBytes);
    fullPreviewBytes.extend_from_slice(&tailWriter.tail);

    Ok(IncrementalBuildOutput {
        appendTailBytes: tailWriter.tail,
        fullPreviewBytes,
        affected,
    })
}

fn applySinglePdfOp(
    inc: &mut IncrementalDocument,
    op: &PdfOp,
    fontProvider: &SystemFontProvider,
    shaper: &HarfRustShaper,
) -> Result<Vec<String>, DocError> {
    match op {
        PdfOp::AnnotAdd {
            page,
            kind,
            rect,
            quads,
            points,
            color,
            opacity,
            content,
            author,
            fontSizePt,
            borderWidth,
            imageBase64,
        } => {
            let params = AnnotAddParams {
                page: *page,
                kind: *kind,
                rect: rect.as_ref(),
                quads,
                points,
                color: *color,
                opacity: *opacity,
                content: content.as_deref(),
                author: author.as_deref(),
                fontSizePt: *fontSizePt,
                borderWidth: *borderWidth,
                imageBase64: imageBase64.as_deref(),
            };
            let (_id, aff) = addAnnotationToIncremental(inc, &params, fontProvider, shaper)?;
            Ok(aff)
        }
        PdfOp::AnnotUpdate {
            page,
            annotId,
            patch,
        } => updateAnnotationInIncremental(inc, *page, annotId, patch, fontProvider, shaper),
        PdfOp::AnnotDelete { page, annotId } => deleteAnnotationInIncremental(inc, *page, annotId),
        PdfOp::FormFill { fields, flatten } => {
            applyFormFillToIncremental(inc, fields, *flatten, fontProvider, shaper)
        }
        PdfOp::PageRotate {
            pages,
            deltaDegrees,
        } => applyPageRotateIncremental(inc, pages, *deltaDegrees),
        PdfOp::PageReorder { newOrder } => applyPageReorderIncremental(inc, newOrder),
        PdfOp::PageDelete { pages, .. } => applyPageDeleteLogical(inc, pages),
        PdfOp::Watermark {
            text,
            imageBase64,
            opacity,
            angle,
            fontSizePt,
            color,
            pages,
        } => applyWatermarkIncremental(
            inc,
            text.as_deref(),
            imageBase64.as_deref(),
            opacity.unwrap_or(0.22),
            angle.unwrap_or(45.0),
            fontSizePt.unwrap_or(42.0),
            color.unwrap_or([0.45, 0.48, 0.55]),
            pages,
            fontProvider,
            shaper,
        ),
        PdfOp::OutlineUpdate { items } => applyOutlineUpdateIncremental(inc, items),
        PdfOp::MetaUpdate {
            title,
            author,
            subject,
            keywords,
            creator,
        } => applyMetaUpdateIncremental(
            inc,
            title.as_deref(),
            author.as_deref(),
            subject.as_deref(),
            keywords.as_deref(),
            creator.as_deref(),
        ),
    }
}
