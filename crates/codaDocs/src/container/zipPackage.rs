//! 安全 ZIP 容器：预检、按需单条目解压、未改条目 `raw_copy_file` 原样拷贝写回与 >4 MiB 并行分块 Deflate。
//!
//! 遵循 `docs/codaDocsCoreDesign.md` §3.1（`CDC-D1`）：
//! - 条目数 ≤ 10,000；单条目声明/实际解压 ≤ 64 MiB；总解压 ≤ 256 MiB（解压期二次 `Read::take(limit + 1)` 计数）；
//! - 拒绝加密位、路径穿越（`..`、反斜杠、驱动器前缀、NUL）；
//! - 拒绝按 OPC 规则（ASCII 不区分大小写、统一 `/`、去前导 `/`）规范化后重名的条目；
//! - 拒绝本地文件头与中央目录不一致的条目（名称、压缩方法、压缩/未压缩长度与 CRC32）。

use crate::{
    error::DocError,
    format::{maxZipEntries, maxZipEntryUncompressedBytes, maxZipTotalUncompressedBytes},
};
use flate2::{Compress, Compression, FlushCompress, Status};
use rayon::prelude::*;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{self, Cursor, Read, Seek, SeekFrom, Write},
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

/// 大部件并行分块 Deflate 阈值（4 MiB）。
pub const parallelDeflateThresholdBytes: usize = 4 * 1024 * 1024;
/// 并行分块 Deflate 单块大小（1 MiB）。
const parallelDeflateChunkBytes: usize = 1024 * 1024;

/// 已压缩媒体扩展名：写回时直接用 `Stored`，避免重复压缩浪费 CPU。
const precompressedExtensions: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "avif", "mp3", "mp4", "m4a", "aac", "ogg", "opus", "webm",
    "mov", "woff2", "zip",
];

/// 按 OPC 规则规范化部件名（统一 `/`、去前导 `/`、ASCII 小写），拒绝路径穿越、反斜杠、驱动器前缀与 NUL。
pub fn normalizeOpcPartName(raw: &str) -> Result<String, DocError> {
    if raw.is_empty()
        || raw.contains('\0')
        || raw.contains('\\')
        || (raw.len() >= 2 && raw.as_bytes()[0].is_ascii_alphabetic() && raw.as_bytes()[1] == b':')
    {
        return Err(DocError::new(
            400,
            "MALFORMED",
            "文档包含非法路径条目，已拒绝解析",
        ));
    }
    let trimmed = raw.trim_start_matches('/');
    if trimmed.is_empty() {
        return Err(DocError::new(
            400,
            "MALFORMED",
            "文档包含空路径条目，已拒绝解析",
        ));
    }
    let mut parts = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            return Err(DocError::new(
                400,
                "MALFORMED",
                "文档包含非法路径条目，已拒绝解析",
            ));
        }
        if seg == ".." {
            return Err(DocError::new(
                400,
                "MALFORMED",
                "文档包含路径穿越条目，已拒绝解析",
            ));
        }
        parts.push(seg.to_ascii_lowercase());
    }
    Ok(parts.join("/"))
}

/// 校验单个原始 ZIP 条目名（中央目录层面）并返回规范化 OPC 键。
fn validateZipEntryName(rawBytes: &[u8]) -> Result<(String, String), DocError> {
    if rawBytes.contains(&0) {
        return Err(DocError::new(
            400,
            "MALFORMED",
            "文档包含非法路径条目，已拒绝解析",
        ));
    }
    let raw = std::str::from_utf8(rawBytes)
        .map_err(|_| DocError::new(400, "MALFORMED", "文档包含非 UTF-8 部件名称"))?;
    // 允许目录条目（末尾 `/`），校验其主体不含穿越。
    let isDir = raw.ends_with('/');
    let body = if isDir {
        raw.trim_end_matches('/')
    } else {
        raw
    };
    if body.is_empty() && isDir {
        return Err(DocError::new(
            400,
            "MALFORMED",
            "文档包含非法目录条目，已拒绝解析",
        ));
    }
    let norm = normalizeOpcPartName(body)?;
    let key = if isDir { format!("{norm}/") } else { norm };
    Ok((raw.to_owned(), key))
}

fn compressionMethodCode(method: CompressionMethod) -> Option<u16> {
    match method {
        CompressionMethod::Stored => Some(0),
        CompressionMethod::Deflated => Some(8),
        _ => None,
    }
}

