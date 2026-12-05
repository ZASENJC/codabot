//! 拖出暂存（设计 §6.9）：把远端文件下载到 `<data>/harness/dragCache/<stageId>/`，拖拽结束后删除，过期的定期清扫。

use super::RemoteError;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// 暂存的最长保留时间（拖拽正常几秒内结束；崩溃或异常遗留的超时清扫）。
pub(super) const stageMaxAge: Duration = Duration::from_secs(3600);
/// 周期清扫间隔。
pub(super) const stageSweepInterval: Duration = Duration::from_secs(600);

pub(super) fn cacheRoot(dataDir: &Path) -> PathBuf {
    dataDir.join("dragCache")
}

/// 暂存标识只含 32 位十六进制，防止路径穿越。
pub(super) fn validStageId(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn stageNotFound() -> RemoteError {
    RemoteError::notFound("STAGE_NOT_FOUND", "拖拽暂存不存在或已过期")
}

/// 新建暂存目录（仅当前用户可访问）。
pub(super) fn createStage(root: &Path, stageId: &str) -> std::io::Result<PathBuf> {
    let dir = root.join(stageId);
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&dir)?;
    Ok(dir)
}

pub(super) fn removeStage(root: &Path, stageId: &str) -> Result<(), RemoteError> {
    if !validStageId(stageId) {
        return Err(stageNotFound());
    }
    let dir = root.join(stageId);
    match std::fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&dir).map_err(|_| RemoteError::new(500, None, "删除拖拽暂存失败")),
        _ => Err(stageNotFound()),
    }
}

/// 尽力删除（失败的暂存留给周期清扫）。
pub(super) fn removeStageQuiet(root: &Path, stageId: &str) {
    let _ = std::fs::remove_dir_all(root.join(stageId));
}

/// 清扫超过 [`stageMaxAge`] 的暂存目录；只处理 32 位十六进制命名的真实子目录。
pub(super) fn sweepStages(root: &Path) {
    let Ok(read) = std::fs::read_dir(root) else { return };
    for entry in read.flatten() {
        let name = entry.file_name();
        let Some(id) = name.to_str().filter(|id| validStageId(id)) else { continue };
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else { continue };
        let age = meta.modified().ok().and_then(|at| SystemTime::now().duration_since(at).ok());
        if meta.is_dir() && age.is_some_and(|age| age >= stageMaxAge) {
            removeStageQuiet(root, id);
        }
    }
}
