//! ZIP 编解码和 TAR 解包。不同安装入口传入各自的字节和条目上限，不接触安装目录。
use super::{installError::InstallerError, metadata::reservedPluginNames};
use flate2::{
    Compression,
    read::{DeflateDecoder, GzDecoder},
    write::DeflateEncoder,
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::{Read, Write},
};

pub(crate) const maxArchiveEntries: usize = 2000;

fn safeArchiveSegment(part: &str) -> bool {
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
        .to_ascii_lowercase();
    !reservedPluginNames.contains(&base.as_str())
}

fn normalizeArchivePath(raw: &str, isDir: bool) -> Result<String, InstallerError> {
    let mut path = raw;
    while let Some(rest) = path.strip_prefix("./") {
        path = rest.trim_start_matches('/');
    }
    if isDir {
        path = path.strip_suffix('/').unwrap_or(path);
    }
    if path.is_empty() && isDir {
        return Ok(String::new());
    }
    if path.is_empty()
        || path.encode_utf16().count() > 1024
        || !path.split('/').all(safeArchiveSegment)
    {
        return Err(InstallerError::bad("归档包包含不安全的文件路径"));
    }
    Ok(path.to_owned())
}

#[derive(Default)]
struct ArchivePathGuard {
    entries: HashSet<String>,
    nodes: HashMap<String, (String, bool)>,
}

impl ArchivePathGuard {
    fn add(&mut self, original: &str, isDir: bool) -> Result<String, InstallerError> {
        let path = normalizeArchivePath(original, isDir)?;
        if !self.entries.insert(path.to_ascii_lowercase()) {
            return Err(InstallerError::bad("归档包包含重名文件或目录"));
        }
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        for index in 1..=parts.len() {
            let nested = parts[..index].join("/");
            let dirFlag = index < parts.len() || isDir;
            let node = self
                .nodes
                .entry(nested.to_ascii_lowercase())
                .or_insert_with(|| (nested.clone(), dirFlag));
            if node.0 != nested || node.1 != dirFlag {
                return Err(InstallerError::bad("归档包包含冲突的文件或目录路径"));
            }
        }
        Ok(path)
    }
}

