//! 文档安全写回（租约校验、原件备份、锁内 SHA-256 CAS、流式原子替换）。

use crate::{
    error::DocError,
    session::backup::{BackupOutcome, ensureOriginalBackupFromFile},
};
use coda_core::{
    lease::Leases,
    storage::{ScopedFiles, StorageError, WriteMode},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
};

/// 保存模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DocSaveMode {
    InPlace,
    SaveAs,
}

/// 写回结果。
#[derive(Debug, Clone)]
pub struct SafeWriteOutcome {
    pub revision: String,
    pub sizeBytes: u64,
    pub backup: Option<BackupOutcome>,
}

/// 将已在会话私有暂存目录写完的 `stagedFilePath` 安全落盘到目标工作区：
/// 1. `Leases::assertWrite` 校验工程写租约；
/// 2. `InPlace` 时先执行首次原件备份（锁外独立备份目录，绝不嵌套写锁）；
/// 3. 经 `ScopedFiles::writeStreamingAtomic` 在 `WriteQueue(LockKind::Write)` 内做 SHA-256 CAS、
///    边写边算新哈希、`sync_all` 并原子替换。
pub struct SafeWriteParams<'a> {
    pub workspaceRoot: &'a Path,
    pub targetRelPath: &'a str,
    pub canonicalSourcePath: &'a Path,
    pub leaseClient: Option<&'a str>,
    pub mode: DocSaveMode,
    pub overwriteSaveAs: bool,
    pub expectedBaseSha256: &'a str,
    pub snapshotFilePath: &'a Path,
    pub stagedFilePath: &'a Path,
    pub dataDir: &'a Path,
}

pub fn saveStagedFileToWorkspace(params: SafeWriteParams<'_>) -> Result<SafeWriteOutcome, DocError> {
    // 1. 校验工程写租约
    Leases::assertWrite(params.workspaceRoot, params.leaseClient).map_err(mapLeaseError)?;

    // 2. 首次原位覆写前先写原件备份（在目标文件 WriteQueue 临界区外完成）
    let backup = if matches!(params.mode, DocSaveMode::InPlace) {
        Some(ensureOriginalBackupFromFile(
            params.workspaceRoot,
            params.targetRelPath,
            params.canonicalSourcePath,
            params.dataDir,
            params.snapshotFilePath,
        )?)
    } else {
        None
    };

    // 3. 打开受控 ScopedFiles（有租约 clientId 时绑定租约，无则校验过 assertWrite 后开未租约句柄）
    let scope = openWriteScope(params.workspaceRoot, params.leaseClient)?;

    let expectedBytes = match params.mode {
        DocSaveMode::InPlace => Some(parseSha256Hex(params.expectedBaseSha256)?),
        DocSaveMode::SaveAs => None,
    };
    let writeMode = match params.mode {
        DocSaveMode::InPlace => WriteMode::Atomic,
        DocSaveMode::SaveAs => {
            if params.overwriteSaveAs {
                WriteMode::Atomic
            } else {
                WriteMode::Exclusive
            }
        }
    };

    // 4. 在 WriteQueue(LockKind::Write) 内执行 CAS + 流式同目录临时文件 + fsync + 原子替换
    let stagedPath = params.stagedFilePath;
    let mut writtenBytes = 0u64;
    let newDigest = scope
        .writeStreamingAtomic(
            params.targetRelPath,
            writeMode,
            expectedBytes.as_ref(),
            |writer| {
                let mut src = File::open(stagedPath)?;
                writtenBytes = io::copy(&mut src, writer)?;
                Ok(())
            },
        )
        .map_err(mapWriteError)?;

    Ok(SafeWriteOutcome {
        revision: format!("sha256:{}", encodeSha256Hex(&newDigest)),
        sizeBytes: writtenBytes,
        backup,
    })
}

/// PDF 增量保存落盘参数（`WriteMode::Append` 语义，只追加尾段新对象与 xref，不改原文件前段字节）。
pub struct SafeAppendParams<'a> {
    pub workspaceRoot: &'a Path,
    pub targetRelPath: &'a str,
    pub canonicalSourcePath: &'a Path,
    pub leaseClient: Option<&'a str>,
    pub expectedBaseSha256: &'a str,
    pub snapshotFilePath: &'a Path,
    pub tailBytes: &'a [u8],
    pub dataDir: &'a Path,
}

