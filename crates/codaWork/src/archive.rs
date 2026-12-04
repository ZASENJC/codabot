use crate::{
    error::{WorkError, WorkResult},
    localStore::nowEpochMs,
    types::{AttachmentRecord, DocumentRecord, WorkspaceExportSnapshot},
};
use coda_core::storage::{LockKind, PathKey, ScopedFiles, WriteMode, WriteQueue};
use crc32fast::Hasher as Crc32Hasher;
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Write},
    path::Path,
};
use uuid::Uuid;

pub const maxArchiveBytes: usize = 64 * 1024 * 1024;
pub const maxArchiveEntries: usize = 2000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveManifest {
    schemaVersion: u32,
    workspaceId: String,
    name: String,
    exportedAt: i64,
    docCount: usize,
    todoCount: usize,
    surveyCount: usize,
    attachmentCount: usize,
}

pub fn validateArchiveEntryPath(raw: &str) -> WorkResult<String> {
    if raw.is_empty()
        || raw.starts_with('/')
        || raw.contains('\\')
        || raw.contains('\0')
        || raw.contains(':')
    {
        return Err(WorkError::forbidden(format!("归档包路径不合法：{raw}")));
    }
    let mut cleaned = Vec::new();
    for seg in raw.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(WorkError::forbidden(format!("归档包禁止包含 .. 越界路径：{raw}")));
        }
        cleaned.push(seg);
    }
    if cleaned.is_empty() {
        return Err(WorkError::forbidden("归档包条目路径不能为空"));
    }
    Ok(cleaned.join("/"))
}

fn formatDocMarkdown(doc: &DocumentRecord) -> String {
    let frontmatter = json!({
        "id": doc.id,
        "spaceId": doc.spaceId,
        "parentId": doc.parentId,
        "docType": doc.docType,
        "title": doc.title,
        "revision": doc.revision,
        "updatedBy": doc.updatedBy,
        "createdAt": doc.createdAt,
        "updatedAt": doc.updatedAt,
        "meta": doc.meta,
    });
    let jsonLine = serde_json::to_string_pretty(&frontmatter).unwrap_or_else(|_| "{}".to_owned());
    format!("---\n{jsonLine}\n---\n\n{}", doc.contentMd)
}

/// 将协作空间完整快照与附件字节打包为标准 `.codaWorkspace.zip`（含 `manifest.json`、`docs/<id>.md`、`data.json` 与 `assets/*`）。
pub fn exportWorkspaceZip(
    snapshot: &WorkspaceExportSnapshot,
    mut loadAsset: impl FnMut(&AttachmentRecord) -> WorkResult<Vec<u8>>,
) -> WorkResult<Vec<u8>> {
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let manifest = ArchiveManifest {
        schemaVersion: snapshot.schemaVersion,
        workspaceId: snapshot.workspaceId.clone(),
        name: snapshot.name.clone(),
        exportedAt: nowEpochMs(),
        docCount: snapshot.documents.len(),
        todoCount: snapshot.todos.len(),
        surveyCount: snapshot.surveys.len(),
        attachmentCount: snapshot.attachments.len(),
    };
    entries.push((
        "manifest.json".to_owned(),
        serde_json::to_vec_pretty(&manifest)?,
    ));
    entries.push((
        "data.json".to_owned(),
        serde_json::to_vec_pretty(snapshot)?,
    ));

    for doc in &snapshot.documents {
        if doc.deletedAt.is_some() {
            continue;
        }
        let path = validateArchiveEntryPath(&format!("docs/{}.md", doc.id))?;
        entries.push((path, formatDocMarkdown(doc).into_bytes()));
    }

    let mut seenAssets = HashSet::new();
    for att in &snapshot.attachments {
        let safeKey = validateArchiveEntryPath(&att.storageKey)?;
        if !safeKey.starts_with("assets/") {
            return Err(WorkError::bad(format!("附件存储键必须位于 assets/ 内：{safeKey}")));
        }
        if !seenAssets.insert(safeKey.clone()) {
            continue;
        }
        let bytes = loadAsset(att)?;
        entries.push((safeKey, bytes));
    }

    if entries.len() > maxArchiveEntries {
        return Err(WorkError::tooLarge("归档包条目数超过 2000 上限"));
    }

    buildZipBytes(&entries)
}

