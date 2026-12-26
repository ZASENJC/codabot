//! 平台系统级离线 OCR 封装（当前已接入 macOS 13.0+ Vision 实况文本 + PDFKit 辅助程序，
//! 其余平台优雅回退并预留 Windows.Media.Ocr 同构扩展口）。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    error::{ScienceError, ScienceResult},
    process::{applySanitizedBaseEnv, maxProcessOutputBytes, runSupervisedProcess},
};
pub use coda_core::systemOcr::{
    SystemOcrStatus, currentPlatformName, normalizeOcrLanguage, probeSystemOcr,
    resolveSystemOcrBinary,
};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    process::Command,
    time::Duration,
};
use tokio_util::sync::CancellationToken;

const ocrProcessTimeout: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemOcrPage {
    pub page: u32,
    pub text: String,
    pub confidence: f64,
    pub lineCount: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imageFile: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemOcrPdfResult {
    pub pageCount: u32,
    pub language: String,
    pub pages: Vec<SystemOcrPage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemOcrImageResult {
    pub language: String,
    pub text: String,
    pub confidence: f64,
    pub lineCount: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPdfOutput {
    ok: bool,
    #[serde(default)]
    pageCount: u32,
    #[serde(default)]
    language: String,
    #[serde(default)]
    pages: Vec<SystemOcrPage>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawImageOutput {
    ok: bool,
    #[serde(default)]
    language: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    confidence: f64,
    #[serde(default)]
    lineCount: u32,
    #[serde(default)]
    error: Option<String>,
}

fn systemOcrUnavailableMessage(forPdf: bool) -> &'static str {
    if cfg!(target_os = "linux") {
        if forPdf {
            "当前系统不支持离线系统级 OCR（仅 macOS 可用），请切换多模态视觉模型或使用本地文本提取"
        } else {
            "当前系统不支持离线系统级 OCR（仅 macOS 可用），请切换多模态视觉模型"
        }
    } else if forPdf {
        "当前环境不可用 macOS 系统级 OCR 辅助程序，请切换多模态模型或重新构建桌面应用"
    } else {
        "当前环境不可用 macOS 系统级 OCR 辅助程序"
    }
}

pub async fn runSystemOcrPdf(
    binaryHint: Option<&Path>,
    pdfPath: &Path,
    startPage: Option<u32>,
    endPage: Option<u32>,
    language: Option<&str>,
    renderDir: Option<&Path>,
    cancel: &CancellationToken,
) -> ScienceResult<SystemOcrPdfResult> {
    let binary = resolveSystemOcrBinary(binaryHint).ok_or_else(|| {
        ScienceError::new(
            503,
            "SYSTEM_OCR_UNAVAILABLE",
            systemOcrUnavailableMessage(true),
        )
    })?;
    let lang = normalizeOcrLanguage(language);
    let mut cmd = Command::new(&binary);
    cmd.arg("--pdf").arg(pdfPath).arg("--lang").arg(&lang);
    if let Some(s) = startPage {
        cmd.arg("--start").arg(s.to_string());
    }
    if let Some(e) = endPage {
        cmd.arg("--end").arg(e.to_string());
    }
    if let Some(dir) = renderDir {
        cmd.arg("--renderDir").arg(dir);
    }
    applySanitizedBaseEnv(&mut cmd);

    let out = runSupervisedProcess(cmd, ocrProcessTimeout, maxProcessOutputBytes, cancel).await?;
    let parsed: RawPdfOutput = serde_json::from_str(&out.stdout).map_err(|err| {
        ScienceError::internal(format!("解析系统 OCR PDF 输出失败：{err}"))
    })?;
    if !parsed.ok {
        return Err(ScienceError::internal(
            parsed
                .error
                .unwrap_or_else(|| "系统级 PDF OCR 识别失败".to_owned()),
        ));
    }
    Ok(SystemOcrPdfResult {
        pageCount: parsed.pageCount,
        language: parsed.language,
        pages: parsed.pages,
    })
}

pub async fn runSystemOcrImage(
    binaryHint: Option<&Path>,
    imagePath: &Path,
    language: Option<&str>,
    cancel: &CancellationToken,
) -> ScienceResult<SystemOcrImageResult> {
    let binary = resolveSystemOcrBinary(binaryHint).ok_or_else(|| {
        ScienceError::new(
            503,
            "SYSTEM_OCR_UNAVAILABLE",
            systemOcrUnavailableMessage(false),
        )
    })?;
    let lang = normalizeOcrLanguage(language);
    let mut cmd = Command::new(&binary);
    cmd.arg("--image").arg(imagePath).arg("--lang").arg(&lang);
    applySanitizedBaseEnv(&mut cmd);

    let out = runSupervisedProcess(cmd, ocrProcessTimeout, maxProcessOutputBytes, cancel).await?;
    let parsed: RawImageOutput = serde_json::from_str(&out.stdout).map_err(|err| {
        ScienceError::internal(format!("解析系统 OCR 图片输出失败：{err}"))
    })?;
    if !parsed.ok {
        return Err(ScienceError::internal(
            parsed
                .error
                .unwrap_or_else(|| "系统级图片 OCR 识别失败".to_owned()),
        ));
    }
    Ok(SystemOcrImageResult {
        language: parsed.language,
        text: parsed.text,
        confidence: parsed.confidence,
        lineCount: parsed.lineCount,
    })
}
