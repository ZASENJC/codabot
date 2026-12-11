//! 文档与纯文本格式分类、无解压安全魔数识别与严格文本解码。
//!
//! 对齐 `packages/contracts/src/documentFormats.ts`（24 个文档扩展名，含 `.dotx` / `.xltx` / `.potx`）。

use crate::error::DocError;
use regex::Regex;
use std::sync::LazyLock;

/// 单个参考文档的输入字节上限（100 MB）。
pub const maxInputBytes: usize = 100 * 1024 * 1024;
/// ZIP 中央目录预检的条目数上限。
pub const maxZipEntries: usize = 10_000;
/// ZIP 单条目解压上限（64 MiB）。
pub const maxZipEntryUncompressedBytes: u64 = 64 * 1024 * 1024;
/// ZIP 总解压上限（256 MiB）。
pub const maxZipTotalUncompressedBytes: u64 = 256 * 1024 * 1024;
/// OLE2 / CFBF 魔数。
pub const oleMagic: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// 全量受支持的 24 个文档扩展名（对齐 `packages/contracts/src/documentFormats.ts`）。
pub const allDocumentExtensions: &[&str] = &[
    "doc", "docx", "docm", "dotx", "xls", "xlsx", "xlsm", "xlsb", "xltx", "ppt", "pps", "pot",
    "pptx", "pptm", "ppsx", "ppsm", "potx", "odt", "ods", "odp", "rtf", "epub", "csv", "pdf",
];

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

/// 受 `coda-docs` 支持的 12 类文档格式（对应 `documentFormats.ts` 的 24 个扩展名）。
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
    pub fn fromExtension(ext: &str) -> Option<Self> {
        let lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        Some(match lower.as_str() {
            "doc" => Self::Doc,
            "docx" | "docm" | "dotx" => Self::Docx,
            "odt" => Self::Odt,
            "pdf" => Self::Pdf,
            "ppt" | "pps" | "pot" => Self::Ppt,
            "pptx" | "pptm" | "ppsx" | "ppsm" | "potx" => Self::Pptx,
            "rtf" => Self::Rtf,
            "epub" => Self::Epub,
            "xls" | "xlsx" | "xlsm" | "xlsb" | "xltx" => Self::Excel,
            "ods" => Self::Ods,
            "odp" => Self::Odp,
            "csv" => Self::Csv,
            _ => return None,
        })
    }

    pub fn fromMime(mimeType: &str) -> Option<Self> {
        let norm = normalizeMime(mimeType);
        match norm.as_str() {
            "application/msword" => Some(Self::Doc),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            | "application/vnd.openxmlformats-officedocument.wordprocessingml.template"
            | "application/vnd.ms-word.document.macroenabled.12" => Some(Self::Docx),
            "application/vnd.ms-excel"
            | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            | "application/vnd.openxmlformats-officedocument.spreadsheetml.template"
            | "application/vnd.ms-excel.sheet.macroenabled.12"
            | "application/vnd.ms-excel.sheet.binary.macroenabled.12" => Some(Self::Excel),
            "application/vnd.ms-powerpoint" => Some(Self::Ppt),
            "application/vnd.openxmlformats-officedocument.presentationml.presentation"
            | "application/vnd.openxmlformats-officedocument.presentationml.template"
            | "application/vnd.ms-powerpoint.presentation.macroenabled.12"
            | "application/vnd.openxmlformats-officedocument.presentationml.slideshow"
            | "application/vnd.ms-powerpoint.slideshow.macroenabled.12" => Some(Self::Pptx),
            "application/vnd.oasis.opendocument.text" => Some(Self::Odt),
            "application/vnd.oasis.opendocument.spreadsheet" => Some(Self::Ods),
            "application/vnd.oasis.opendocument.presentation" => Some(Self::Odp),
            "application/rtf" | "text/rtf" => Some(Self::Rtf),
            "application/epub+zip" => Some(Self::Epub),
            "text/csv" | "application/csv" => Some(Self::Csv),
            "application/pdf" => Some(Self::Pdf),
            _ => None,
        }
    }

    /// 非纯文本 CSV 的二进制/富格式文档（需经抽取子进程提取正文）。
    pub fn isBinaryDocument(self) -> bool {
        !matches!(self, Self::Csv)
    }

    pub fn defaultMime(self) -> &'static str {
        match self {
            Self::Doc => "application/msword",
            Self::Docx => {
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            }
            Self::Odt => "application/vnd.oasis.opendocument.text",
            Self::Pdf => "application/pdf",
            Self::Ppt => "application/vnd.ms-powerpoint",
            Self::Pptx => {
                "application/vnd.openxmlformats-officedocument.presentationml.presentation"
            }
            Self::Rtf => "application/rtf",
            Self::Epub => "application/epub+zip",
            Self::Excel => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            Self::Ods => "application/vnd.oasis.opendocument.spreadsheet",
            Self::Odp => "application/vnd.oasis.opendocument.presentation",
            Self::Csv => "text/csv",
        }
    }

    pub fn formatName(self) -> &'static str {
        match self {
            Self::Doc => "doc",
            Self::Docx => "docx",
            Self::Odt => "odt",
            Self::Pdf => "pdf",
            Self::Ppt => "ppt",
            Self::Pptx => "pptx",
            Self::Rtf => "rtf",
            Self::Epub => "epub",
            Self::Excel => "excel",
            Self::Ods => "ods",
            Self::Odp => "odp",
            Self::Csv => "csv",
        }
    }

    #[cfg(all(
        feature = "desktopWorker",
        any(target_os = "windows", target_os = "linux", target_os = "macos")
    ))]
    pub(crate) fn toTag(self) -> u8 {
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

    #[cfg(all(
        feature = "desktopWorker",
        any(target_os = "windows", target_os = "linux", target_os = "macos")
    ))]
    pub(crate) fn fromTag(tag: u8) -> Option<Self> {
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

    #[cfg(all(
        feature = "desktopWorker",
        any(target_os = "windows", target_os = "linux", target_os = "macos")
    ))]
    pub(crate) fn toAnydoc(self) -> anydoc::Format {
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
    /// 经独立子进程抽取文本的文档格式（含二进制文档与 CSV）。
    Document(DocFormat),
    /// 受支持的纯文本/代码文件（UTF-8 或带 BOM 的 UTF-16）。
    PlainText,
}