fn isPrecompressedEntry(name: &str) -> bool {
    name.rsplit('.')
        .next()
        .is_some_and(|ext| precompressedExtensions.contains(&ext.to_ascii_lowercase().as_str()))
}

/// ZIP 中央目录条目索引元数据。
#[derive(Debug, Clone)]
pub struct ZipEntryInfo {
    pub index: usize,
    pub originalName: String,
    pub normalizedKey: String,
    pub compressedSize: u64,
    pub uncompressedSize: u64,
    pub crc32: u32,
    pub isDir: bool,
}

struct PreflightEntry {
    info: ZipEntryInfo,
    headerStart: u64,
    rawNameBytes: Vec<u8>,
    methodCode: Option<u16>,
}

/// 修改计划：指定替换、新增或删除的部件；未在计划中的条目将通过 `raw_copy_file` 逐字节原样拷贝。
#[derive(Debug, Default, Clone)]
pub struct PatchPlan {
    /// 键为规范化 OPC 路径（无前导 `/`、ASCII 小写），值为新字节内容；写回时保留原条目大小写名称。
    pub replace: BTreeMap<String, Vec<u8>>,
    /// 新增部件 `(规范路径如 "docProps/core.xml", 字节)`；若包中已存在同名条目则按替换处理。
    pub insert: Vec<(String, Vec<u8>)>,
    /// 删除部件的规范化 OPC 路径集合。
    pub remove: BTreeSet<String>,
}

impl PatchPlan {
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记替换或新增部件（自动校验路径安全）。
    pub fn setPart(&mut self, partPath: &str, bytes: Vec<u8>) -> Result<(), DocError> {
        let key = normalizeOpcPartName(partPath)?;
        self.remove.remove(&key);
        let canonical = partPath.trim_start_matches('/').to_owned();
        self.replace.insert(key.clone(), bytes.clone());
        // 同步记入 insert 队列，若原包中不存在该条目则作为新增写出。
        if let Some(existing) = self
            .insert
            .iter_mut()
            .find(|(p, _)| p.eq_ignore_ascii_case(&canonical))
        {
            existing.1 = bytes;
        } else {
            self.insert.push((canonical, bytes));
        }
        Ok(())
    }

    /// 登记删除部件。
    pub fn removePart(&mut self, partPath: &str) -> Result<(), DocError> {
        let key = normalizeOpcPartName(partPath)?;
        self.replace.remove(&key);
        self.insert
            .retain(|(p, _)| normalizeOpcPartName(p).ok().as_deref() != Some(key.as_str()));
        self.remove.insert(key);
        Ok(())
    }

    pub fn isEmpty(&self) -> bool {
        self.replace.is_empty() && self.insert.is_empty() && self.remove.is_empty()
    }
}

/// 经过完整安全预检的按需 ZIP 文档容器。
pub struct ZipPackage<R: Read + Seek> {
    archive: ZipArchive<R>,
    entries: Vec<ZipEntryInfo>,
    indexByKey: HashMap<String, usize>,
    totalDeclaredUncompressed: u64,
}

