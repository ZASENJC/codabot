//! 首次原位覆写前的原件备份。
//!
//! 规则对齐 `docs/codaDocsCoreDesign.md` §3.5 与 `docs/developerWhitepaper.md` §2.4：
//! - 含普通文件 `.coda.json`（非软链）的工程目录 → 经工作区 `ScopedFiles`（全段 `FollowSymlinks::No`）写入 `.coda/docs/backups/`；
//! - 普通文件夹绝不创建 `.coda/` → `<dataDir>/docBackups/`；
//! - 命名 `<sha256(规范化路径) 前 16 位>-<安全文件名 ≤ 48 字符>.orig`（与 Science `backupRelPathFor` 同规则）；
//! - 先以 `stat` 快路径判断原件备份是否已存在（避免后续每次保存重复复制与 `fsync` 整份大文件），
//!   首次创建时仍以 `WriteMode::Exclusive` 写入，绝不覆盖、不自动淘汰；
//! - 备份目录内写入 `.gitignore`（内容 `*`），总量超 1 GiB 返回告警文案供前端提示。

use crate::{
    error::DocError,
    session::safeWrite::{
        createPrivateDirAll, tightenPrivateDirPermissions, tightenPrivateFilePermissions,
    },
};
use coda_core::storage::{FileKind, ScopedFiles, StorageError, WriteMode};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

/// 备份目录总占用提醒阈值（1 GiB）。
pub const backupWarnThresholdBytes: u64 = 1024 * 1024 * 1024;

const projectBackupRelDir: &str = ".coda/docs/backups";

#[derive(Debug, Clone)]
pub struct BackupOutcome {
    pub backupPath: PathBuf,
    pub created: bool,
    pub totalBytes: u64,
    pub warning: Option<String>,
}

/// 判断工作区根目录是否为带 `.coda.json` 的 Coda 工程（非软链普通文件）。
pub fn isProjectWorkspace(workspaceRoot: &Path) -> bool {
    std::fs::symlink_metadata(workspaceRoot.join(".coda.json"))
        .map(|m| m.is_file() && !m.file_type().is_symlink())
        .unwrap_or(false)
}

/// 生成与 Science `backupRelPathFor` 一致的原件备份文件名：
/// `<sha256(normalizedKey)[..16]>-<safeLeaf(<=48)>.orig`。
pub fn backupFileName(normalizedKey: &str, leafName: &str) -> String {
    let digest = Sha256::digest(normalizedKey.as_bytes());
    let hexPrefix = encodeHexPrefix8(&digest[..8]);
    let safeLeaf: String = leafName
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    let leaf = if safeLeaf.is_empty() {
        "doc"
    } else {
        safeLeaf.as_str()
    };
    format!("{hexPrefix}-{leaf}.orig")
}