/// 在工程写租约与 `WriteQueue(LockKind::Write)` 保护下执行首次原件备份、SHA-256 CAS 校验与增量尾段追加。
pub fn appendTailToWorkspaceFile(params: SafeAppendParams<'_>) -> Result<SafeWriteOutcome, DocError> {
    Leases::assertWrite(params.workspaceRoot, params.leaseClient).map_err(mapLeaseError)?;

    let backup = Some(ensureOriginalBackupFromFile(
        params.workspaceRoot,
        params.targetRelPath,
        params.canonicalSourcePath,
        params.dataDir,
        params.snapshotFilePath,
    )?);

    let scope = openWriteScope(params.workspaceRoot, params.leaseClient)?;
    let expectedBytes = parseSha256Hex(params.expectedBaseSha256)?;
    let (newDigest, totalSize) = scope
        .appendWithCas(params.targetRelPath, &expectedBytes, params.tailBytes)
        .map_err(mapWriteError)?;

    Ok(SafeWriteOutcome {
        revision: format!("sha256:{}", encodeSha256Hex(&newDigest)),
        sizeBytes: totalSize,
        backup,
    })
}

/// 读取工作区目标文件到指定本地快照文件（在 `WriteQueue(LockKind::Read)` 下流式完成并同步算出 SHA-256）。
pub fn copyWorkspaceFileToSnapshot(
    workspaceRoot: &Path,
    relPath: &str,
    snapshotPath: &Path,
) -> Result<(String, u64), DocError> {
    let scope = ScopedFiles::openUnleased(workspaceRoot).map_err(mapReadError)?;
    let mut dst =
        createPrivateFile(snapshotPath).map_err(|_| DocError::bad("创建文档会话快照失败"))?;
    let (shaHex, totalBytes) = scope
        .readStreaming(relPath, |reader| {
            let mut hasher = Sha256::new();
            let mut buf = [0u8; 64 * 1024];
            let mut total = 0u64;
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                dst.write_all(&buf[..n])?;
                total += n as u64;
            }
            let digest: [u8; 32] = hasher.finalize().into();
            Ok((encodeSha256Hex(&digest), total))
        })
        .map_err(mapReadError)?;
    dst.sync_all()
        .map_err(|_| DocError::bad("同步文档会话快照失败"))?;
    Ok((shaHex, totalBytes))
}

/// 在 `WriteQueue(LockKind::Read)` 内计算工作区文件当前的 SHA-256 与元数据。
pub fn readWorkspaceFileState(
    workspaceRoot: &Path,
    relPath: &str,
) -> Result<(String, u64, u64), DocError> {
    let scope = ScopedFiles::openUnleased(workspaceRoot).map_err(mapReadError)?;
    let meta = scope.stat(relPath).map_err(mapReadError)?;
    let digest = scope.sha256(relPath).map_err(mapReadError)?;
    Ok((encodeSha256Hex(&digest), meta.size, meta.modifiedMs))
}

pub fn statWorkspaceFile(workspaceRoot: &Path, relPath: &str) -> Result<(u64, u64), DocError> {
    let scope = ScopedFiles::openUnleased(workspaceRoot).map_err(mapReadError)?;
    let meta = scope.stat(relPath).map_err(mapReadError)?;
    Ok((meta.size, meta.modifiedMs))
}

fn openWriteScope(workspaceRoot: &Path, leaseClient: Option<&str>) -> Result<ScopedFiles, DocError> {
    if let Some(client) = leaseClient.filter(|s| !s.is_empty()) {
        Leases::open(workspaceRoot, client)
            .and_then(|l| l.scope(""))
            .map_err(mapLeaseError)
    } else {
        ScopedFiles::openUnleased(workspaceRoot).map_err(mapWriteError)
    }
}

fn mapLeaseError(err: StorageError) -> DocError {
    match err {
        StorageError::Lost | StorageError::Held => DocError::conflict(
            "leaseLost",
            "项目已被其他客户端接管，本次写入已拒绝，请重新打开项目",
        ),
        StorageError::Busy => DocError::conflict("EBUSY", "工作区写锁正忙，请稍后重试"),
        StorageError::Forbidden => DocError::forbidden("无权写入目标工作区路径"),
        StorageError::NotFound => DocError::notFound("目标工作区或文件不存在"),
        _ => DocError::unavailable(),
    }
}