impl<R: Read + Seek> ZipPackage<R> {
    /// 打开并执行完整安全预检：条目数、解压体积、加密位、路径穿越、OPC 重名、本地头与中央目录一致性。
    pub fn open(reader: R) -> Result<Self, DocError> {
        let mut archive = ZipArchive::new(reader)
            .map_err(|_| DocError::new(400, "MALFORMED", "ZIP 文档损坏或无法解析"))?;

        let count = archive.len();
        if count > maxZipEntries {
            return Err(DocError::tooLarge(format!(
                "文档条目数超过上限（{maxZipEntries}）"
            )));
        }

        let mut preflight = Vec::with_capacity(count);
        let mut indexByKey = HashMap::with_capacity(count);
        let mut totalDeclared = 0u64;

        for idx in 0..count {
            let raw = archive
                .by_index_raw(idx)
                .map_err(|_| DocError::new(400, "MALFORMED", "读取 ZIP 中央目录条目失败"))?;

            if raw.encrypted() {
                return Err(DocError::encrypted(
                    "文档已加密，请先解除密码保护后重试",
                ));
            }
            let rawNameBytes = raw.name_raw().to_vec();
            let (originalName, normalizedKey) = validateZipEntryName(&rawNameBytes)?;
            let isDir = originalName.ends_with('/');

            if indexByKey.contains_key(&normalizedKey) {
                return Err(DocError::new(
                    400,
                    "MALFORMED",
                    format!("文档包含重复部件名（忽略大小写冲突）：{originalName}"),
                ));
            }

            let uncomp = raw.size();
            if uncomp > maxZipEntryUncompressedBytes {
                return Err(DocError::tooLarge(format!(
                    "文档内单个部件超过解压上限（64 MiB）：{originalName}"
                )));
            }
            totalDeclared = totalDeclared.saturating_add(uncomp);
            if totalDeclared > maxZipTotalUncompressedBytes {
                return Err(DocError::tooLarge("文档总解压体积超过安全上限（256 MiB）"));
            }

            let info = ZipEntryInfo {
                index: idx,
                originalName,
                normalizedKey: normalizedKey.clone(),
                compressedSize: raw.compressed_size(),
                uncompressedSize: uncomp,
                crc32: raw.crc32(),
                isDir,
            };
            let headerStart = raw.header_start();
            let methodCode = compressionMethodCode(raw.compression());
            indexByKey.insert(normalizedKey, idx);
            preflight.push(PreflightEntry {
                info,
                headerStart,
                rawNameBytes,
                methodCode,
            });
        }

        // 逐条核对本地文件头（LFH）与中央目录（CD）一致性（按偏移顺序顺序读盘，减少随机寻道）。
        let mut reader = archive.into_inner();
        verifyLocalHeaders(&mut reader, &preflight)?;

        let archive = ZipArchive::new(reader)
            .map_err(|_| DocError::new(400, "MALFORMED", "重新打开 ZIP 容器失败"))?;
        let entries = preflight.into_iter().map(|p| p.info).collect();

        Ok(Self {
            archive,
            entries,
            indexByKey,
            totalDeclaredUncompressed: totalDeclared,
        })
    }

    pub fn entries(&self) -> &[ZipEntryInfo] {
        &self.entries
    }

    pub fn totalDeclaredUncompressed(&self) -> u64 {
        self.totalDeclaredUncompressed
    }

    /// 按 OPC 规范名查询条目信息（不区分大小写）。
    pub fn entryInfo(&self, partPath: &str) -> Option<&ZipEntryInfo> {
        let key = normalizeOpcPartName(partPath).ok()?;
        let &idx = self.indexByKey.get(&key)?;
        self.entries.get(idx)
    }

    /// 按需读取单个部件（受 64 MiB 单条目上限与 `Read::take(limit + 1)` 二次计数保护，并复核 CRC32 与未压缩长度）。
    pub fn readEntry(&mut self, partPath: &str) -> Result<Option<Vec<u8>>, DocError> {
        self.readEntryBounded(partPath, maxZipEntryUncompressedBytes as usize)
    }

    /// 按需读取单个部件（自定义字节上限，最高不超过 64 MiB）。
    pub fn readEntryBounded(
        &mut self,
        partPath: &str,
        limit: usize,
    ) -> Result<Option<Vec<u8>>, DocError> {
        let key = normalizeOpcPartName(partPath)?;
        let Some(&idx) = self.indexByKey.get(&key) else {
            return Ok(None);
        };
        let expected = &self.entries[idx];
        let effectiveLimit = limit.min(maxZipEntryUncompressedBytes as usize);
        if expected.uncompressedSize > effectiveLimit as u64 {
            return Err(DocError::tooLarge(format!(
                "部件 {} 超出读取上限",
                expected.originalName
            )));
        }

        let file = self
            .archive
            .by_index(idx)
            .map_err(|_| DocError::new(400, "MALFORMED", "解压文档部件失败"))?;
        let cap = (expected.uncompressedSize as usize).min(effectiveLimit).min(4 * 1024 * 1024);
        let mut buf = Vec::with_capacity(cap);
        file.take((effectiveLimit as u64).saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|_| DocError::new(400, "MALFORMED", "解压文档部件失败或校验和不匹配"))?;

        if buf.len() > effectiveLimit {
            return Err(DocError::tooLarge("文档部件实际解压体积超过安全上限"));
        }
        if buf.len() as u64 != expected.uncompressedSize {
            return Err(DocError::new(
                400,
                "MALFORMED",
                "文档部件实际长度与中央目录声明不一致",
            ));
        }
        let actualCrc = crc32fast::hash(&buf);
        if actualCrc != expected.crc32 {
            return Err(DocError::new(
                400,
                "MALFORMED",
                "文档部件 CRC32 校验不一致",
            ));
        }
        Ok(Some(buf))
    }

