//! 平台系统级离线 OCR 封装（当前已接入 macOS 13.0+ Vision 实况文本 + PDFKit 辅助程序，
//! 其余平台优雅回退并预留 Windows.Media.Ocr 同构扩展口）。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    error::{ScienceError, ScienceResult},
    process::{applySanitizedBaseEnv, maxProcessOutputBytes, runSupervisedProcess},
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use tokio_util::sync::CancellationToken;

const probeTimeout: Duration = Duration::from_secs(15);
const ocrProcessTimeout: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemOcrStatus {
    pub supported: bool,
    pub engine: String,
    pub platform: String,
    pub label: String,
    pub languages: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binaryPath: Option<String>,
}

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
struct RawStatusOutput {
    supported: bool,
    #[serde(default)]
    engine: String,
    #[serde(default)]
    platform: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    languages: Vec<String>,
    #[serde(default)]
    error: Option<String>,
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

fn isExecutableFile(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

pub fn currentPlatformName() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        std::env::consts::OS
    }
}

pub fn normalizeOcrLanguage(raw: Option<&str>) -> String {
    let trimmed = raw.map(str::trim).unwrap_or("");
    if trimmed.is_empty() {
        return "auto".to_owned();
    }
    match trimmed {
        "auto" | "zh-Hans" | "zh-Hant" | "en-US" | "ja-JP" | "ko-KR" | "fr-FR" | "ru-RU" => {
            trimmed.to_owned()
        }
        "zh" | "zh-CN" => "zh-Hans".to_owned(),
        "zh-TW" | "zh-HK" => "zh-Hant".to_owned(),
        "en" => "en-US".to_owned(),
        "ja" => "ja-JP".to_owned(),
        "ko" => "ko-KR".to_owned(),
        "fr" => "fr-FR".to_owned(),
        "ru" => "ru-RU".to_owned(),
        _ => "auto".to_owned(),
    }
}

/// 解析本机系统 OCR 辅助程序路径（只从宿主受信资产目录或包内资源查找，不接受页面任意路径）。
pub fn resolveSystemOcrBinary(hint: Option<&Path>) -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(h) = hint {
        if isExecutableFile(h) {
            return Some(h.to_path_buf());
        }
        candidates.push(h.join("systemOcr"));
        candidates.push(h.join("desktop/native/systemOcr"));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(macosDir) = exe.parent()
        && let Some(contentsDir) = macosDir.parent()
    {
        candidates.push(contentsDir.join("Resources/app/systemOcr"));
    }
    candidates.into_iter().find(|cand| isExecutableFile(cand))
}

pub async fn probeSystemOcr(hint: Option<&Path>) -> SystemOcrStatus {
    let platform = currentPlatformName().to_owned();
    if !cfg!(target_os = "macos") {
        return SystemOcrStatus {
            supported: false,
            engine: "unsupported".to_owned(),
            platform,
            label: "系统 OCR".to_owned(),
            languages: vec!["auto".to_owned()],
            reason: Some("当前平台暂未接入系统级 OCR，可使用多模态大模型 OCR。".to_owned()),
            binaryPath: None,
        };
    }
    let Some(binary) = resolveSystemOcrBinary(hint) else {
        return SystemOcrStatus {
            supported: false,
            engine: "macosVision".to_owned(),
            platform,
            label: "macOS 实况文本 (Vision)".to_owned(),
            languages: vec!["auto".to_owned()],
            reason: Some(
                "未找到内置 systemOcr 辅助程序（开发模式请先执行构建生成 build/desktop/native/systemOcr）。"
                    .to_owned(),
            ),
            binaryPath: None,
        };
    };

    let mut cmd = Command::new(&binary);
    cmd.arg("--status");
    applySanitizedBaseEnv(&mut cmd);
    let cancel = CancellationToken::new();
    match runSupervisedProcess(cmd, probeTimeout, maxProcessOutputBytes, &cancel).await {
        Ok(out) => match serde_json::from_str::<RawStatusOutput>(&out.stdout) {
            Ok(parsed) => SystemOcrStatus {
                supported: parsed.supported,
                engine: if parsed.engine.is_empty() {
                    "macosVision".to_owned()
                } else {
                    parsed.engine
                },
                platform: if parsed.platform.is_empty() {
                    platform
                } else {
                    parsed.platform
                },
                label: if parsed.label.is_empty() {
                    "macOS 实况文本 (Vision)".to_owned()
                } else {
                    parsed.label
                },
                languages: if parsed.languages.is_empty() {
                    vec!["auto".to_owned(), "zh-Hans".to_owned(), "en-US".to_owned()]
                } else {
                    parsed.languages
                },
                reason: parsed.error,
                binaryPath: Some(binary.to_string_lossy().to_string()),
            },
            Err(_) => SystemOcrStatus {
                supported: false,
                engine: "macosVision".to_owned(),
                platform,
                label: "macOS 实况文本 (Vision)".to_owned(),
                languages: vec!["auto".to_owned()],
                reason: Some("无法解析系统 OCR 探针输出。".to_owned()),
                binaryPath: Some(binary.to_string_lossy().to_string()),
            },
        },
        Err(err) => SystemOcrStatus {
            supported: false,
            engine: "macosVision".to_owned(),
            platform,
            label: "macOS 实况文本 (Vision)".to_owned(),
            languages: vec!["auto".to_owned()],
            reason: Some(format!("探测系统 OCR 引擎失败：{}", err.message)),
            binaryPath: Some(binary.to_string_lossy().to_string()),
        },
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
            "当前环境不可用 macOS 系统级 OCR 辅助程序，请切换多模态模型或重新构建桌面应用",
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
            "当前环境不可用 macOS 系统级 OCR 辅助程序",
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