fn readLe16(data: &[u8], offset: usize) -> Result<u16, InstallerError> {
    let slice = data
        .get(offset..offset + 2)
        .ok_or_else(|| InstallerError::bad("ZIP 归档格式无效"))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn readLe32(data: &[u8], offset: usize) -> Result<u32, InstallerError> {
    let slice = data
        .get(offset..offset + 4)
        .ok_or_else(|| InstallerError::bad("ZIP 归档格式无效"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// 限量安全解包普通 ZIP（拒绝 ZIP64、加密、符号链接、重叠条目、路径穿越与大小写冲突）。
pub(crate) fn unpackZip(
    data: &[u8],
    byteLimit: usize,
    entryLimit: usize,
) -> Result<BTreeMap<String, Vec<u8>>, InstallerError> {
    let last = data
        .len()
        .checked_sub(22)
        .ok_or_else(|| InstallerError::bad("ZIP 归档结尾无效"))?;
    let end = (data.len().saturating_sub(65557)..=last)
        .rev()
        .find(|&pos| {
            readLe32(data, pos).is_ok_and(|sig| sig == 0x0605_4b50)
                && readLe16(data, pos + 20)
                    .is_ok_and(|comment| pos + 22 + usize::from(comment) == data.len())
        })
        .ok_or_else(|| InstallerError::bad("ZIP 归档结尾无效"))?;
    let count = readLe16(data, end + 10)?;
    let start = readLe32(data, end + 16)? as usize;
    if readLe16(data, end + 4)? != 0
        || readLe16(data, end + 6)? != 0
        || readLe16(data, end + 8)? != count
        || count == 0xffff
        || start.checked_add(readLe32(data, end + 12)? as usize) != Some(end)
    {
        return Err(InstallerError::bad(
            "请使用未分卷的普通 ZIP 包，不支持 ZIP64",
        ));
    }
    let count = usize::from(count);
    if count > entryLimit {
        return Err(InstallerError::bad(format!(
            "归档包最多包含 {entryLimit} 个文件和目录"
        )));
    }
    struct ZipItem {
        path: String,
        directory: bool,
        size: usize,
        checksum: u32,
        deflated: bool,
        start: usize,
        end: usize,
        header: usize,
    }
    let mut guard = ArchivePathGuard::default();
    let mut items = Vec::with_capacity(count);
    let mut total = 0usize;
    let mut offset = start;
    for _ in 0..count {
        if offset + 46 > end || readLe32(data, offset)? != 0x0201_4b50 {
            return Err(InstallerError::bad("ZIP 目录无效"));
        }
        let flags = readLe16(data, offset + 8)?;
        let method = readLe16(data, offset + 10)?;
        let checksum = readLe32(data, offset + 16)?;
        let compressed = readLe32(data, offset + 20)?;
        let size = readLe32(data, offset + 24)?;
        let nameLen = usize::from(readLe16(data, offset + 28)?);
        let extraLen = usize::from(readLe16(data, offset + 30)?);
        let commentLen = usize::from(readLe16(data, offset + 32)?);
        let next = offset + 46 + nameLen + extraLen + commentLen;
        let header = readLe32(data, offset + 42)? as usize;
        if next > end || header.saturating_add(30) > start || readLe16(data, offset + 34)? != 0 {
            return Err(InstallerError::bad("ZIP 文件头无效"));
        }
        if flags & !0x080e != 0 || !matches!(method, 0 | 8) {
            return Err(InstallerError::bad(
                "ZIP 包不能加密，仅支持存储或 Deflate 压缩",
            ));
        }
        let nameSlice = data
            .get(offset + 46..offset + 46 + nameLen)
            .ok_or_else(|| InstallerError::bad("ZIP 文件名越界"))?;
        let original = std::str::from_utf8(nameSlice)
            .map_err(|_| InstallerError::bad("ZIP 文件名不是有效的 UTF-8"))?
            .trim_start_matches('\u{feff}');
        let attrs = readLe32(data, offset + 38)?;
        let kind = (attrs >> 16) & 0xf000;
        let directory = original.ends_with('/') || (attrs & 0x10 != 0) || kind == 0x4000;
        if !matches!(kind, 0 | 0x4000 | 0x8000) {
            return Err(InstallerError::bad(
                "ZIP 包不能包含链接、设备或其他特殊文件",
            ));
        }
        let path = guard.add(original, directory)?;
        total = total.saturating_add(size as usize);
        if size == u32::MAX || compressed == u32::MAX || total > byteLimit {
            return Err(InstallerError::tooLarge(format!(
                "ZIP 包解压后不能超过 {} MB",
                byteLimit / 1024 / 1024
            )));
        }
        if (directory && size != 0) || (method == 0 && compressed != size) {
            return Err(InstallerError::bad("ZIP 文件大小无效"));
        }
        if readLe32(data, header)? != 0x0403_4b50
            || readLe16(data, header + 6)? != flags
            || readLe16(data, header + 8)? != method
            || usize::from(readLe16(data, header + 26)?) != nameLen
        {
            return Err(InstallerError::bad("ZIP 条目头不一致"));
        }
        let contentStart = header + 30 + nameLen + usize::from(readLe16(data, header + 28)?);
        let contentEnd = contentStart.saturating_add(compressed as usize);
        if contentEnd > start || data.get(header + 30..header + 30 + nameLen) != Some(nameSlice) {
            return Err(InstallerError::bad("ZIP 条目数据越界或文件名不一致"));
        }
        if flags & 8 == 0
            && (readLe32(data, header + 14)? != checksum
                || readLe32(data, header + 18)? != compressed
                || readLe32(data, header + 22)? != size)
        {
            return Err(InstallerError::bad("ZIP 条目大小或校验值不一致"));
        }
        items.push(ZipItem {
            path,
            directory,
            size: size as usize,
            checksum,
            deflated: method == 8,
            start: contentStart,
            end: contentEnd,
            header,
        });
        offset = next;
    }
    if offset != end {
        return Err(InstallerError::bad("ZIP 目录长度不一致"));
    }
    items.sort_by_key(|item| item.header);
    let mut result = BTreeMap::new();
    let mut prevEnd = 0usize;
    for item in items {
        if item.header < prevEnd {
            return Err(InstallerError::bad("ZIP 包包含重叠条目"));
        }
        prevEnd = item.end;
        let raw = data
            .get(item.start..item.end)
            .ok_or_else(|| InstallerError::bad("ZIP 条目截断"))?;
        let content = if item.deflated {
            let limit = item.size.max(1);
            let mut out = Vec::new();
            DeflateDecoder::new(raw)
                .take(limit as u64 + 1)
                .read_to_end(&mut out)
                .ok()
                .filter(|_| out.len() <= limit)
                .ok_or_else(|| InstallerError::bad("ZIP 包损坏或实际解压大小超过声明值"))?;
            out
        } else {
            raw.to_vec()
        };
        if content.len() != item.size || crc32fast::hash(&content) != item.checksum {
            return Err(InstallerError::bad("ZIP 文件大小或 CRC-32 校验失败"));
        }
        let base = item.path.rsplit('/').next().unwrap_or_default();
        if !item.directory && !item.path.starts_with("__MACOSX/") && base != ".DS_Store" {
            result.insert(item.path, content);
        }
    }
    Ok(result)
}

/// 生成标准普通 Deflate ZIP（非 ZIP64，UTF-8 文件名标记 0x0800）。
pub(crate) fn packZip(entries: &BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>, InstallerError> {
    if entries.len() > maxArchiveEntries {
        return Err(InstallerError::bad("ZIP 条目过多"));
    }
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (path, content) in entries {
        let nameBytes = path.as_bytes();
        let nameLen =
            u16::try_from(nameBytes.len()).map_err(|_| InstallerError::bad("ZIP 文件名过长"))?;
        let rawSize =
            u32::try_from(content.len()).map_err(|_| InstallerError::tooLarge("ZIP 条目过大"))?;
        let crc = crc32fast::hash(content);
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::new(6));
        encoder
            .write_all(content)
            .map_err(|e| InstallerError::gateway(500, format!("ZIP 压缩失败：{e}")))?;
        let compressed = encoder
            .finish()
            .map_err(|e| InstallerError::gateway(500, format!("ZIP 压缩失败：{e}")))?;
        let compSize = u32::try_from(compressed.len())
            .map_err(|_| InstallerError::tooLarge("ZIP 压缩数据过大"))?;
        let localOffset = u32::try_from(out.len())
            .map_err(|_| InstallerError::tooLarge("ZIP 总大小超出普通 ZIP 上限"))?;
        let flags: u16 = 0x0800; // UTF-8
        let method: u16 = 8; // Deflate

        // Local file header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&compSize.to_le_bytes());
        out.extend_from_slice(&rawSize.to_le_bytes());
        out.extend_from_slice(&nameLen.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(nameBytes);
        out.extend_from_slice(&compressed);

        // Central directory header
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&((3u16 << 8) | 20u16).to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&flags.to_le_bytes());
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&compSize.to_le_bytes());
        central.extend_from_slice(&rawSize.to_le_bytes());
        central.extend_from_slice(&nameLen.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        let externalAttrs: u32 = (0o100_644u32) << 16;
        central.extend_from_slice(&externalAttrs.to_le_bytes());
        central.extend_from_slice(&localOffset.to_le_bytes());
        central.extend_from_slice(nameBytes);
    }
    let cdOffset =
        u32::try_from(out.len()).map_err(|_| InstallerError::tooLarge("ZIP 总大小超出上限"))?;
    let cdSize =
        u32::try_from(central.len()).map_err(|_| InstallerError::tooLarge("ZIP 目录超出上限"))?;
    let count = u16::try_from(entries.len()).map_err(|_| InstallerError::bad("ZIP 条目过多"))?;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cdSize.to_le_bytes());
    out.extend_from_slice(&cdOffset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

/// 限量安全解包普通 USTAR `.tar` / `.tar.gz` / `.tgz`（拒绝链接、设备与 PAX/GNU 扩展）。
pub(crate) fn unpackTarArchive(
    bytes: &[u8],
    byteLimit: usize,
    entryLimit: usize,
) -> Result<BTreeMap<String, Vec<u8>>, InstallerError> {
    let owned: Vec<u8>;
    let tar: &[u8] = if bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        let mut out = Vec::new();
        GzDecoder::new(bytes)
            .take(byteLimit as u64 + 1)
            .read_to_end(&mut out)
            .map_err(|_| InstallerError::bad("技能压缩包损坏"))?;
        if out.len() > byteLimit {
            return Err(InstallerError::tooLarge("技能包解压后不能超过 20 MB"));
        }
        owned = out;
        &owned
    } else {
        bytes
    };
    if tar.len() > byteLimit || !tar.len().is_multiple_of(512) {
        return Err(InstallerError::bad("技能压缩包无效或解压后超过 20 MB"));
    }
    let field = |header: &[u8], start: usize, len: usize| -> Result<String, InstallerError> {
        let slice = &header[start..start + len];
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        let text = std::str::from_utf8(&slice[..end])
            .map_err(|_| InstallerError::bad("技能包文件名不是有效的 UTF-8"))?;
        Ok(text.to_owned())
    };
    let mut guard = ArchivePathGuard::default();
    let mut result = BTreeMap::new();
    let mut offset = 0usize;
    let mut count = 0usize;
    while offset < tar.len() {
        let header = &tar[offset..offset + 512];
        if header.iter().all(|&b| b == 0) {
            if tar[offset..].iter().any(|&b| b != 0) {
                return Err(InstallerError::bad("技能包结尾包含额外数据"));
            }
            break;
        }
        count += 1;
        if count > entryLimit {
            return Err(InstallerError::bad(format!(
                "技能包最多包含 {entryLimit} 个文件和目录"
            )));
        }
        let checksumStr = field(header, 148, 8)?;
        let checksumTrim = checksumStr.trim();
        let expected = u32::from_str_radix(checksumTrim, 8)
            .map_err(|_| InstallerError::bad("技能包文件头无效"))?;
        let sum: u32 = header
            .iter()
            .enumerate()
            .map(|(i, &b)| {
                if (148..156).contains(&i) {
                    32u32
                } else {
                    u32::from(b)
                }
            })
            .sum();
        if expected != sum {
            return Err(InstallerError::bad("技能包文件头校验失败"));
        }
        let sizeStr = field(header, 124, 12)?;
        let size = usize::from_str_radix(sizeStr.trim(), 8)
            .map_err(|_| InstallerError::bad("技能包文件大小无效"))?;
        let typeflag = header[156];
        let isDir = typeflag == b'5';
        if !matches!(typeflag, 0 | b'0' | b'5') {
            return Err(InstallerError::bad(
                "技能包不能包含链接、设备或 PAX/GNU 扩展条目，请使用普通 tar 格式",
            ));
        }
        let padded = size.div_ceil(512) * 512;
        if (isDir && size != 0) || offset + 512 + padded > tar.len() {
            return Err(InstallerError::bad("技能包文件大小无效"));
        }
        let magic = field(header, 257, 6)?;
        let prefix = if magic == "ustar" {
            field(header, 345, 155)?
        } else {
            String::new()
        };
        let name = field(header, 0, 100)?;
        let original = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let path = guard.add(&original, isDir)?;
        if !isDir {
            let content = tar[offset + 512..offset + 512 + size].to_vec();
            result.insert(path, content);
        }
        offset += 512 + padded;
    }
    Ok(result)
}