    /// 应用 `PatchPlan` 并流式写出新 ZIP（目标支持 `Seek`）：
    /// - 未改条目走 `raw_copy_file` 原样拷贝压缩字节、CRC32 与元数据；
    /// - 已压缩媒体走 `Stored`；
    /// - 超过 4 MiB 的改动部件走 1 MiB 并行分块 Deflate + CRC 合并；
    /// - 其余改动部件常规 Deflate 写回。
    pub fn writePatchedTo<W: Write + Seek>(
        &mut self,
        plan: &PatchPlan,
        output: W,
    ) -> Result<W, DocError> {
        let mut writer = ZipWriter::new(output);
        self.writePatchedInto(&mut writer, plan, false)?;
        writer
            .finish()
            .map_err(|_| DocError::bad("封包写回文档失败"))
    }

    /// 面向不可 `Seek` 输出流（如会话子进程 stdout 分块帧）的流式写出：
    /// 所有条目均经 `raw_copy_file` 直接写入含精确 CRC32 与长度的本地头，既无需回溯也不产生数据描述符。
    pub fn writePatchedToStream<W: Write>(
        &mut self,
        plan: &PatchPlan,
        output: W,
    ) -> Result<W, DocError> {
        let mut writer = ZipWriter::new_stream(output);
        self.writePatchedInto(&mut writer, plan, true)?;
        writer
            .finish()
            .map(|sw| sw.into_inner())
            .map_err(|_| DocError::bad("流式封包写回文档失败"))
    }

    fn writePatchedInto<W: Write + Seek>(
        &mut self,
        writer: &mut ZipWriter<W>,
        plan: &PatchPlan,
        streaming: bool,
    ) -> Result<(), DocError> {
        let mut writtenKeys = BTreeSet::new();

        for idx in 0..self.entries.len() {
            let key = self.entries[idx].normalizedKey.clone();
            let origName = self.entries[idx].originalName.clone();
            if plan.remove.contains(&key) {
                continue;
            }
            if let Some(newBytes) = plan.replace.get(&key) {
                if streaming {
                    writeEntryRawCopy(writer, &origName, newBytes)?;
                } else {
                    writeEntryOptimized(writer, &origName, newBytes)?;
                }
                writtenKeys.insert(key);
            } else {
                let raw = self
                    .archive
                    .by_index_raw(idx)
                    .map_err(|_| DocError::new(400, "MALFORMED", "读取原始 ZIP 条目失败"))?;
                writer
                    .raw_copy_file(raw)
                    .map_err(|_| DocError::bad("原样拷贝未修改文档部件失败"))?;
                writtenKeys.insert(key);
            }
        }

        for (partPath, bytes) in &plan.insert {
            let key = normalizeOpcPartName(partPath)?;
            if writtenKeys.contains(&key) || plan.remove.contains(&key) {
                continue;
            }
            let cleanName = partPath.trim_start_matches('/');
            if streaming {
                writeEntryRawCopy(writer, cleanName, bytes)?;
            } else {
                writeEntryOptimized(writer, cleanName, bytes)?;
            }
            writtenKeys.insert(key);
        }

        Ok(())
    }
}