fn mapWriteError(err: StorageError) -> DocError {
    match err {
        StorageError::Stale => DocError::conflict(
            "ESTALE",
            "文件已在外部修改，已拒绝覆盖；请重新载入或另存为副本",
        ),
        StorageError::Lost | StorageError::Held => DocError::conflict(
            "leaseLost",
            "项目已被其他客户端接管，本次写入已拒绝，请重新打开项目",
        ),
        StorageError::Busy => DocError::conflict("EBUSY", "文件正在被其他写入占用，请稍后重试"),
        ref e if e.code() == "EEXIST" => DocError::conflict("EEXIST", "目标另存路径已存在文件"),
        StorageError::Forbidden => DocError::forbidden("路径越界或包含不允许的符号链接"),
        ref e if e.code() == "ENOENT" => DocError::notFound("目标路径不存在"),
        StorageError::TooLarge => DocError::tooLarge("写出文档体积超出上限"),
        _ => DocError::bad("保存文档失败"),
    }
}

fn mapReadError(err: StorageError) -> DocError {
    match err {
        ref e if e.code() == "ENOENT" => DocError::notFound("文档不存在或已被移除"),
        StorageError::Forbidden => DocError::forbidden("路径越界或包含不允许的符号链接"),
        StorageError::Busy => DocError::conflict("EBUSY", "文件正忙，请稍后重试"),
        StorageError::TooLarge => DocError::tooLarge("文档体积超出安全上限"),
        _ => DocError::bad("读取文档失败"),
    }
}

fn encodeSha256Hex(digest: &[u8; 32]) -> String {
    const hexChars: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in digest {
        out.push(hexChars[(b >> 4) as usize] as char);
        out.push(hexChars[(b & 0x0f) as usize] as char);
    }
    out
}

fn parseSha256Hex(hex: &str) -> Result<[u8; 32], DocError> {
    let clean = stripRevisionPrefix(hex);
    if clean.len() != 64 {
        return Err(DocError::bad("文档版本哈希格式无效"));
    }
    let bytes = clean.as_bytes();
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = hexNibble(bytes[i * 2])?;
        let lo = hexNibble(bytes[i * 2 + 1])?;
        out[i] = (hi << 4) | lo;
    }
    Ok(out)
}

fn hexNibble(b: u8) -> Result<u8, DocError> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(DocError::bad("文档版本哈希格式无效")),
    }
}

/// 去除 `sha256:` 前缀以便与 `ScopedFiles` 裸 hex 比对。
pub fn stripRevisionPrefix(revision: &str) -> &str {
    revision.strip_prefix("sha256:").unwrap_or(revision)
}

/// 解析目标工作区目录与规范化相对路径组合后的绝对路径（仅用于标识与备份键）。
pub fn joinNormalizedPath(workspaceRoot: &Path, relPath: &str) -> PathBuf {
    let mut out = workspaceRoot.to_path_buf();
    for seg in relPath.split('/').filter(|s| !s.is_empty() && *s != ".") {
        out.push(seg);
    }
    out
}

/// 创建权限收紧的私有目录（仅 Linux 显式设为 `0o700`，其他平台保持 `std::fs::create_dir_all` 原有行为）。
pub(crate) fn createPrivateDirAll(dir: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        if let Ok(meta) = std::fs::symlink_metadata(dir)
            && meta.is_dir()
            && !meta.file_type().is_symlink()
        {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// 以原子权限创建并截断私有文件（仅 Linux 显式设为 `0o600`，其他平台保持 `File::create` 原有行为）。
pub(crate) fn createPrivateFile(path: &Path) -> io::Result<File> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true).mode(0o600);
        let file = opts.open(path)?;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
        Ok(file)
    }
    #[cfg(not(target_os = "linux"))]
    {
        File::create(path)
    }
}

/// 将既有私有文件权限显式收紧为 `0o600`（仅 Linux 对非符号链接普通文件生效，其他平台空操作）。
pub(crate) fn tightenPrivateFilePermissions(path: &Path) {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::symlink_metadata(path)
            && meta.is_file()
            && !meta.file_type().is_symlink()
        {
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
    }
}

/// 将既有私有目录权限显式收紧为 `0o700`（仅 Linux 对非符号链接目录生效，其他平台空操作）。
pub(crate) fn tightenPrivateDirPermissions(dir: &Path) {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::symlink_metadata(dir)
            && meta.is_dir()
            && !meta.file_type().is_symlink()
        {
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = dir;
    }
}