/// 校验并解包 `.codaWorkspace.zip`（单包 ≤ 64 MiB、条目 ≤ 2000、严格防 Zip Slip 与 Zip Bomb）。
pub fn importWorkspaceZip(
    zipBytes: &[u8],
) -> WorkResult<(WorkspaceExportSnapshot, HashMap<String, Vec<u8>>)> {
    if zipBytes.len() > maxArchiveBytes {
        return Err(WorkError::tooLarge("归档包体积超过 64 MiB 上限"));
    }
    let entries = parseZipBytes(zipBytes)?;
    let dataBytes = entries
        .get("data.json")
        .ok_or_else(|| WorkError::bad("归档包缺少 data.json"))?;
    let snapshot: WorkspaceExportSnapshot = serde_json::from_slice(dataBytes)?;

    let mut assets = HashMap::new();
    for (name, payload) in entries {
        if name.starts_with("assets/") {
            assets.insert(name, payload);
        }
    }
    Ok((snapshot, assets))
}

pub fn writeZipAtomic(targetPath: &Path, bytes: &[u8]) -> WorkResult<()> {
    if !targetPath.is_absolute() {
        return Err(WorkError::bad("导出路径必须是绝对路径"));
    }
    if bytes.len() > maxArchiveBytes {
        return Err(WorkError::tooLarge("归档包体积超过 64 MiB 上限"));
    }
    let parent = targetPath
        .parent()
        .ok_or_else(|| WorkError::bad("导出路径缺少父目录"))?;
    let fileName = targetPath
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| WorkError::bad("导出文件名无效"))?;
    fs::create_dir_all(parent)?;
    let canonParent = coda_core::path::canonicalizePath(parent)?;
    let key = PathKey::resolve(&canonParent.join(fileName))?;
    let scopeId = format!("work-zip-{}", Uuid::new_v4().simple());
    let _guard = WriteQueue::global().acquireLocal(
        &[key],
        LockKind::Write,
        false,
        Some(&scopeId),
        None,
    )?;
    let scoped = ScopedFiles::openUnleasedScoped(&canonParent, &scopeId)?;
    scoped.write(fileName, bytes, WriteMode::Atomic, None)?;
    Ok(())
}

pub fn readZipBounded(sourcePath: &Path) -> WorkResult<Vec<u8>> {
    if !sourcePath.is_absolute() {
        return Err(WorkError::bad("导入路径必须是绝对路径"));
    }
    let parent = sourcePath
        .parent()
        .ok_or_else(|| WorkError::bad("导入路径缺少父目录"))?;
    let fileName = sourcePath
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| WorkError::bad("导入文件名无效"))?;
    let canonParent = coda_core::path::canonicalizePath(parent)?;
    let scoped = ScopedFiles::openUnleased(&canonParent)?;
    Ok(scoped.read(fileName, maxArchiveBytes)?)
}

fn crc32(data: &[u8]) -> u32 {
    let mut hasher = Crc32Hasher::new();
    hasher.update(data);
    hasher.finalize()
}

struct CentralRecord {
    name: Vec<u8>,
    method: u16,
    crc: u32,
    compSize: u32,
    uncompSize: u32,
    localOffset: u32,
}

