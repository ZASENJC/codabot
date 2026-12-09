//! 二进制文档与纯文本参考的文字抽取模块。
//!
//! 对齐 `packages/contracts/src/documentFormats.ts` 与旧 Bun 版 `apps/desktop/server/src/utils/documents.ts`：
//! - 支持 21 个文档扩展名（DOC/DOCX/DOCM、XLS/XLSX/XLSM/XLSB、PPT/PPS/POT/PPTX/PPTM/PPSX/PPSM、
//!   ODT/ODS/ODP、RTF、EPUB、CSV、PDF）与全部受支持纯文本/代码格式；
//! - **进程隔离与内存硬上限**：桌面端所有二进制文档解析均在独立子进程（`--coda-doc-extract-worker`）
//!   中执行：清空环境变量（移除 `PDF_INSPECTOR_BCMAPS_DIR` 及宿主秘密）、限制 `RAYON_NUM_THREADS=2`、
//!   独占 Unix 进程组 / Windows Job Object、30 秒超时强杀回收；并在 worker 模式下启用
//!   `BoundedWorkerAlloc`（512 MiB 堆总量硬上限，超限直接 `_exit(74)` / `ExitProcess(74)`），
//!   规避 `pdf-inspector` / `lopdf` 对多层 FlateDecode 流的无上限解压与 macOS `RLIMIT_AS` 不可靠问题，
//!   同时不影响宿主进程正常分配与存活。
//! - 并发限制：`maxConcurrentExtractions = 2`，与单 worker 512 MiB 上限匹配，最坏总内存峰值 ≤ 1 GiB。
//! - 纯文本分支（UTF-8 / 带 BOM 的 UTF-16）沿用原有 100 MB / 32 项上限，不受二进制抽取的 4 MiB / 8 MiB
//!   输出上限约束。
//!
//! ACT: `ai/generate` 暂不维护跨请求全局 LRU 缓存（旧版 128 份/32 MiB 缓存主要服务资产分页读取，
//! 单次生成按需抽取即可，避免在宿主进程常驻大文本缓冲）。
#![allow(non_snake_case, non_upper_case_globals)]

use axum::http::StatusCode;
use regex::Regex;
use std::sync::LazyLock;

/// 单个参考文件的输入字节上限（100 MB，与旧 Bun 版一致）。
pub const maxInputBytes: usize = 100 * 1024 * 1024;
/// 单个二进制/表格文档抽取后的 UTF-8 文本上限（4 MiB）。
pub const maxExtractedTextBytes: usize = 4 * 1024 * 1024;
/// 单次请求所有二进制/表格文档参考累计抽取文本上限（8 MiB）。
pub const maxTotalExtractedTextBytes: usize = 8 * 1024 * 1024;

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
pub const docExtractWorkerArg: &str = "--coda-doc-extract-worker";

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
const maxZipEntries: usize = 10_000;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
const maxZipEntryUncompressedBytes: u64 = 64 * 1024 * 1024;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
const maxZipTotalUncompressedBytes: u64 = 256 * 1024 * 1024;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
const extractTimeout: std::time::Duration = std::time::Duration::from_secs(30);
/// 2 路并发 × 512 MiB 单子进程上限 = 最坏总峰值 ≤ 1 GiB。
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
const maxConcurrentExtractions: usize = 2;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
const workerMemoryLimitBytes: usize = 512 * 1024 * 1024;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
const workerOomExitCode: i32 = 74;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
const maxWorkerNameBytes: usize = 16 * 1024;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
const maxWorkerOutputBytes: usize = maxExtractedTextBytes + 4096;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
const oleMagic: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
static extractGate: LazyLock<std::sync::Arc<tokio::sync::Semaphore>> =
    LazyLock::new(|| std::sync::Arc::new(tokio::sync::Semaphore::new(maxConcurrentExtractions)));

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