/// 校验每个条目的本地文件头与中央目录字段是否一致，防查看/写回解析差分。
fn verifyLocalHeaders<R: Read + Seek>(
    reader: &mut R,
    entries: &[PreflightEntry],
) -> Result<(), DocError> {
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_unstable_by_key(|&i| entries[i].headerStart);

    let mut header = [0u8; 30];
    let mut nameBuf = Vec::new();
    for idx in order {
        let entry = &entries[idx];
        reader
            .seek(SeekFrom::Start(entry.headerStart))
            .map_err(|_| DocError::new(400, "MALFORMED", "定位 ZIP 本地文件头失败"))?;
        reader
            .read_exact(&mut header)
            .map_err(|_| DocError::new(400, "MALFORMED", "读取 ZIP 本地文件头失败"))?;

        let sig = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        if sig != 0x0403_4b50 {
            return Err(DocError::new(
                400,
                "MALFORMED",
                "ZIP 本地文件头签名无效",
            ));
        }
        let localFlags = u16::from_le_bytes([header[6], header[7]]);
        if localFlags & 0x0001 != 0 {
            return Err(DocError::encrypted("文档已加密，请先解除密码保护后重试"));
        }
        let localMethod = u16::from_le_bytes([header[8], header[9]]);
        if let Some(cdMethod) = entry.methodCode
            && localMethod != cdMethod
        {
            return Err(DocError::new(
                400,
                "MALFORMED",
                "ZIP 本地文件头与中央目录的压缩方式不一致",
            ));
        }
        let localCrc = u32::from_le_bytes([header[14], header[15], header[16], header[17]]);
        let localComp = u32::from_le_bytes([header[18], header[19], header[20], header[21]]);
        let localUncomp = u32::from_le_bytes([header[22], header[23], header[24], header[25]]);
        let localNameLen = usize::from(u16::from_le_bytes([header[26], header[27]]));

        if localNameLen != entry.rawNameBytes.len() {
            return Err(DocError::new(
                400,
                "MALFORMED",
                "ZIP 本地文件头与中央目录的部件名称不一致",
            ));
        }
        nameBuf.resize(localNameLen, 0);
        reader
            .read_exact(&mut nameBuf)
            .map_err(|_| DocError::new(400, "MALFORMED", "读取 ZIP 本地文件名失败"))?;
        if nameBuf != entry.rawNameBytes {
            return Err(DocError::new(
                400,
                "MALFORMED",
                "ZIP 本地文件头与中央目录的部件名称不一致",
            ));
        }

        let hasDataDescriptor = (localFlags & 0x0008) != 0;
        if !hasDataDescriptor {
            if localCrc != entry.info.crc32 {
                return Err(DocError::new(
                    400,
                    "MALFORMED",
                    "ZIP 本地文件头与中央目录的 CRC32 不一致",
                ));
            }
            if localComp != u32::MAX && u64::from(localComp) != entry.info.compressedSize {
                return Err(DocError::new(
                    400,
                    "MALFORMED",
                    "ZIP 本地文件头与中央目录的压缩长度不一致",
                ));
            }
            if localUncomp != u32::MAX && u64::from(localUncomp) != entry.info.uncompressedSize {
                return Err(DocError::new(
                    400,
                    "MALFORMED",
                    "ZIP 本地文件头与中央目录的原始长度不一致",
                ));
            }
        }
    }
    Ok(())
}

/// 1 MiB 分块并行 Deflate（pigz 思路）：非末块 `FlushCompress::Sync` 对齐字节边界，末块 `FlushCompress::Finish`，
/// 并行计算各块 CRC32 后顺序 `combine`，返回 `(原始 Deflate 字节流, CRC32)`。
pub fn parallelDeflateBytes(data: &[u8]) -> Result<(Vec<u8>, u32), DocError> {
    if data.is_empty() {
        let mut comp = Compress::new(Compression::default(), false);
        let mut out = Vec::with_capacity(16);
        let _ = comp.compress_vec(&[], &mut out, FlushCompress::Finish);
        return Ok((out, 0));
    }
    let chunks: Vec<&[u8]> = data.chunks(parallelDeflateChunkBytes).collect();
    let lastIndex = chunks.len().saturating_sub(1);

    let compressedParts: Result<Vec<(Vec<u8>, crc32fast::Hasher)>, DocError> = chunks
        .into_par_iter()
        .enumerate()
        .map(|(idx, chunk)| {
            let mut hasher = crc32fast::Hasher::new();
            hasher.update(chunk);

            let isLast = idx == lastIndex;
            let flush = if isLast {
                FlushCompress::Finish
            } else {
                FlushCompress::Sync
            };
            let mut comp = Compress::new(Compression::default(), false);
            let mut out = Vec::with_capacity(chunk.len() / 2 + 64);
            let mut consumed = 0usize;

            loop {
                out.reserve(32 * 1024);
                let beforeIn = comp.total_in();
                let beforeOut = comp.total_out();
                let status = comp
                    .compress_vec(&chunk[consumed..], &mut out, flush)
                    .map_err(|_| DocError::bad("并行压缩文档部件失败"))?;
                consumed += (comp.total_in() - beforeIn) as usize;
                let produced = comp.total_out() - beforeOut;

                if isLast {
                    if status == Status::StreamEnd {
                        break;
                    }
                    if consumed == chunk.len() && produced == 0 {
                        // 防止极端情况下死循环
                        return Err(DocError::bad("并行压缩未正常结束"));
                    }
                } else if consumed == chunk.len() && produced == 0 {
                    break;
                }
            }
            Ok((out, hasher))
        })
        .collect();

    let parts = compressedParts?;
    let totalLen: usize = parts.iter().map(|(b, _)| b.len()).sum();
    let mut merged = Vec::with_capacity(totalLen);
    let mut totalHasher = crc32fast::Hasher::new();
    for (part, hasher) in parts {
        merged.extend_from_slice(&part);
        totalHasher.combine(&hasher);
    }
    Ok((merged, totalHasher.finalize()))
}