fn buildZipBytes(entries: &[(String, Vec<u8>)]) -> WorkResult<Vec<u8>> {
    let mut out = Vec::with_capacity(4096);
    let mut central = Vec::with_capacity(entries.len());
    let mut totalUncomp: usize = 0;

    for (name, data) in entries {
        totalUncomp = totalUncomp.saturating_add(data.len());
        if totalUncomp > maxArchiveBytes * 2 {
            return Err(WorkError::tooLarge("归档包内容总大小超过安全上限"));
        }
        let nameBytes = name.as_bytes();
        let nameLen = u16::try_from(nameBytes.len())
            .map_err(|_| WorkError::bad("归档条目文件名过长"))?;
        let uncompSize = u32::try_from(data.len())
            .map_err(|_| WorkError::tooLarge("归档条目超过 ZIP 单文件上限"))?;
        let crc = crc32(data);

        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(data)?;
        let deflated = encoder.finish()?;
        let (method, payload): (u16, &[u8]) = if deflated.len() < data.len() {
            (8, &deflated)
        } else {
            (0, data)
        };
        let compSize = u32::try_from(payload.len())
            .map_err(|_| WorkError::tooLarge("归档条目超过 ZIP 单文件上限"))?;
        let localOffset = u32::try_from(out.len())
            .map_err(|_| WorkError::tooLarge("归档包体积超过 ZIP32 上限"))?;

        // Local file header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&compSize.to_le_bytes());
        out.extend_from_slice(&uncompSize.to_le_bytes());
        out.extend_from_slice(&nameLen.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(nameBytes);
        out.extend_from_slice(payload);

        if out.len() > maxArchiveBytes {
            return Err(WorkError::tooLarge("生成归档包超过 64 MiB 安全上限"));
        }

        central.push(CentralRecord {
            name: nameBytes.to_vec(),
            method,
            crc,
            compSize,
            uncompSize,
            localOffset,
        });
    }

    let cdOffset = u32::try_from(out.len())
        .map_err(|_| WorkError::tooLarge("归档包体积超过 ZIP32 上限"))?;
    let cdStart = out.len();
    for rec in &central {
        let nameLen = rec.name.len() as u16;
        out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        out.extend_from_slice(&((3u16 << 8) | 20u16).to_le_bytes()); // Unix + v2.0
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes());
        out.extend_from_slice(&rec.method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&rec.crc.to_le_bytes());
        out.extend_from_slice(&rec.compSize.to_le_bytes());
        out.extend_from_slice(&rec.uncompSize.to_le_bytes());
        out.extend_from_slice(&nameLen.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra
        out.extend_from_slice(&0u16.to_le_bytes()); // comment
        out.extend_from_slice(&0u16.to_le_bytes()); // disk
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        out.extend_from_slice(&((0o100644u32) << 16).to_le_bytes()); // regular file mode
        out.extend_from_slice(&rec.localOffset.to_le_bytes());
        out.extend_from_slice(&rec.name);
    }
    let cdSize = u32::try_from(out.len() - cdStart)
        .map_err(|_| WorkError::tooLarge("中央目录体积超限"))?;
    let count = u16::try_from(central.len())
        .map_err(|_| WorkError::tooLarge("归档条目数超限"))?;

    // End of central directory
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cdSize.to_le_bytes());
    out.extend_from_slice(&cdOffset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    if out.len() > maxArchiveBytes {
        return Err(WorkError::tooLarge("生成归档包超过 64 MiB 安全上限"));
    }
    Ok(out)
}

fn readU16(buf: &[u8], pos: usize) -> WorkResult<u16> {
    let slice = buf
        .get(pos..pos + 2)
        .ok_or_else(|| WorkError::bad("ZIP 数据截断"))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn readU32(buf: &[u8], pos: usize) -> WorkResult<u32> {
    let slice = buf
        .get(pos..pos + 4)
        .ok_or_else(|| WorkError::bad("ZIP 数据截断"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn parseZipBytes(bytes: &[u8]) -> WorkResult<HashMap<String, Vec<u8>>> {
    if bytes.len() < 22 {
        return Err(WorkError::bad("无效的 ZIP 归档文件"));
    }
    let minSearch = bytes.len().saturating_sub(22 + 65_535);
    let mut eocdPos = None;
    for pos in (minSearch..=bytes.len() - 22).rev() {
        if bytes[pos..pos + 4] == [0x50, 0x4b, 0x05, 0x06] {
            let commentLen = readU16(bytes, pos + 20)? as usize;
            if pos + 22 + commentLen == bytes.len() {
                eocdPos = Some(pos);
                break;
            }
        }
    }
    let eocd = eocdPos.ok_or_else(|| WorkError::bad("找不到 ZIP 中央目录结束标记"))?;
    let totalEntries = readU16(bytes, eocd + 10)? as usize;
    if totalEntries > maxArchiveEntries {
        return Err(WorkError::tooLarge("归档包条目数超过 2000 上限"));
    }
    let cdSize = readU32(bytes, eocd + 12)? as usize;
    let cdOffset = readU32(bytes, eocd + 16)? as usize;
    let cdEnd = cdOffset
        .checked_add(cdSize)
        .filter(|&end| end <= eocd)
        .ok_or_else(|| WorkError::bad("ZIP 中央目录偏移非法"))?;

    let mut out = HashMap::new();
    let mut pos = cdOffset;
    let mut totalUncompressed: usize = 0;

    for _ in 0..totalEntries {
        if pos + 46 > cdEnd || bytes[pos..pos + 4] != [0x50, 0x4b, 0x01, 0x02] {
            return Err(WorkError::bad("ZIP 中央目录条目头损坏"));
        }
        let versionMadeBy = readU16(bytes, pos + 4)?;
        let flags = readU16(bytes, pos + 8)?;
        if flags & 0x0001 != 0 {
            return Err(WorkError::bad("不支持加密 ZIP 归档包"));
        }
        let method = readU16(bytes, pos + 10)?;
        let expectedCrc = readU32(bytes, pos + 16)?;
        let compSize = readU32(bytes, pos + 20)? as usize;
        let uncompSize = readU32(bytes, pos + 24)? as usize;
        let nameLen = readU16(bytes, pos + 28)? as usize;
        let extraLen = readU16(bytes, pos + 30)? as usize;
        let commentLen = readU16(bytes, pos + 32)? as usize;
        let extAttr = readU32(bytes, pos + 38)?;
        let localOffset = readU32(bytes, pos + 42)? as usize;

        let nameStart = pos + 46;
        let nameEnd = nameStart + nameLen;
        let nextPos = nameEnd + extraLen + commentLen;
        if nextPos > cdEnd {
            return Err(WorkError::bad("ZIP 中央目录条目长度越界"));
        }
        let rawName = std::str::from_utf8(&bytes[nameStart..nameEnd])
            .map_err(|_| WorkError::bad("ZIP 条目文件名不是有效 UTF-8"))?;
        pos = nextPos;

        let creatorOs = versionMadeBy >> 8;
        if creatorOs == 3 && ((extAttr >> 16) & 0o170000) == 0o120000 {
            return Err(WorkError::forbidden("归档包禁止包含符号链接条目"));
        }
        if rawName.ends_with('/') {
            let _ = validateArchiveEntryPath(rawName)?;
            continue;
        }
        let safePath = validateArchiveEntryPath(rawName)?;

        totalUncompressed = totalUncompressed.saturating_add(uncompSize);
        if totalUncompressed > maxArchiveBytes * 2 {
            return Err(WorkError::tooLarge("归档包解压总大小超过安全上限"));
        }

        if localOffset + 30 > cdOffset || bytes[localOffset..localOffset + 4] != [0x50, 0x4b, 0x03, 0x04] {
            return Err(WorkError::bad("ZIP 本地文件头损坏"));
        }
        let lNameLen = readU16(bytes, localOffset + 26)? as usize;
        let lExtraLen = readU16(bytes, localOffset + 28)? as usize;
        let dataStart = localOffset + 30 + lNameLen + lExtraLen;
        let dataEnd = dataStart
            .checked_add(compSize)
            .filter(|&end| end <= cdOffset)
            .ok_or_else(|| WorkError::bad("ZIP 条目数据范围越界"))?;
        let compressed = &bytes[dataStart..dataEnd];

        let decompressed = match method {
            0 => {
                if compressed.len() != uncompSize {
                    return Err(WorkError::bad("ZIP STORE 条目长度不匹配"));
                }
                compressed.to_vec()
            }
            8 => {
                let mut decoder = DeflateDecoder::new(compressed);
                let mut buf = Vec::with_capacity(uncompSize.min(1024 * 1024));
                let mut chunk = [0u8; 16384];
                loop {
                    let n = decoder.read(&mut chunk).map_err(|e| {
                        WorkError::bad(format!("ZIP DEFLATE 解压失败（{safePath}）：{e}"))
                    })?;
                    if n == 0 {
                        break;
                    }
                    if buf.len().saturating_add(n) > uncompSize.max(maxArchiveBytes)
                        || buf.len().saturating_add(n) > maxArchiveBytes
                    {
                        return Err(WorkError::tooLarge("ZIP 解压条目超出声明或安全上限"));
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                if buf.len() != uncompSize {
                    return Err(WorkError::bad(format!("ZIP 条目解压长度不匹配：{safePath}")));
                }
                buf
            }
            other => {
                return Err(WorkError::bad(format!("不支持的 ZIP 压缩方法：{other}")));
            }
        };

        if crc32(&decompressed) != expectedCrc {
            return Err(WorkError::bad(format!("ZIP 条目 CRC32 校验失败：{safePath}")));
        }
        out.insert(safePath, decompressed);
    }

    Ok(out)
}