/// 在首次原位覆写之前，将快照文件作为原件备份写入目标备份目录（`WriteMode::Exclusive`，已存在则保留原件）。
///
/// 调用方必须在进入目标文档自身的 `WriteQueue` 临界区之前调用本函数，避免嵌套持有两把队列锁。
pub fn ensureOriginalBackupFromFile(
    workspaceRoot: &Path,
    normalizedRelPath: &str,
    canonicalFilePath: &Path,
    dataDir: &Path,
    snapshotFilePath: &Path,
) -> Result<BackupOutcome, DocError> {
    let project = isProjectWorkspace(workspaceRoot);
    let hashKey = if project {
        normalizedRelPath.to_owned()
    } else {
        canonicalFilePath.to_string_lossy().replace('\\', "/")
    };
    let leafName = Path::new(normalizedRelPath)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("doc");
    let fileName = backupFileName(&hashKey, leafName);

    let (scope, listRelDir, gitignoreRel, backupRel, backupPath) = if project {
        // 工程目录严格通过工作区根 ScopedFiles 创建与写入 `.coda/docs/backups`，全段 FollowSymlinks::No 防软链逃逸
        let scope = ScopedFiles::openUnleased(workspaceRoot)
            .map_err(|_| DocError::bad("打开工程目录进行原件备份失败"))?;
        match scope.mkdir(projectBackupRelDir, true) {
            Ok(()) => {}
            Err(ref e) if e.code() == "EEXIST" => {}
            Err(StorageError::Forbidden) => {
                return Err(DocError::forbidden(
                    "工作区 .coda/docs/backups 路径存在符号链接或越界，已拒绝写入备份",
                ));
            }
            Err(_) => return Err(DocError::bad("创建文档原件备份目录失败")),
        }
        let projectBackupDir = workspaceRoot.join(".coda").join("docs").join("backups");
        tightenPrivateDirPermissions(&projectBackupDir);
        (
            scope,
            projectBackupRelDir.to_owned(),
            format!("{projectBackupRelDir}/.gitignore"),
            format!("{projectBackupRelDir}/{fileName}"),
            projectBackupDir.join(&fileName),
        )
    } else {
        let backupDir = dataDir.join("docBackups");
        createPrivateDirAll(&backupDir)
            .map_err(|_| DocError::bad("创建文档原件备份目录失败"))?;
        let scope = ScopedFiles::openUnleased(&backupDir)
            .map_err(|_| DocError::bad("打开文档原件备份目录失败"))?;
        (
            scope,
            String::new(),
            ".gitignore".to_owned(),
            fileName.clone(),
            backupDir.join(&fileName),
        )
    };

    // 在备份目录内写入 .gitignore（仅首次创建，已存在忽略）
    if scope.stat(&gitignoreRel).is_err() {
        let _ = scope.write(&gitignoreRel, b"*\n", WriteMode::Exclusive, None);
    }

    // 快路径：原件备份已存在则直接返回，避免后续每次保存重复复制与 fsync 整份大文档
    let created = match scope.stat(&backupRel) {
        Ok(meta) if meta.kind == FileKind::File => false,
        Ok(_) => {
            return Err(DocError::forbidden("原件备份目标路径不是普通文件"));
        }
        Err(StorageError::Forbidden) => {
            return Err(DocError::forbidden("原件备份目标路径包含不允许的符号链接"));
        }
        Err(_) => match scope.writeStreamingAtomic(
            &backupRel,
            WriteMode::Exclusive,
            None,
            |writer| {
                let mut src = File::open(snapshotFilePath)?;
                let _ = io::copy(&mut src, writer)?;
                Ok(())
            },
        ) {
            Ok(_) => {
                tightenPrivateFilePermissions(&backupPath);
                true
            }
            Err(ref err) if err.code() == "EEXIST" => false,
            Err(StorageError::Forbidden) => {
                return Err(DocError::forbidden("原件备份路径存在符号链接或越界"));
            }
            Err(StorageError::Busy) => {
                return Err(DocError::conflict("EBUSY", "原件备份文件正忙，请稍后重试"));
            }
            Err(_) => {
                return Err(DocError::bad("写入文档原件备份失败"));
            }
        },
    };

    let totalBytes = scope
        .list(&listRelDir)
        .map(|entries| {
            entries
                .into_iter()
                .filter(|e| e.kind == FileKind::File)
                .fold(0u64, |acc, e| acc.saturating_add(e.size))
        })
        .unwrap_or(0);
    let warning = if totalBytes > backupWarnThresholdBytes {
        Some(format!(
            "文档原件备份目录已占用 {} MiB（超过 1 GiB），可在设置中按需清理",
            totalBytes / (1024 * 1024)
        ))
    } else {
        None
    };

    Ok(BackupOutcome {
        backupPath,
        created,
        totalBytes,
        warning,
    })
}

fn encodeHexPrefix8(bytes: &[u8]) -> String {
    const hexChars: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(hexChars[(b >> 4) as usize] as char);
        out.push(hexChars[(b & 0x0f) as usize] as char);
    }
    out
}