// ---------------------------------------------------------------------------
// Worker 进程专用堆总量上限分配器包装（宿主进程中 limit == 0 零干预直通）
// ---------------------------------------------------------------------------

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
mod boundedAlloc {
    use super::workerOomExitCode;
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        sync::atomic::{AtomicUsize, Ordering},
    };

    static workerHeapLimit: AtomicUsize = AtomicUsize::new(0);
    static workerHeapUsed: AtomicUsize = AtomicUsize::new(0);

    /// 仅供 `coda-desktop` 桌面入口安装的全局分配器包装：
    /// - 宿主进程默认 `workerHeapLimit == 0`，仅执行一次 Relaxed 原子读后直通 `System`；
    /// - 仅在 `--coda-doc-extract-worker` 子进程入口调用 `enableWorkerHeapLimit` 后开启总量计数，
    ///   超限时直接 `_exit(74)` / `ExitProcess(74)` 终止子进程（无二次分配、不触发 SIGABRT 崩溃转储）。
    pub struct BoundedWorkerAlloc;

    impl BoundedWorkerAlloc {
        pub const fn new() -> Self {
            Self
        }
    }

    impl Default for BoundedWorkerAlloc {
        fn default() -> Self {
            Self::new()
        }
    }

    pub(super) fn enableWorkerHeapLimit(limitBytes: usize) {
        workerHeapUsed.store(0, Ordering::Relaxed);
        workerHeapLimit.store(limitBytes, Ordering::Release);
    }

    #[inline(never)]
    fn exitWorkerOom() -> ! {
        #[cfg(unix)]
        unsafe {
            libc::_exit(workerOomExitCode);
        }
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::System::Threading::ExitProcess(workerOomExitCode as u32);
        }
    }

    #[inline]
    fn reserveBytes(size: usize) {
        let limit = workerHeapLimit.load(Ordering::Relaxed);
        if limit == 0 || size == 0 {
            return;
        }
        let mut cur = workerHeapUsed.load(Ordering::Relaxed);
        loop {
            let Some(next) = cur.checked_add(size) else {
                exitWorkerOom();
            };
            if next > limit {
                exitWorkerOom();
            }
            match workerHeapUsed.compare_exchange_weak(
                cur,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return,
                Err(actual) => cur = actual,
            }
        }
    }

    #[inline]
    fn releaseBytes(size: usize) {
        if workerHeapLimit.load(Ordering::Relaxed) == 0 || size == 0 {
            return;
        }
        let mut cur = workerHeapUsed.load(Ordering::Relaxed);
        while let Err(actual) = workerHeapUsed.compare_exchange_weak(
            cur,
            cur.saturating_sub(size),
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            cur = actual;
        }
    }

    unsafe impl GlobalAlloc for BoundedWorkerAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            reserveBytes(layout.size());
            let ptr = unsafe { System.alloc(layout) };
            if ptr.is_null() {
                releaseBytes(layout.size());
            }
            ptr
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            reserveBytes(layout.size());
            let ptr = unsafe { System.alloc_zeroed(layout) };
            if ptr.is_null() {
                releaseBytes(layout.size());
            }
            ptr
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) };
            releaseBytes(layout.size());
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, newSize: usize) -> *mut u8 {
            let oldSize = layout.size();
            if newSize > oldSize {
                reserveBytes(newSize - oldSize);
            }
            let next = unsafe { System.realloc(ptr, layout, newSize) };
            if next.is_null() {
                if newSize > oldSize {
                    releaseBytes(newSize - oldSize);
                }
            } else if oldSize > newSize {
                releaseBytes(oldSize - newSize);
            }
            next
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
pub use boundedAlloc::BoundedWorkerAlloc;

// ---------------------------------------------------------------------------
// 格式分类与纯文本解码（跨全平台，不含二进制解析依赖）
// ---------------------------------------------------------------------------

/// 受 `anydoc` 支持的 12 类文档格式（对应 `documentFormats.ts` 的 21 个扩展名）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocFormat {
    Doc,
    Docx,
    Odt,
    Pdf,
    Ppt,
    Pptx,
    Rtf,
    Epub,
    Excel,
    Ods,
    Odp,
    Csv,
}