fn baseFileName(name: &str) -> String {
    name.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

pub fn normalizeMime(mimeType: &str) -> String {
    mimeType
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

pub fn documentFormatByName(name: &str) -> Option<DocFormat> {
    let base = baseFileName(name);
    let (_, ext) = base.rsplit_once('.')?;
    DocFormat::fromExtension(ext)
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

/// 按与 `packages/contracts/src/documentFormats.ts` 一致的优先级分类参考文件。
pub fn classifyFile(name: &str, mimeType: &str) -> Option<FileKind> {
    if let Some(format) = documentFormatByName(name) {
        return Some(FileKind::Document(format));
    }
    if isTextByName(name) {
        return Some(FileKind::PlainText);
    }
    if let Some(format) = DocFormat::fromMime(mimeType) {
        return Some(FileKind::Document(format));
    }
    if isTextByMime(mimeType) {
        return Some(FileKind::PlainText);
    }
    None
}

// ---------------------------------------------------------------------------
// 宿主侧零解压安全魔数识别（不在宿主进程内做任何解压或完整解析）
// ---------------------------------------------------------------------------

pub(crate) fn readLe16(data: &[u8], offset: usize) -> Option<u16> {
    let end = offset.checked_add(2)?;
    let slice = data.get(offset..end)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

pub(crate) fn readLe32(data: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let slice = data.get(offset..end)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

pub(crate) fn readLe64(data: &[u8], offset: usize) -> Option<u64> {
    let end = offset.checked_add(8)?;
    let slice = data.get(offset..end)?;
    Some(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

pub(crate) struct ZipCentralDir {
    pub count: usize,
    pub start: usize,
    pub end: usize,
    pub delta: isize,
}

/// 定位标准 ZIP 中央目录（仅做边界校验，不做任何解压）；ZIP64 定位器超限返回 Err(())。
pub(crate) fn locateZipCentralDir(data: &[u8]) -> Result<Option<ZipCentralDir>, ()> {
    let Some(last) = data.len().checked_sub(22) else {
        return Ok(None);
    };
    let searchStart = data.len().saturating_sub(65_557);
    let eocd = (searchStart..=last).rev().find(|&pos| {
        if readLe32(data, pos) != Some(0x0605_4b50) {
            return false;
        }
        let Some(commentLen) = readLe16(data, pos + 20) else {
            return false;
        };
        if pos
            .checked_add(22)
            .and_then(|v| v.checked_add(usize::from(commentLen)))
            .is_none_or(|end| end > data.len())
        {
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
        return Ok(None);
    };
    let Some(entryCount) = readLe16(data, eocd + 10) else {
        return Ok(None);
    };
    let Some(cdSize) = readLe32(data, eocd + 12) else {
        return Ok(None);
    };
    let Some(cdOffset) = readLe32(data, eocd + 16) else {
        return Ok(None);
    };

    if entryCount == u16::MAX || cdSize == u32::MAX || cdOffset == u32::MAX {
        if let Some(locPos) = eocd.checked_sub(20)
            && readLe32(data, locPos) == Some(0x0706_4b50)
            && let Some(z64Off) = locPos
                .checked_add(8)
                .and_then(|off| readLe64(data, off))
                .and_then(|v| usize::try_from(v).ok())
            && readLe32(data, z64Off) == Some(0x0606_4b50)
            && let Some(totalEntries) = z64Off
                .checked_add(32)
                .and_then(|off| readLe64(data, off))
            && totalEntries > maxZipEntries as u64
        {
            return Err(());
        }
        return Ok(None);
    }

    let count = usize::from(entryCount);
    if count > maxZipEntries {
        return Err(());
    }
    if count == 0 {
        return Ok(None);
    }
    let size = cdSize as usize;
    let off = cdOffset as usize;
    let (start, delta) = if off
        .checked_add(size)
        .is_some_and(|end| end <= eocd && readLe32(data, off) == Some(0x0201_4b50))
    {
        (off, 0isize)
    } else if let Some(shifted) = eocd.checked_sub(size)
        && readLe32(data, shifted) == Some(0x0201_4b50)
    {
        let diff = isize::try_from(shifted)
            .ok()
            .zip(isize::try_from(off).ok())
            .and_then(|(s, o)| s.checked_sub(o))
            .unwrap_or(0);
        (shifted, diff)
    } else {
        return Ok(None);
    };
    let Some(end) = start.checked_add(size).filter(|&end| end <= data.len()) else {
        return Ok(None);
    };
    Ok(Some(ZipCentralDir {
        count,
        start,
        end,
        delta,
    }))
}

fn sniffStoredZipMimetype(data: &[u8], localOffset: usize, expectedLen: usize) -> Option<DocFormat> {
    if expectedLen == 0 || expectedLen > 128 {
        return None;
    }
    if readLe32(data, localOffset) != Some(0x0403_4b50) {
        return None;
    }
    let method = readLe16(data, localOffset.checked_add(8)?)?;
    if method != 0 {
        return None;
    }
    let nameLen = usize::from(readLe16(data, localOffset.checked_add(26)?)?);
    let extraLen = usize::from(readLe16(data, localOffset.checked_add(28)?)?);
    let bodyStart = localOffset
        .checked_add(30)?
        .checked_add(nameLen)?
        .checked_add(extraLen)?;
    let bodyEnd = bodyStart.checked_add(expectedLen)?;
    let raw = std::str::from_utf8(data.get(bodyStart..bodyEnd)?).ok()?.trim();
    let mime = raw.strip_suffix("-template").unwrap_or(raw);
    match mime {
        "application/epub+zip" => Some(DocFormat::Epub),
        "application/vnd.oasis.opendocument.text" => Some(DocFormat::Odt),
        "application/vnd.oasis.opendocument.spreadsheet" => Some(DocFormat::Ods),
        "application/vnd.oasis.opendocument.presentation" => Some(DocFormat::Odp),
        _ => None,
    }
}

fn sniffZipDocumentFormat(data: &[u8]) -> Option<DocFormat> {
    let Ok(Some(cd)) = locateZipCentralDir(data) else {
        return None;
    };
    let mut pos = cd.start;
    let mut fallbackEpub = false;
    for _ in 0..cd.count {
        if pos.checked_add(46).is_none_or(|v| v > cd.end) || readLe32(data, pos) != Some(0x0201_4b50)
        {
            break;
        }
        let method = readLe16(data, pos + 10)?;
        let compSize = readLe32(data, pos + 20)? as usize;
        let uncompSize = readLe32(data, pos + 24)? as usize;
        let nameLen = usize::from(readLe16(data, pos + 28)?);
        let extraLen = usize::from(readLe16(data, pos + 30)?);
        let commentLen = usize::from(readLe16(data, pos + 32)?);
        let localOffRaw = i64::from(readLe32(data, pos + 42)?);
        let nameStart = pos + 46;
        let nameEnd = nameStart.checked_add(nameLen)?;
        let next = nameEnd
            .checked_add(extraLen)?
            .checked_add(commentLen)
            .filter(|&v| v <= cd.end)?;
        if let Ok(name) = std::str::from_utf8(data.get(nameStart..nameEnd)?) {
            let trimmed = name.trim_start_matches('/');
            if trimmed.eq_ignore_ascii_case("mimetype") && method == 0 && compSize == uncompSize {
                if let Some(delta) = i64::try_from(cd.delta).ok()
                    && let Some(off) = localOffRaw
                        .checked_add(delta)
                        .and_then(|v| usize::try_from(v).ok())
                    && let Some(fmt) = sniffStoredZipMimetype(data, off, uncompSize)
                {
                    return Some(fmt);
                }
            } else if trimmed.eq_ignore_ascii_case("word/document.xml") {
                return Some(DocFormat::Docx);
            } else if trimmed.eq_ignore_ascii_case("xl/workbook.xml")
                || trimmed.eq_ignore_ascii_case("xl/workbook.bin")
            {
                return Some(DocFormat::Excel);
            } else if trimmed.eq_ignore_ascii_case("ppt/presentation.xml") {
                return Some(DocFormat::Pptx);
            } else if trimmed.eq_ignore_ascii_case("meta-inf/container.xml") {
                fallbackEpub = true;
            }
        }
        pos = next;
    }
    fallbackEpub.then_some(DocFormat::Epub)
}

/// 仅靠魔数与零解压 ZIP 中央目录文件名识别二进制/富格式文档（不识别纯文本与普通 ZIP 压缩包）。
pub fn detectBinaryDocumentByMagic(bytes: &[u8]) -> Option<DocFormat> {
    if bytes.starts_with(b"{\\rtf") {
        return Some(DocFormat::Rtf);
    }
    if bytes.starts_with(&oleMagic) {
        // 具体区分 .doc / .xls / .ppt / 加密 OOXML 由隔离抽取子进程完成。
        return Some(DocFormat::Doc);
    }
    if bytes.starts_with(b"PK\x03\x04") {
        return sniffZipDocumentFormat(bytes);
    }
    if bytes[..bytes.len().min(1024)]
        .windows(7)
        .any(|w| w.starts_with(b"%PDF-") && w[5].is_ascii_digit() && w[6] == b'.')
    {
        return Some(DocFormat::Pdf);
    }
    None
}

/// 按扩展名、MIME 与零解压魔数识别需要走抽取子进程的二进制/富格式文档（不含纯文本与 CSV）。
/// 已知纯文本/代码扩展名或 MIME（含 `.csv`）直接返回 `None`，避免对源码或文本文件做魔数误判。
pub fn detectBinaryDocument(name: &str, mimeType: &str, bytes: &[u8]) -> Option<DocFormat> {
    match classifyFile(name, mimeType) {
        Some(FileKind::Document(fmt)) => fmt.isBinaryDocument().then_some(fmt),
        Some(FileKind::PlainText) => None,
        None => detectBinaryDocumentByMagic(bytes),
    }
}

/// 严格解码 UTF-8 或带 BOM 的 UTF-16LE/BE 纯文本，拒绝含 NUL 字节。
/// 纯文本维持 100 MB 上限，不受二进制文档抽取的 4 MiB 输出上限约束。
pub fn decodeTextBytes(bytes: &[u8]) -> Result<String, DocError> {
    if bytes.len() > maxInputBytes {
        return Err(DocError::tooLarge("参考文档须为不超过 100 MB 的文件"));
    }
    const invalidEncoding: &str =
        "文件不是受支持的 UTF-8 或带 BOM 的 UTF-16 文本，请先转换编码后重试";
    let text = if bytes.starts_with(&[0xff, 0xfe]) {
        let (decoded, _, hadErr) = encoding_rs::UTF_16LE.decode(&bytes[2..]);
        if hadErr {
            return Err(DocError::bad(invalidEncoding));
        }
        decoded.into_owned()
    } else if bytes.starts_with(&[0xfe, 0xff]) {
        let (decoded, _, hadErr) = encoding_rs::UTF_16BE.decode(&bytes[2..]);
        if hadErr {
            return Err(DocError::bad(invalidEncoding));
        }
        decoded.into_owned()
    } else {
        std::str::from_utf8(bytes)
            .map_err(|_| DocError::bad(invalidEncoding))?
            .to_owned()
    };
    if text.contains('\0') {
        return Err(DocError::bad(invalidEncoding));
    }
    Ok(text)
}
