//! 二进制文档与纯文本参考的文字抽取模块。
//!
//! 对齐 `packages/contracts/src/documentFormats.ts` 与旧 Bun 版 `apps/desktop/server/src/utils/documents.ts`：
//! - 支持 21 个文档扩展名（DOC/DOCX/DOCM、XLS/XLSX/XLSM/XLSB、PPT/PPS/POT/PPTX/PPTM/PPSX/PPSM、
//!   ODT/ODS/ODP、RTF、EPUB、CSV、PDF）与全部受支持纯文本/代码格式；
//! - ZIP 容器解析前先扫描中央目录（防 zip 炸弹与加密包直拒），再经纯 Rust `anydoc` 转 GFM Markdown；
//! - 解析放在 `spawn_blocking` 中执行，受进程内并发信号量、单文档超时与 `catch_unwind` 隔离，
//!   同时对输入与输出文本字节施加硬上限，避免崩溃、卡死或内存膨胀。
//!
//! ACT: `ai/generate` 暂不维护跨请求全局 LRU 缓存（旧版 128 份/32 MiB 缓存主要服务资产分页读取，
//! 单次生成按需抽取即可，避免在宿主进程常驻大文本缓冲；若后续资产读取复用本模块再按需增加）。
#![allow(non_snake_case, non_upper_case_globals)]

use anydoc::{ConvertError, Format};
use axum::http::StatusCode;
use regex::Regex;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;

/// 单个参考文件的输入字节上限（100 MB，与旧 Bun 版一致）。
pub const maxInputBytes: usize = 100 * 1024 * 1024;
/// 单个文档抽取后的 UTF-8 文本上限（4 MiB）。
pub const maxExtractedTextBytes: usize = 4 * 1024 * 1024;
/// 单次请求所有 `FILE` 参考累计抽取文本上限（8 MiB）。
pub const maxTotalExtractedTextBytes: usize = 8 * 1024 * 1024;

const maxZipEntries: usize = 10_000;
const maxZipEntryUncompressedBytes: u64 = 64 * 1024 * 1024;
const maxZipTotalUncompressedBytes: u64 = 256 * 1024 * 1024;
const extractTimeout: Duration = Duration::from_secs(30);
const maxConcurrentExtractions: usize = 4;

static extractGate: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(maxConcurrentExtractions)));

static textMimeRegex: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^text/[\w.+-]+$").expect("static regex"));
static structuredAppMimeRegex: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^application/(?:[\w.-]+\+(?:json|xml)|(?:x-)?(?:json|jsonc|json5|ndjson|xml|yaml|toml|javascript|typescript|sql|graphql|sh|shellscript|python|php|subrip))$",
    )
    .expect("static regex")
});

const textExtensions: &[&str] = &[
    "txt",
    "text",
    "log",
    "html",
    "htm",
    "xhtml",
    "md",
    "markdown",
    "mdx",
    "rst",
    "adoc",
    "json",
    "jsonc",
    "json5",
    "jsonl",
    "ndjson",
    "xml",
    "xsl",
    "xslt",
    "xsd",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "env",
    "properties",
    "js",
    "mjs",
    "cjs",
    "jsx",
    "ts",
    "mts",
    "cts",
    "tsx",
    "vue",
    "svelte",
    "astro",
    "css",
    "scss",
    "sass",
    "less",
    "py",
    "pyw",
    "java",
    "kt",
    "kts",
    "cs",
    "c",
    "h",
    "cpp",
    "cxx",
    "cc",
    "hpp",
    "go",
    "rs",
    "rb",
    "php",
    "swift",
    "m",
    "mm",
    "sh",
    "bash",
    "zsh",
    "ps1",
    "psm1",
    "bat",
    "cmd",
    "sql",
    "graphql",
    "gql",
    "proto",
    "lua",
    "r",
    "dart",
    "ipynb",
    "tex",
    "bib",
    "srt",
    "vtt",
    "tsv",
    "diff",
    "patch",
];

/// 参考文件类型分类结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// 经 `anydoc` 抽取文本的文档格式（含二进制文档与 CSV）。
    Document(Format),
    /// 受支持的纯文本/代码文件（UTF-8 或带 BOM 的 UTF-16）。
    PlainText,
}

/// 抽取失败时的状态码与面向用户的明确中文文案。
#[derive(Debug, Clone)]
pub struct ExtractError {
    pub status: StatusCode,
    pub message: String,
}

impl ExtractError {
    fn bad(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
        }
    }

    fn timeout(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::REQUEST_TIMEOUT,
            message: message.into(),
        }
    }

    fn docFailed(name: &str, reason: impl std::fmt::Display) -> Self {
        Self::bad(format!("读取文档 {name} 失败：{reason}"))
    }
}