impl DocFormat {
    fn fromExtension(ext: &str) -> Option<Self> {
        Some(match ext {
            "doc" => Self::Doc,
            "docx" | "docm" => Self::Docx,
            "odt" => Self::Odt,
            "pdf" => Self::Pdf,
            "ppt" | "pps" | "pot" => Self::Ppt,
            "pptx" | "pptm" | "ppsx" | "ppsm" => Self::Pptx,
            "rtf" => Self::Rtf,
            "epub" => Self::Epub,
            "xls" | "xlsx" | "xlsm" | "xlsb" => Self::Excel,
            "ods" => Self::Ods,
            "odp" => Self::Odp,
            "csv" => Self::Csv,
            _ => return None,
        })
    }

    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    fn toTag(self) -> u8 {
        match self {
            Self::Doc => 0,
            Self::Docx => 1,
            Self::Odt => 2,
            Self::Pdf => 3,
            Self::Ppt => 4,
            Self::Pptx => 5,
            Self::Rtf => 6,
            Self::Epub => 7,
            Self::Excel => 8,
            Self::Ods => 9,
            Self::Odp => 10,
            Self::Csv => 11,
        }
    }

    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    fn fromTag(tag: u8) -> Option<Self> {
        Some(match tag {
            0 => Self::Doc,
            1 => Self::Docx,
            2 => Self::Odt,
            3 => Self::Pdf,
            4 => Self::Ppt,
            5 => Self::Pptx,
            6 => Self::Rtf,
            7 => Self::Epub,
            8 => Self::Excel,
            9 => Self::Ods,
            10 => Self::Odp,
            11 => Self::Csv,
            _ => return None,
        })
    }

    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    fn toAnydoc(self) -> anydoc::Format {
        match self {
            Self::Doc => anydoc::Format::Doc,
            Self::Docx => anydoc::Format::Docx,
            Self::Odt => anydoc::Format::Odt,
            Self::Pdf => anydoc::Format::Pdf,
            Self::Ppt => anydoc::Format::Ppt,
            Self::Pptx => anydoc::Format::Pptx,
            Self::Rtf => anydoc::Format::Rtf,
            Self::Epub => anydoc::Format::Epub,
            Self::Excel => anydoc::Format::Excel,
            Self::Ods => anydoc::Format::Ods,
            Self::Odp => anydoc::Format::Odp,
            Self::Csv => anydoc::Format::Csv,
        }
    }
}

/// 参考文件类型分类结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// 经独立子进程 `anydoc` 抽取文本的文档格式（含二进制文档与 CSV）。
    Document(DocFormat),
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

    fn docFailed(name: &str, reason: impl std::fmt::Display) -> Self {
        Self::bad(format!("读取文档 {name} 失败：{reason}"))
    }

    /// 宿主自身故障（解析子进程无法启动、管道或名额不可用），与文档内容无关，按 5xx 统一文案返回。
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    fn unavailable() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            message: "服务暂时不可用，请稍后再试".into(),
        }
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

fn documentFormatByName(name: &str) -> Option<DocFormat> {
    let base = baseFileName(name);
    let (_, ext) = base.rsplit_once('.')?;
    DocFormat::fromExtension(ext)
}