/// 将单条目（`method = 0` Stored 或 `8` Deflate）包装成最小 1 条目内存 ZIP，供外层 `ZipWriter::raw_copy_file` 直接写入（零二次解压/重压且无需回溯本地头）。
fn buildSingleRawZip(
    name: &str,
    method: u16,
    compressed: &[u8],
    uncompressedLen: usize,
    crc32: u32,
) -> Result<Vec<u8>, DocError> {
    let nameBytes = name.as_bytes();
    let nameLen = u16::try_from(nameBytes.len())
        .map_err(|_| DocError::bad("文档部件名称过长"))?;
    let compLen = u32::try_from(compressed.len())
        .map_err(|_| DocError::tooLarge("压缩后部件超出单条目上限"))?;
    let uncompLen = u32::try_from(uncompressedLen)
        .map_err(|_| DocError::tooLarge("原始部件超出单条目上限"))?;
    // UTF-8 名称标志位 (bit 11 = 0x0800)
    let flags: u16 = 0x0800;

    let totalCap = 30 + nameBytes.len() + compressed.len() + 46 + nameBytes.len() + 22;
    let mut buf = Vec::with_capacity(totalCap);

    // Local File Header
    buf.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    buf.extend_from_slice(&20u16.to_le_bytes()); // version needed: 2.0
    buf.extend_from_slice(&flags.to_le_bytes());
    buf.extend_from_slice(&method.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // mod time
    buf.extend_from_slice(&0u16.to_le_bytes()); // mod date
    buf.extend_from_slice(&crc32.to_le_bytes());
    buf.extend_from_slice(&compLen.to_le_bytes());
    buf.extend_from_slice(&uncompLen.to_le_bytes());
    buf.extend_from_slice(&nameLen.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
    buf.extend_from_slice(nameBytes);
    buf.extend_from_slice(compressed);

    // Central Directory Header
    let cdStart = u32::try_from(buf.len())
        .map_err(|_| DocError::tooLarge("单条目暂存超出范围"))?;
    buf.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    buf.extend_from_slice(&20u16.to_le_bytes()); // version made by
    buf.extend_from_slice(&20u16.to_le_bytes()); // version needed
    buf.extend_from_slice(&flags.to_le_bytes());
    buf.extend_from_slice(&method.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // mod time
    buf.extend_from_slice(&0u16.to_le_bytes()); // mod date
    buf.extend_from_slice(&crc32.to_le_bytes());
    buf.extend_from_slice(&compLen.to_le_bytes());
    buf.extend_from_slice(&uncompLen.to_le_bytes());
    buf.extend_from_slice(&nameLen.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
    buf.extend_from_slice(&0u16.to_le_bytes()); // comment len
    buf.extend_from_slice(&0u16.to_le_bytes()); // disk number start
    buf.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
    buf.extend_from_slice(&0u32.to_le_bytes()); // external attrs
    buf.extend_from_slice(&0u32.to_le_bytes()); // local header offset
    buf.extend_from_slice(nameBytes);

    let cdSize = u32::try_from(buf.len() - cdStart as usize)
        .map_err(|_| DocError::tooLarge("中央目录超出范围"))?;

    // End of Central Directory
    buf.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // disk num
    buf.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    buf.extend_from_slice(&1u16.to_le_bytes()); // entries on disk
    buf.extend_from_slice(&1u16.to_le_bytes()); // total entries
    buf.extend_from_slice(&cdSize.to_le_bytes());
    buf.extend_from_slice(&cdStart.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // comment len

    Ok(buf)
}

fn singleThreadDeflateBytes(data: &[u8]) -> Result<(Vec<u8>, u32), DocError> {
    let crc32 = crc32fast::hash(data);
    let mut comp = Compress::new(Compression::default(), false);
    let mut out = Vec::with_capacity(data.len() / 2 + 64);
    let mut consumed = 0usize;
    loop {
        out.reserve(32 * 1024);
        let beforeIn = comp.total_in();
        let beforeOut = comp.total_out();
        let status = comp
            .compress_vec(&data[consumed..], &mut out, FlushCompress::Finish)
            .map_err(|_| DocError::bad("压缩文档部件失败"))?;
        consumed += (comp.total_in() - beforeIn) as usize;
        let produced = comp.total_out() - beforeOut;
        if status == Status::StreamEnd {
            break;
        }
        if consumed == data.len() && produced == 0 {
            return Err(DocError::bad("压缩文档部件未正常结束"));
        }
    }
    Ok((out, crc32))
}

fn writeRawSingleEntry<W: Write + Seek>(
    writer: &mut ZipWriter<W>,
    name: &str,
    method: u16,
    payload: &[u8],
    uncompressedLen: usize,
    crc32: u32,
) -> Result<(), DocError> {
    let singleZip = buildSingleRawZip(name, method, payload, uncompressedLen, crc32)?;
    let mut tempArchive = ZipArchive::new(Cursor::new(singleZip))
        .map_err(|_| DocError::bad("封装文档条目失败"))?;
    let raw = tempArchive
        .by_index_raw(0)
        .map_err(|_| DocError::bad("读取文档条目失败"))?;
    writer
        .raw_copy_file(raw)
        .map_err(|_| DocError::bad(format!("写出文档部件失败：{name}")))
}

fn writeEntryRawCopy<W: Write + Seek>(
    writer: &mut ZipWriter<W>,
    name: &str,
    bytes: &[u8],
) -> Result<(), DocError> {
    if bytes.len() as u64 > maxZipEntryUncompressedBytes {
        return Err(DocError::tooLarge(format!("写入部件超出 64 MiB 上限：{name}")));
    }
    if isPrecompressedEntry(name) {
        let crc32 = crc32fast::hash(bytes);
        return writeRawSingleEntry(writer, name, 0, bytes, bytes.len(), crc32);
    }
    let (compressed, crc32) = if bytes.len() > parallelDeflateThresholdBytes {
        parallelDeflateBytes(bytes)?
    } else {
        singleThreadDeflateBytes(bytes)?
    };
    writeRawSingleEntry(writer, name, 8, &compressed, bytes.len(), crc32)
}

fn writeEntryOptimized<W: Write + Seek>(
    writer: &mut ZipWriter<W>,
    name: &str,
    bytes: &[u8],
) -> Result<(), DocError> {
    if bytes.len() as u64 > maxZipEntryUncompressedBytes {
        return Err(DocError::tooLarge(format!("写入部件超出 64 MiB 上限：{name}")));
    }
    if isPrecompressedEntry(name) {
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer
            .start_file(name, opts)
            .map_err(|_| DocError::bad(format!("写入媒体部件失败：{name}")))?;
        writer
            .write_all(bytes)
            .map_err(|_| DocError::bad(format!("写入媒体部件失败：{name}")))?;
        return Ok(());
    }
    if bytes.len() > parallelDeflateThresholdBytes {
        let (compressed, crc32) = parallelDeflateBytes(bytes)?;
        return writeRawSingleEntry(writer, name, 8, &compressed, bytes.len(), crc32);
    }
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    writer
        .start_file(name, opts)
        .map_err(|_| DocError::bad(format!("写入文档部件失败：{name}")))?;
    writer
        .write_all(bytes)
        .map_err(|_| DocError::bad(format!("写入文档部件失败：{name}")))?;
    Ok(())
}

/// 便捷接口：流式将已修补的容器写回临时文件，再按 `io::copy` 供 `writeStreamingAtomic` 使用。
pub fn copyStream(reader: &mut dyn Read, writer: &mut dyn Write) -> io::Result<u64> {
    io::copy(reader, writer)
}
