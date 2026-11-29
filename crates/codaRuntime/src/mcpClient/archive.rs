//! 限量解包普通 ZIP，对应 `skillZip`。先核对目录与声明大小，再限量解压到内存，不直接落盘。
//!
//! ACT: 与 N2-D 的解包原语尚未汇合，规则对照旧实现；汇合时抽成一处。
use super::McpError;
use flate2::read::DeflateDecoder;
use std::{
    collections::{HashMap, HashSet},
    io::Read,
};

pub(crate) struct File {
    pub path: String,
    pub bytes: Vec<u8>,
    /// Unix 权限位（低 9 位）。
    pub mode: u32,
}

fn invalid(message: &str) -> McpError {
    McpError::invalid(message)
}

fn truncated() -> McpError {
    invalid("ZIP DXT 包目录无效")
}

fn bytes(data: &[u8], offset: usize, length: usize) -> Result<&[u8], McpError> {
    offset
        .checked_add(length)
        .and_then(|end| data.get(offset..end))
        .ok_or_else(truncated)
}

fn short(data: &[u8], offset: usize) -> Result<u16, McpError> {
    let raw = bytes(data, offset, 2)?;
    Ok(u16::from_le_bytes([raw[0], raw[1]]))
}

fn long(data: &[u8], offset: usize) -> Result<u32, McpError> {
    let raw = bytes(data, offset, 4)?;
    Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

/// 与 `TextDecoder` 一致：非法 UTF-8 报错，开头的 BOM 去掉。
pub(super) fn decode(data: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(data).ok()?;
    Some(text.strip_prefix('\u{feff}').unwrap_or(text))
}

/// 单个路径段在三个平台上都安全：无分隔符、控制字符、尾部点或空格，也不是设备名。
fn safeSegment(part: &str) -> bool {
    if part.is_empty()
        || part == "."
        || part == ".."
        || part.ends_with(['.', ' '])
        || part.chars().any(|c| c < ' ' || "\\/<>:\"|?*".contains(c))
    {
        return false;
    }
    let base = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_lowercase();
    if matches!(
        base.as_str(),
        "con" | "prn" | "aux" | "nul" | "conin$" | "conout$"
    ) {
        return false;
    }
    let device = base
        .strip_prefix("com")
        .or_else(|| base.strip_prefix("lpt"));
    !device.is_some_and(|number| {
        let mut chars = number.chars();
        matches!(chars.next(), Some('1'..='9' | '¹' | '²' | '³')) && chars.next().is_none()
    })
}

/// 包内相对路径。返回 `None` 表示不安全。
pub(super) fn relativePath(value: &str, directory: bool) -> Option<String> {
    let mut path = value;
    while let Some(rest) = path.strip_prefix("./") {
        path = rest.trim_start_matches('/');
    }
    if directory {
        path = path.strip_suffix('/').unwrap_or(path);
    }
    if path.is_empty() && directory {
        return Some(String::new());
    }
    (!path.is_empty() && path.encode_utf16().count() <= 1024 && path.split('/').all(safeSegment))
        .then(|| path.to_owned())
}

/// 拒绝重名与「同一路径既是文件又是目录」，比较时忽略大小写。
#[derive(Default)]
struct Paths {
    entries: HashSet<String>,
    nodes: HashMap<String, (String, bool)>,
}

impl Paths {
    fn add(&mut self, original: &str, directory: bool) -> Result<String, McpError> {
        let path = relativePath(original, directory)
            .ok_or_else(|| invalid("DXT 包包含不安全的文件路径"))?;
        if !self.entries.insert(path.to_lowercase()) {
            return Err(invalid("DXT 包包含重名文件或目录"));
        }
        let parts: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
        for index in 1..=parts.len() {
            let nested = parts[..index].join("/");
            let isDirectory = index < parts.len() || directory;
            let node = self
                .nodes
                .entry(nested.to_lowercase())
                .or_insert_with(|| (nested.clone(), isDirectory));
            if node.0 != nested || node.1 != isDirectory {
                return Err(invalid("DXT 包包含冲突的文件或目录路径"));
            }
        }
        Ok(path)
    }
}

struct Entry {
    path: String,
    directory: bool,
    size: usize,
    checksum: u32,
    deflated: bool,
    start: usize,
    end: usize,
    header: usize,
    mode: u32,
}

pub(crate) fn unzip(
    data: &[u8],
    byteLimit: usize,
    entryLimit: usize,
) -> Result<Vec<File>, McpError> {
    let last = data
        .len()
        .checked_sub(22)
        .ok_or_else(|| invalid("ZIP DXT 包结尾无效"))?;
    let end = (data.len().saturating_sub(65557)..=last)
        .rev()
        .find(|&end| {
            long(data, end).is_ok_and(|signature| signature == 0x0605_4b50)
                && short(data, end + 20)
                    .is_ok_and(|comment| end + 22 + usize::from(comment) == data.len())
        })
        .ok_or_else(|| invalid("ZIP DXT 包结尾无效"))?;
    let count = short(data, end + 10)?;
    let start = long(data, end + 16)? as usize;
    if short(data, end + 4)? != 0
        || short(data, end + 6)? != 0
        || short(data, end + 8)? != count
        || count == 0xffff
        || start.checked_add(long(data, end + 12)? as usize) != Some(end)
    {
        return Err(invalid("请使用未分卷的普通 ZIP DXT 包，不支持 ZIP64"));
    }
    let count = usize::from(count);
    if count > entryLimit {
        return Err(invalid("DXT 包的文件和目录数量超过上限"));
    }
    let mut paths = Paths::default();
    let mut entries = Vec::with_capacity(count);
    let mut total = 0usize;
    let mut offset = start;
    for _ in 0..count {
        if offset + 46 > end || long(data, offset)? != 0x0201_4b50 {
            return Err(truncated());
        }
        let flags = short(data, offset + 8)?;
        let method = short(data, offset + 10)?;
        let checksum = long(data, offset + 16)?;
        let compressed = long(data, offset + 20)?;
        let size = long(data, offset + 24)?;
        let nameLength = usize::from(short(data, offset + 28)?);
        let next = offset
            + 46
            + nameLength
            + usize::from(short(data, offset + 30)?)
            + usize::from(short(data, offset + 32)?);
        let header = long(data, offset + 42)? as usize;
        if next > end || header.saturating_add(30) > start || short(data, offset + 34)? != 0 {
            return Err(invalid("ZIP DXT 包文件头无效"));
        }
        if flags & !0x080e != 0 || !matches!(method, 0 | 8) {
            return Err(invalid("ZIP DXT 包不能加密，仅支持存储或 Deflate 压缩"));
        }
        let name = bytes(data, offset + 46, nameLength)?;
        let original = decode(name).ok_or_else(|| invalid("DXT 包文件名不是有效的 UTF-8"))?;
        let attributes = long(data, offset + 38)?;
        let kind = (attributes >> 16) & 0xf000;
        let directory = original.ends_with('/') || attributes & 0x10 != 0 || kind == 0x4000;
        // 软链接、硬链接占位、设备等特殊文件一律拒绝。
        if !matches!(kind, 0 | 0x4000 | 0x8000) {
            return Err(invalid("ZIP DXT 包不能包含链接、设备或其他特殊文件"));
        }
        let path = paths.add(original, directory)?;
        total = total.saturating_add(size as usize);
        if size == u32::MAX || compressed == u32::MAX || total > byteLimit {
            return Err(McpError::new(
                413,
                format!("DXT 包解压后不能超过 {} MB", byteLimit / 1024 / 1024),
            ));
        }
        if directory && size != 0 || method == 0 && compressed != size {
            return Err(invalid("ZIP DXT 包文件大小无效"));
        }
        let inconsistent = || invalid("ZIP DXT 包条目不一致");
        if long(data, header)? != 0x0403_4b50
            || short(data, header + 6)? != flags
            || short(data, header + 8)? != method
            || usize::from(short(data, header + 26)?) != nameLength
        {
            return Err(inconsistent());
        }
        let content = header + 30 + nameLength + usize::from(short(data, header + 28)?);
        let finish = content.saturating_add(compressed as usize);
        if finish > start || bytes(data, header + 30, nameLength)? != name {
            return Err(inconsistent());
        }
        if flags & 8 == 0
            && (long(data, header + 14)? != checksum
                || long(data, header + 18)? != compressed
                || long(data, header + 22)? != size)
        {
            return Err(invalid("ZIP DXT 包条目大小或校验值不一致"));
        }
        entries.push(Entry {
            path,
            directory,
            size: size as usize,
            checksum,
            deflated: method == 8,
            start: content,
            end: finish,
            header,
            mode: (attributes >> 16) & 0o777,
        });
        offset = next;
    }
    if offset != end {
        return Err(invalid("ZIP DXT 包目录长度不一致"));
    }
    entries.sort_by_key(|entry| entry.header);
    let mut files = Vec::new();
    let mut previousEnd = 0;
    for entry in entries {
        if entry.header < previousEnd {
            return Err(invalid("ZIP DXT 包包含重叠条目"));
        }
        previousEnd = entry.end;
        let raw = data.get(entry.start..entry.end).ok_or_else(truncated)?;
        let content = if entry.deflated {
            let limit = entry.size.max(1);
            let mut content = Vec::new();
            DeflateDecoder::new(raw)
                .take(limit as u64 + 1)
                .read_to_end(&mut content)
                .ok()
                .filter(|_| content.len() <= limit)
                .ok_or_else(|| invalid("ZIP DXT 包损坏或实际解压大小超过声明值"))?;
            content
        } else {
            raw.to_vec()
        };
        if content.len() != entry.size || crc32fast::hash(&content) != entry.checksum {
            return Err(invalid("ZIP DXT 包文件大小或校验值错误"));
        }
        let base = entry.path.rsplit('/').next().unwrap_or_default();
        if !entry.directory && !entry.path.starts_with("__MACOSX/") && base != ".DS_Store" {
            files.push(File {
                path: entry.path,
                bytes: content,
                mode: entry.mode,
            });
        }
    }
    Ok(files)
}