fn baseFileName(name: &str) -> String {
    name.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn normalizeMime(mimeType: &str) -> String {
    mimeType
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

fn documentFormatByName(name: &str) -> Option<Format> {
    let base = baseFileName(name);
    let (_, ext) = base.rsplit_once('.')?;
    Format::from_extension(ext)
}

fn documentFormatByMime(mimeType: &str) -> Option<Format> {
    let norm = normalizeMime(mimeType);
    match norm.as_str() {
        "application/msword" => Some(Format::Doc),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        | "application/vnd.ms-word.document.macroenabled.12" => Some(Format::Docx),
        "application/vnd.ms-excel"
        | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        | "application/vnd.ms-excel.sheet.macroenabled.12"
        | "application/vnd.ms-excel.sheet.binary.macroenabled.12" => Some(Format::Excel),
        "application/vnd.ms-powerpoint" => Some(Format::Ppt),
        "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        | "application/vnd.ms-powerpoint.presentation.macroenabled.12"
        | "application/vnd.openxmlformats-officedocument.presentationml.slideshow"
        | "application/vnd.ms-powerpoint.slideshow.macroenabled.12" => Some(Format::Pptx),
        "application/vnd.oasis.opendocument.text" => Some(Format::Odt),
        "application/vnd.oasis.opendocument.spreadsheet" => Some(Format::Ods),
        "application/vnd.oasis.opendocument.presentation" => Some(Format::Odp),
        "application/rtf" | "text/rtf" => Some(Format::Rtf),
        "application/epub+zip" => Some(Format::Epub),
        "text/csv" | "application/csv" => Some(Format::Csv),
        "application/pdf" => Some(Format::Pdf),
        _ => None,
    }
}

fn isTextByName(name: &str) -> bool {
    let base = baseFileName(name);
    if matches!(
        base.as_str(),
        "readme"
            | "license"
            | "licence"
            | "notice"
            | "changelog"
            | "authors"
            | "copying"
            | "dockerfile"
            | "makefile"
            | "gemfile"
            | ".gitignore"
            | ".gitattributes"
            | ".editorconfig"
            | ".npmrc"
            | ".env"
    ) || base
        .strip_prefix(".env.")
        .is_some_and(|suffix| !suffix.is_empty())
    {
        return true;
    }
    if let Some((_, ext)) = base.rsplit_once('.') {
        return textExtensions.contains(&ext);
    }
    false
}

fn isTextByMime(mimeType: &str) -> bool {
    let raw = normalizeMime(mimeType);
    if raw.is_empty() {
        return false;
    }
    let normalized = match raw.as_str() {
        "application/javascript" | "application/x-javascript" => "text/javascript",
        "application/typescript" | "application/x-typescript" => "text/typescript",
        "application/python" | "application/x-python" => "text/x-python",
        "application/sh"
        | "application/x-sh"
        | "application/shellscript"
        | "application/x-shellscript" => "text/x-shellscript",
        "application/php" | "application/x-php" | "application/x-httpd-php" => "text/x-php",
        "text/xml" => "application/xml",
        "text/yaml" | "text/x-yaml" | "application/x-yaml" => "application/yaml",
        other => other,
    };
    textMimeRegex.is_match(normalized) || structuredAppMimeRegex.is_match(normalized)
}

/// 按旧 Bun 版 `documentFormats.ts` 与 `documents.ts` 一致的优先级分类参考文件。
pub fn classifyFile(name: &str, mimeType: &str) -> Option<FileKind> {
    if let Some(format) = documentFormatByName(name) {
        return Some(FileKind::Document(format));
    }
    if isTextByName(name) {
        return Some(FileKind::PlainText);
    }
    if let Some(format) = documentFormatByMime(mimeType) {
        return Some(FileKind::Document(format));
    }
    if isTextByMime(mimeType) {
        return Some(FileKind::PlainText);
    }
    None
}

/// 严格解码 UTF-8 或带 BOM 的 UTF-16LE/BE 纯文本，拒绝含 NUL 字节与超长文本。
pub fn decodeTextBytes(name: &str, bytes: &[u8]) -> Result<String, ExtractError> {
    if bytes.len() > maxInputBytes {
        return Err(ExtractError::bad("参考文档须为不超过 100 MB 的文件"));
    }
    // 纯文本 UTF-16 最多 2x 收缩为 UTF-8，提前阻断超大输入解码分配。
    if bytes.len() > maxExtractedTextBytes.saturating_mul(2) {
        return Err(ExtractError::docFailed(name, "提取文本超过安全长度上限"));
    }
    const invalidEncoding: &str =
        "文件不是受支持的 UTF-8 或带 BOM 的 UTF-16 文本，请先转换编码后重试";
    let text = if bytes.starts_with(&[0xff, 0xfe]) {
        let (decoded, _, hadErr) = encoding_rs::UTF_16LE.decode(&bytes[2..]);
        if hadErr {
            return Err(ExtractError::bad(invalidEncoding));
        }
        decoded.into_owned()
    } else if bytes.starts_with(&[0xfe, 0xff]) {
        let (decoded, _, hadErr) = encoding_rs::UTF_16BE.decode(&bytes[2..]);
        if hadErr {
            return Err(ExtractError::bad(invalidEncoding));
        }
        decoded.into_owned()
    } else {
        std::str::from_utf8(bytes)
            .map_err(|_| ExtractError::bad(invalidEncoding))?
            .to_owned()
    };
    if text.contains('\0') {
        return Err(ExtractError::bad(invalidEncoding));
    }
    if text.len() > maxExtractedTextBytes {
        return Err(ExtractError::docFailed(name, "提取文本超过安全长度上限"));
    }
    Ok(text)
}

fn readLe16(data: &[u8], offset: usize) -> Option<u16> {
    let slice = data.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn readLe32(data: &[u8], offset: usize) -> Option<u32> {
    let slice = data.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn readLe64(data: &[u8], offset: usize) -> Option<u64> {
    let slice = data.get(offset..offset + 8)?;
    Some(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

enum ZipCheckError {
    Malformed,
    Encrypted,
    ResourceLimit,
}

/// 在解压前扫描 ZIP 中央目录：拒绝条目数超限、声明解压总大小超限与 ZIP 级加密。
/// 即使 ZIP 伪造声明大小，`anydoc` 内部仍以 `Read::take` 硬限单条目 128 MiB / 总计 512 MiB。
fn inspectZipBounds(data: &[u8]) -> Result<(), ZipCheckError> {
    let last = data.len().checked_sub(22).ok_or(ZipCheckError::Malformed)?;
    let searchStart = data.len().saturating_sub(65_557);
    let eocd = (searchStart..=last)
        .rev()
        .find(|&pos| {
            readLe32(data, pos) == Some(0x0605_4b50)
                && readLe16(data, pos + 20)
                    .is_some_and(|commentLen| pos + 22 + usize::from(commentLen) == data.len())
        })
        .ok_or(ZipCheckError::Malformed)?;

    let entryCount = readLe16(data, eocd + 10).ok_or(ZipCheckError::Malformed)?;
    let cdSize = readLe32(data, eocd + 12).ok_or(ZipCheckError::Malformed)?;
    let cdOffset = readLe32(data, eocd + 16).ok_or(ZipCheckError::Malformed)?;

    // ZIP64：若有定位器先校条目数上限，其余明细交由 anydoc + zip 运行时硬限。
    if entryCount == u16::MAX || cdSize == u32::MAX || cdOffset == u32::MAX {
        if let Some(locPos) = eocd.checked_sub(20)
            && readLe32(data, locPos) == Some(0x0706_4b50)
            && let Some(z64Off) = readLe64(data, locPos + 8).and_then(|v| usize::try_from(v).ok())
            && readLe32(data, z64Off) == Some(0x0606_4b50)
            && let Some(totalEntries) = readLe64(data, z64Off + 32)
            && totalEntries > maxZipEntries as u64
        {
            return Err(ZipCheckError::ResourceLimit);
        }
        return Ok(());
    }

    let count = usize::from(entryCount);
    if count > maxZipEntries {
        return Err(ZipCheckError::ResourceLimit);
    }

    let start = cdOffset as usize;
    let end = start
        .checked_add(cdSize as usize)
        .filter(|&v| v <= eocd)
        .ok_or(ZipCheckError::Malformed)?;

    let mut pos = start;
    let mut totalUncompressed = 0u64;
    for _ in 0..count {
        if pos + 46 > end || readLe32(data, pos) != Some(0x0201_4b50) {
            return Err(ZipCheckError::Malformed);
        }
        let flags = readLe16(data, pos + 8).ok_or(ZipCheckError::Malformed)?;
        if flags & 0x0001 != 0 {
            return Err(ZipCheckError::Encrypted);
        }
        let uncompressed = u64::from(readLe32(data, pos + 24).ok_or(ZipCheckError::Malformed)?);
        let nameLen = usize::from(readLe16(data, pos + 28).ok_or(ZipCheckError::Malformed)?);
        let extraLen = usize::from(readLe16(data, pos + 30).ok_or(ZipCheckError::Malformed)?);
        let commentLen = usize::from(readLe16(data, pos + 32).ok_or(ZipCheckError::Malformed)?);
        let next = pos
            .checked_add(46)
            .and_then(|v| v.checked_add(nameLen))
            .and_then(|v| v.checked_add(extraLen))
            .and_then(|v| v.checked_add(commentLen))
            .filter(|&v| v <= end)
            .ok_or(ZipCheckError::Malformed)?;

        if uncompressed != u64::from(u32::MAX) {
            if uncompressed > maxZipEntryUncompressedBytes {
                return Err(ZipCheckError::ResourceLimit);
            }
            totalUncompressed = totalUncompressed.saturating_add(uncompressed);
            if totalUncompressed > maxZipTotalUncompressedBytes {
                return Err(ZipCheckError::ResourceLimit);
            }
        }
        pos = next;
    }
    Ok(())
}

fn mapConvertError(name: &str, err: ConvertError) -> ExtractError {
    let reason = match err {
        ConvertError::NeedsOcr { pages, .. } => {
            if pages.is_empty() {
                "此 PDF 包含需要 OCR 的页面，本地解析无法提取完整内容，请先进行 OCR 后重试"
                    .to_owned()
            } else {
                let list = pages
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "此 PDF 包含需要 OCR 的页面（{list}），本地解析无法提取完整内容，请先进行 OCR 后重试"
                )
            }
        }
        ConvertError::Encrypted => "文档已加密，请先解除密码保护后重试".to_owned(),
        ConvertError::Malformed { .. } => "文档内容损坏或无法解析".to_owned(),
        ConvertError::ResourceLimit { .. } => "文档超过解析器的安全资源限制".to_owned(),
        ConvertError::MissingPart { .. } => "文档缺少必要内容，无法完整解析".to_owned(),
        ConvertError::Unsupported(_) => "不支持此文档的实际格式".to_owned(),
        ConvertError::Io(_) => "读取文档内容失败".to_owned(),
        _ => "文档内容损坏或无法解析".to_owned(),
    };
    ExtractError::docFailed(name, reason)
}

fn extractDocumentSync(
    name: &str,
    bytes: &[u8],
    fallbackFormat: Format,
) -> Result<String, ExtractError> {
    if bytes.starts_with(b"PK\x03\x04") {
        match inspectZipBounds(bytes) {
            Ok(()) => {}
            Err(ZipCheckError::Malformed) => {
                return Err(ExtractError::docFailed(name, "文档内容损坏或无法解析"));
            }
            Err(ZipCheckError::Encrypted) => {
                return Err(ExtractError::docFailed(
                    name,
                    "文档已加密，请先解除密码保护后重试",
                ));
            }
            Err(ZipCheckError::ResourceLimit) => {
                return Err(ExtractError::docFailed(
                    name,
                    "文档超过解析器的安全资源限制",
                ));
            }
        }
    }

    let format = Format::from_bytes(bytes).unwrap_or(fallbackFormat);
    let markdown =
        anydoc::to_markdown_bytes(bytes, format).map_err(|err| mapConvertError(name, err))?;
    if markdown.trim().is_empty() {
        return Err(ExtractError::docFailed(name, "文档中未提取到可读文本"));
    }
    if markdown.len() > maxExtractedTextBytes {
        return Err(ExtractError::docFailed(name, "提取文本超过安全长度上限"));
    }
    Ok(markdown)
}

/// 异步安全抽取文档文字：带输入/输出上限、ZIP 炸弹前置校验、并发限流、30s 超时与 panic 隔离。
pub async fn extractDocumentText(
    name: &str,
    bytes: Vec<u8>,
    fallbackFormat: Format,
) -> Result<String, ExtractError> {
    if bytes.len() > maxInputBytes {
        return Err(ExtractError::bad("参考文档须为不超过 100 MB 的文件"));
    }
    if bytes.is_empty() {
        return Err(ExtractError::docFailed(name, "文档不能为空"));
    }

    let deadline = Instant::now() + extractTimeout;
    let permit = tokio::time::timeout(
        extractTimeout,
        Arc::clone(&extractGate).acquire_owned(),
    )
    .await
    .map_err(|_| ExtractError::timeout(format!("读取文档 {name} 失败：文档解析超时，请缩小文档体积后重试")))?
    .map_err(|_| ExtractError::bad(format!("读取文档 {name} 失败：文档解析服务不可用")))?;

    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(ExtractError::timeout(format!(
            "读取文档 {name} 失败：文档解析超时，请缩小文档体积后重试"
        )));
    }

    let docName = name.to_owned();
    let handle = tokio::task::spawn_blocking(move || {
        // 持有 permit 直至阻塞解析实际结束，防止超时分离后无限堆积后台线程。
        let _permit = permit;
        match catch_unwind(AssertUnwindSafe(|| {
            extractDocumentSync(&docName, &bytes, fallbackFormat)
        })) {
            Ok(res) => res,
            Err(_) => Err(ExtractError::docFailed(&docName, "文档内容损坏或无法解析")),
        }
    });

    match tokio::time::timeout(remaining, handle).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(ExtractError::docFailed(name, "文档内容损坏或无法解析")),
        Err(_) => Err(ExtractError::timeout(format!(
            "读取文档 {name} 失败：文档解析超时，请缩小文档体积后重试"
        ))),
    }
}