fn documentFormatByMime(mimeType: &str) -> Option<DocFormat> {
    let norm = normalizeMime(mimeType);
    match norm.as_str() {
        "application/msword" => Some(DocFormat::Doc),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        | "application/vnd.ms-word.document.macroenabled.12" => Some(DocFormat::Docx),
        "application/vnd.ms-excel"
        | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        | "application/vnd.ms-excel.sheet.macroenabled.12"
        | "application/vnd.ms-excel.sheet.binary.macroenabled.12" => Some(DocFormat::Excel),
        "application/vnd.ms-powerpoint" => Some(DocFormat::Ppt),
        "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        | "application/vnd.ms-powerpoint.presentation.macroenabled.12"
        | "application/vnd.openxmlformats-officedocument.presentationml.slideshow"
        | "application/vnd.ms-powerpoint.slideshow.macroenabled.12" => Some(DocFormat::Pptx),
        "application/vnd.oasis.opendocument.text" => Some(DocFormat::Odt),
        "application/vnd.oasis.opendocument.spreadsheet" => Some(DocFormat::Ods),
        "application/vnd.oasis.opendocument.presentation" => Some(DocFormat::Odp),
        "application/rtf" | "text/rtf" => Some(DocFormat::Rtf),
        "application/epub+zip" => Some(DocFormat::Epub),
        "text/csv" | "application/csv" => Some(DocFormat::Csv),
        "application/pdf" => Some(DocFormat::Pdf),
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

/// 严格解码 UTF-8 或带 BOM 的 UTF-16LE/BE 纯文本，拒绝含 NUL 字节。
/// 纯文本维持原有 100 MB 上限，不受二进制文档抽取的 4 MiB 输出上限约束。
pub fn decodeTextBytes(bytes: &[u8]) -> Result<String, ExtractError> {
    if bytes.len() > maxInputBytes {
        return Err(ExtractError::bad("参考文档须为不超过 100 MB 的文件"));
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
    Ok(text)
}

// ---------------------------------------------------------------------------
// 桌面端：ZIP 中央目录预检、Worker 子进程入口与宿主调度
// ---------------------------------------------------------------------------

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
mod desktopWorker {
    use super::*;
    use anydoc::{ConvertError, Format};
    use coda_core::supervisor::processGroup;
    use std::{
        io::{Read, Write},
        panic::{AssertUnwindSafe, catch_unwind},
        process::Command,
        time::{Duration, Instant},
    };

    const workerTagOk: u8 = 0;
    const workerTagErr: u8 = 1;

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

    fn isZipContainerFormat(format: Format) -> bool {
        matches!(
            format,
            Format::Docx
                | Format::Pptx
                | Format::Excel
                | Format::Odt
                | Format::Ods
                | Format::Odp
                | Format::Epub
        )
    }

    enum ZipCheckError {
        Encrypted,
        ResourceLimit,
    }

    /// 扫描标准尾部窗口（末尾 22 B + 最多 64 KiB 注释）中的 ZIP 中央目录：
    /// - 允许末尾带额外字节（合法 docx/xlsx/epub 常见）；找不到 EOCD 时放行交由 `anydoc` 处理；
    /// - 兼容前置垃圾字节偏移（优先校验 `cdOffset`，其次校验 `eocd - cdSize`）；
    /// - 命中条目数超限、声明解压超限或 ZIP 加密位时直接拒绝。
    fn inspectZipBounds(data: &[u8]) -> Result<(), ZipCheckError> {
        let Some(last) = data.len().checked_sub(22) else {
            return Ok(());
        };
        let searchStart = data.len().saturating_sub(65_557);
        let eocd = (searchStart..=last).rev().find(|&pos| {
            if readLe32(data, pos) != Some(0x0605_4b50) {
                return false;
            }
            let Some(commentLen) = readLe16(data, pos + 20) else {
                return false;
            };
            if pos + 22 + usize::from(commentLen) > data.len() {
                return false;
            }
            let Some(count) = readLe16(data, pos + 10) else {
                return false;
            };
            let Some(cdSize) = readLe32(data, pos + 12) else {
                return false;
            };
            let Some(cdOffset) = readLe32(data, pos + 16) else {
                return false;
            };
            if count == u16::MAX || cdSize == u32::MAX || cdOffset == u32::MAX {
                return true;
            }
            if count == 0 {
                return cdSize == 0;
            }
            let size = cdSize as usize;
            let off = cdOffset as usize;
            let directOk = off
                .checked_add(size)
                .is_some_and(|end| end <= pos && readLe32(data, off) == Some(0x0201_4b50));
            let shiftedOk = pos
                .checked_sub(size)
                .is_some_and(|start| readLe32(data, start) == Some(0x0201_4b50));
            directOk || shiftedOk
        });

        let Some(eocd) = eocd else {
            return Ok(());
        };

        let Some(entryCount) = readLe16(data, eocd + 10) else {
            return Ok(());
        };
        let Some(cdSize) = readLe32(data, eocd + 12) else {
            return Ok(());
        };
        let Some(cdOffset) = readLe32(data, eocd + 16) else {
            return Ok(());
        };

        // ZIP64：定位器存在时先核条目数上限，其余交由 anydoc + zip 运行时硬限。
        if entryCount == u16::MAX || cdSize == u32::MAX || cdOffset == u32::MAX {
            if let Some(locPos) = eocd.checked_sub(20)
                && readLe32(data, locPos) == Some(0x0706_4b50)
                && let Some(z64Off) =
                    readLe64(data, locPos + 8).and_then(|v| usize::try_from(v).ok())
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
        if count == 0 {
            return Ok(());
        }

        let size = cdSize as usize;
        let off = cdOffset as usize;
        let start = if off
            .checked_add(size)
            .is_some_and(|end| end <= eocd && readLe32(data, off) == Some(0x0201_4b50))
        {
            off
        } else if let Some(shifted) = eocd.checked_sub(size)
            && readLe32(data, shifted) == Some(0x0201_4b50)
        {
            shifted
        } else {
            return Ok(());
        };
        let end = start + size;

        let mut pos = start;
        let mut totalUncompressed = 0u64;
        for _ in 0..count {
            if pos + 46 > end || readLe32(data, pos) != Some(0x0201_4b50) {
                return Ok(());
            }
            let Some(flags) = readLe16(data, pos + 8) else {
                return Ok(());
            };
            if flags & 0x0001 != 0 {
                return Err(ZipCheckError::Encrypted);
            }
            let Some(uncompressedRaw) = readLe32(data, pos + 24) else {
                return Ok(());
            };
            let uncompressed = u64::from(uncompressedRaw);
            let Some(nameLen) = readLe16(data, pos + 28).map(usize::from) else {
                return Ok(());
            };
            let Some(extraLen) = readLe16(data, pos + 30).map(usize::from) else {
                return Ok(());
            };
            let Some(commentLen) = readLe16(data, pos + 32).map(usize::from) else {
                return Ok(());
            };
            let Some(next) = pos
                .checked_add(46)
                .and_then(|v| v.checked_add(nameLen))
                .and_then(|v| v.checked_add(extraLen))
                .and_then(|v| v.checked_add(commentLen))
                .filter(|&v| v <= end)
            else {
                return Ok(());
            };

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

    fn extractDocumentInWorker(
        name: &str,
        bytes: &[u8],
        fallbackFormat: Format,
    ) -> Result<String, ExtractError> {
        let format = Format::from_bytes(bytes).unwrap_or(fallbackFormat);
        // 凡属 ZIP 容器类格式（排除 OLE2 .xls）均无条件执行中央目录预检，防止前缀垃圾字节绕过。
        let shouldCheckZip =
            (isZipContainerFormat(format) && !bytes.starts_with(&oleMagic))
                || (isZipContainerFormat(fallbackFormat) && !bytes.starts_with(&oleMagic));
        if shouldCheckZip {
            match inspectZipBounds(bytes) {
                Ok(()) => {}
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

    /// 外壳 `main()` 最开头调用：匹配隐藏抽取工作模式后立即启用 512 MiB 堆总量上限，
    /// 从 stdin 读取二进制帧并执行 `anydoc` 抽取，写 stdout 后退出，不初始化 Tauri。
    pub fn tryRunDocExtractWorker() -> Option<i32> {
        let mut args = std::env::args_os();
        let _exe = args.next();
        if args.next().as_deref() != Some(std::ffi::OsStr::new(docExtractWorkerArg))
            || args.next().is_some()
        {
            return None;
        }

        // 必须在读 stdin 或解析前开启内存硬上限。
        boundedAlloc::enableWorkerHeapLimit(workerMemoryLimitBytes);

        // Linux 额外叠加 1.5 GiB 虚拟地址空间内核底线（macOS RLIMIT_AS 不可靠，由 BoundedWorkerAlloc 兜底）。
        #[cfg(target_os = "linux")]
        unsafe {
            let limit = libc::rlimit {
                rlim_cur: 1536 * 1024 * 1024,
                rlim_max: 1536 * 1024 * 1024,
            };
            let _ = libc::setrlimit(libc::RLIMIT_AS, &limit);
        }

        let outcome = executeWorkerStdin();
        let mut stdout = std::io::stdout().lock();
        match outcome {
            Ok(markdown) => {
                let _ = stdout.write_all(&[workerTagOk]);
                let _ = stdout.write_all(markdown.as_bytes());
            }
            Err(err) => {
                let _ = stdout.write_all(&[workerTagErr]);
                let _ = stdout.write_all(err.message.as_bytes());
            }
        }
        let _ = stdout.flush();
        Some(0)
    }

    fn executeWorkerStdin() -> Result<String, ExtractError> {
        let mut stdin = std::io::stdin().lock();
        let mut header = [0u8; 9];
        stdin
            .read_exact(&mut header)
            .map_err(|_| ExtractError::bad("读取文档解析输入失败"))?;
        let format = DocFormat::fromTag(header[0])
            .ok_or_else(|| ExtractError::bad("不支持此参考文件格式"))?
            .toAnydoc();
        let nameLen = u32::from_le_bytes([header[1], header[2], header[3], header[4]]) as usize;
        let bytesLen = u32::from_le_bytes([header[5], header[6], header[7], header[8]]) as usize;
        if nameLen == 0 || nameLen > maxWorkerNameBytes {
            return Err(ExtractError::bad("文档路径参数无效"));
        }
        if bytesLen == 0 {
            return Err(ExtractError::bad("文档不能为空"));
        }
        if bytesLen > maxInputBytes {
            return Err(ExtractError::bad("参考文档须为不超过 100 MB 的文件"));
        }

        let mut nameBuf = vec![0u8; nameLen];
        stdin
            .read_exact(&mut nameBuf)
            .map_err(|_| ExtractError::bad("读取文档路径参数失败"))?;
        let name = String::from_utf8(nameBuf)
            .map_err(|_| ExtractError::bad("文档路径参数无效"))?;

        let mut bytes = vec![0u8; bytesLen];
        stdin
            .read_exact(&mut bytes)
            .map_err(|_| ExtractError::docFailed(&name, "读取文档内容失败"))?;

        match catch_unwind(AssertUnwindSafe(|| {
            extractDocumentInWorker(&name, &bytes, format)
        })) {
            Ok(res) => res,
            Err(_) => Err(ExtractError::docFailed(&name, "文档内容损坏或无法解析")),
        }
    }

    pub(super) async fn extractDocumentSubprocess(
        name: &str,
        bytes: Vec<u8>,
        fallbackFormat: DocFormat,
    ) -> Result<String, ExtractError> {
        if bytes.len() > maxInputBytes {
            return Err(ExtractError::bad("参考文档须为不超过 100 MB 的文件"));
        }
        if bytes.is_empty() {
            return Err(ExtractError::docFailed(name, "文档不能为空"));
        }
        if name.is_empty() || name.len() > maxWorkerNameBytes {
            return Err(ExtractError::bad("文档路径参数无效"));
        }

        let deadline = Instant::now() + extractTimeout;
        let _permit = tokio::time::timeout(
            extractTimeout,
            std::sync::Arc::clone(&extractGate).acquire_owned(),
        )
        .await
        .map_err(|_| {
            ExtractError::docFailed(name, "文档解析超时，请缩小文档体积后重试")
        })?
        .map_err(|_| ExtractError::unavailable())?;

        let exe = std::env::current_exe()
            .map_err(|_| ExtractError::unavailable())?;
        let (stdinReader, mut stdinWriter) =
            std::io::pipe().map_err(|_| ExtractError::unavailable())?;
        let (mut stdoutReader, stdoutWriter) =
            std::io::pipe().map_err(|_| ExtractError::unavailable())?;
        let (stderrReader, stderrWriter) =
            std::io::pipe().map_err(|_| ExtractError::unavailable())?;
        coda_core::diagnostics::forwardStderr("docExtract", stderrReader);

        let mut command = Command::new(exe);
        command
            .arg(docExtractWorkerArg)
            .env_clear()
            .env("RAYON_NUM_THREADS", "2")
            .stdin(stdinReader)
            .stdout(stdoutWriter)
            .stderr(stderrWriter);
        #[cfg(windows)]
        for key in ["SYSTEMROOT", "SystemRoot", "WINDIR"] {
            if let Some(val) = std::env::var_os(key) {
                command.env(key, val);
            }
        }

        #[cfg(unix)]
        struct Child(processGroup::ShellChild);
        #[cfg(windows)]
        struct Child(std::process::Child, processGroup::Group);
        #[cfg(windows)]
        impl Drop for Child {
            fn drop(&mut self) {
                let _ = self.1.terminate();
                let _ = self.0.wait();
            }
        }
        impl Child {
            fn exited(&mut self) -> std::io::Result<bool> {
                #[cfg(unix)]
                {
                    self.0.exited()
                }
                #[cfg(windows)]
                {
                    Ok(self.0.try_wait()?.is_some())
                }
            }
            fn finish(self) -> std::io::Result<std::process::ExitStatus> {
                #[cfg(unix)]
                {
                    self.0.finish()
                }
                #[cfg(windows)]
                {
                    let mut this = self;
                    this.1.terminate()?;
                    this.0.wait()
                }
            }
        }

        let mut child = {
            #[cfg(unix)]
            {
                processGroup::ShellChild::spawn(&mut command)
                    .map(Child)
                    .map_err(|_| ExtractError::unavailable())?
            }
            #[cfg(windows)]
            {
                processGroup::Group::spawn(&mut command)
                    .map(|(c, g)| Child(c, g))
                    .map_err(|_| ExtractError::unavailable())?
            }
        };
        drop(command);

        let mut header = [0u8; 9];
        header[0] = fallbackFormat.toTag();
        header[1..5].copy_from_slice(&(name.len() as u32).to_le_bytes());
        header[5..9].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        let nameBytes = name.as_bytes().to_vec();

        std::thread::spawn(move || {
            if stdinWriter.write_all(&header).is_ok()
                && stdinWriter.write_all(&nameBytes).is_ok()
                && stdinWriter.write_all(&bytes).is_ok()
            {
                let _ = stdinWriter.flush();
            }
        });

        let (outTx, outRx) = tokio::sync::oneshot::channel::<(Vec<u8>, bool)>();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 16 * 1024];
            let mut truncated = false;
            loop {
                match stdoutReader.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let keep = n.min(maxWorkerOutputBytes.saturating_sub(buf.len()));
                        buf.extend_from_slice(&chunk[..keep]);
                        if keep < n {
                            truncated = true;
                            break;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            let _ = outTx.send((buf, truncated));
        });

        loop {
            if Instant::now() >= deadline {
                drop(child);
                return Err(ExtractError::docFailed(
                    name,
                    "文档解析超时，请缩小文档体积后重试",
                ));
            }
            match child.exited() {
                Ok(true) => break,
                Ok(false) => tokio::time::sleep(Duration::from_millis(10)).await,
                Err(_) => {
                    drop(child);
                    return Err(ExtractError::docFailed(name, "文档内容损坏或无法解析"));
                }
            }
        }

        let status = tokio::task::spawn_blocking(move || child.finish())
            .await
            .map_err(|_| ExtractError::docFailed(name, "文档内容损坏或无法解析"))?
            .map_err(|_| ExtractError::docFailed(name, "文档内容损坏或无法解析"))?;

        if !status.success() {
            tracing::warn!(exitCode = ?status.code(), "文档解析进程异常退出");
        }
        if status.code() == Some(workerOomExitCode) {
            return Err(ExtractError::docFailed(
                name,
                "文档超过解析器的安全资源限制",
            ));
        }
        if !status.success() {
            return Err(ExtractError::docFailed(name, "文档内容损坏或无法解析"));
        }

        let remaining = deadline.saturating_duration_since(Instant::now());
        let (raw, truncated) = match tokio::time::timeout(remaining, outRx).await {
            Ok(Ok(value)) => value,
            Ok(Err(_)) => return Err(ExtractError::docFailed(name, "文档内容损坏或无法解析")),
            Err(_) => {
                return Err(ExtractError::docFailed(
                    name,
                    "文档解析超时，请缩小文档体积后重试",
                ));
            }
        };
        if truncated {
            return Err(ExtractError::docFailed(name, "提取文本超过安全长度上限"));
        }
        let (&tag, payload) = raw
            .split_first()
            .ok_or_else(|| ExtractError::docFailed(name, "文档内容损坏或无法解析"))?;
        match tag {
            workerTagOk => {
                let text = String::from_utf8(payload.to_vec())
                    .map_err(|_| ExtractError::docFailed(name, "文档内容损坏或无法解析"))?;
                if text.trim().is_empty() {
                    return Err(ExtractError::docFailed(name, "文档中未提取到可读文本"));
                }
                if text.len() > maxExtractedTextBytes {
                    return Err(ExtractError::docFailed(name, "提取文本超过安全长度上限"));
                }
                Ok(text)
            }
            workerTagErr => {
                let message = String::from_utf8(payload.to_vec()).unwrap_or_else(|_| {
                    format!("读取文档 {name} 失败：文档内容损坏或无法解析")
                });
                Err(ExtractError::bad(message))
            }
            _ => Err(ExtractError::docFailed(name, "文档内容损坏或无法解析")),
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
pub use desktopWorker::tryRunDocExtractWorker;

/// 异步安全抽取文档文字：桌面端在独立受限子进程内执行（512 MiB 内存上限 + 30s 超时强杀）；
/// 移动端（Android/iOS）不走桌面原生路由，直接返回不支持错误。
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
pub async fn extractDocumentText(
    name: &str,
    bytes: Vec<u8>,
    fallbackFormat: DocFormat,
) -> Result<String, ExtractError> {
    desktopWorker::extractDocumentSubprocess(name, bytes, fallbackFormat).await
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
pub async fn extractDocumentText(
    _name: &str,
    _bytes: Vec<u8>,
    _fallbackFormat: DocFormat,
) -> Result<String, ExtractError> {
    Err(ExtractError::bad("当前平台不支持原生二进制文档解析"))
}
