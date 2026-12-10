//! 本机回收目录（设计 §6.6）：`<bindingDir>/trash/<日期>/<批次>/files/<相对路径>` 与 `meta.json`。
//! 本机覆盖或删除前，旧版本先移入此处；按批次列出、恢复、过期清理。

use super::super::syncApi::{SyncSide, SyncTrashBatch, SyncTrashReason};
use super::model::{dateDir, nowMs};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 保留天数与总配额。
pub(crate) const keepDays: i64 = 7;
pub(crate) const quotaBytes: u64 = 2 << 30;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrashMeta {
    pub batchId: String,
    pub at: i64,
    pub reason: String,
    /// 被移入回收目录的文件（相对路径与大小）。
    pub files: Vec<(String, u64)>,
    /// 本批新增、撤销时需移除的文件。
    #[serde(default)]
    pub added: Vec<String>,
}

pub(crate) fn reasonText(reason: SyncTrashReason) -> &'static str {
    match reason {
        SyncTrashReason::Overwrite => "overwrite",
        SyncTrashReason::Delete => "delete",
        SyncTrashReason::Initial => "initial",
    }
}

fn reasonOf(text: &str) -> SyncTrashReason {
    match text {
        "delete" => SyncTrashReason::Delete,
        "initial" => SyncTrashReason::Initial,
        _ => SyncTrashReason::Overwrite,
    }
}

/// 一个本机回收批次的写入端。
pub(crate) struct LocalTrash {
    dir: PathBuf,
    meta: Mutex<TrashMeta>,
}

impl LocalTrash {
    pub(crate) fn new(bindingDir: &Path, reason: SyncTrashReason) -> Self {
        let at = nowMs();
        let batchId = uuid::Uuid::new_v4().simple().to_string()[..12].to_owned();
        let dir = bindingDir.join("trash").join(dateDir(at)).join(&batchId);
        Self { dir, meta: Mutex::new(TrashMeta { batchId, at, reason: reasonText(reason).to_owned(), files: Vec::new(), added: Vec::new() }) }
    }

    /// 把现有本机文件留一份旧版本：优先硬链接（零拷贝且之后的原子替换不留空窗），跨设备时复制。
    pub(crate) fn keep(&self, rel: &str, abs: &Path) -> std::io::Result<()> {
        let target = self.dir.join("files").join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let size = std::fs::symlink_metadata(abs).map(|m| m.len()).unwrap_or(0);
        if std::fs::symlink_metadata(abs)?.file_type().is_symlink() {
            let link = std::fs::read_link(abs)?;
            std::fs::write(&target, link.to_string_lossy().as_bytes())?;
        } else if std::fs::hard_link(abs, &target).is_err() {
            std::fs::copy(abs, &target)?;
        }
        self.meta.lock().files.push((rel.to_owned(), size));
        Ok(())
    }

    /// 删除：留旧版本后移除原文件。
    pub(crate) fn remove(&self, rel: &str, abs: &Path) -> std::io::Result<()> {
        self.keep(rel, abs)?;
        std::fs::remove_file(abs)
    }

    pub(crate) fn noteAdded(&self, rel: &str) {
        self.meta.lock().added.push(rel.to_owned());
    }

    pub(crate) fn isEmpty(&self) -> bool {
        let meta = self.meta.lock();
        meta.files.is_empty() && meta.added.is_empty()
    }

    /// 写出元数据（批次为空时不落盘）。
    pub(crate) fn finish(&self) {
        if self.isEmpty() {
            return;
        }
        if std::fs::create_dir_all(&self.dir).is_ok()
            && let Ok(bytes) = serde_json::to_vec(&*self.meta.lock())
        {
            let _ = std::fs::write(self.dir.join("meta.json"), bytes);
        }
    }
}

fn batchDirs(bindingDir: &Path) -> Vec<(PathBuf, TrashMeta)> {
    let mut out = Vec::new();
    let Ok(days) = std::fs::read_dir(bindingDir.join("trash")) else { return out };
    for day in days.flatten() {
        let Ok(batches) = std::fs::read_dir(day.path()) else { continue };
        for batch in batches.flatten() {
            if let Some(meta) = std::fs::read(batch.path().join("meta.json")).ok().and_then(|b| serde_json::from_slice::<TrashMeta>(&b).ok()) {
                out.push((batch.path(), meta));
            }
        }
    }
    out.sort_by_key(|(_, m)| std::cmp::Reverse(m.at));
    out
}

pub(crate) fn listLocal(bindingDir: &Path) -> Vec<SyncTrashBatch> {
    batchDirs(bindingDir)
        .into_iter()
        .map(|(_, m)| SyncTrashBatch {
            batchId: m.batchId.clone(),
            side: SyncSide::Local,
            at: m.at,
            reason: reasonOf(&m.reason),
            files: (m.files.len() + m.added.len()) as u32,
            bytes: m.files.iter().map(|(_, s)| s).sum(),
            samples: m.files.iter().map(|(p, _)| p.clone()).chain(m.added.iter().cloned()).take(20).collect(),
        })
        .collect()
}

pub(crate) fn findBatch(bindingDir: &Path, batchId: &str) -> Option<(PathBuf, TrashMeta)> {
    batchDirs(bindingDir).into_iter().find(|(_, m)| m.batchId == batchId)
}

/// 最近一次移入回收目录的某文件旧版本（供待审差异的「之前」一侧）。
pub(crate) fn latestVersion(bindingDir: &Path, rel: &str) -> Option<PathBuf> {
    batchDirs(bindingDir).into_iter().find(|(_, m)| m.files.iter().any(|(p, _)| p == rel)).map(|(dir, _)| dir.join("files").join(rel))
}

/// 清理超过保留期的批次，并在超出配额时从最旧的开始删除。
pub(crate) fn sweepLocal(bindingDir: &Path) {
    let cutoff = nowMs() - keepDays * 86_400_000;
    let mut batches = batchDirs(bindingDir);
    batches.retain(|(dir, m)| {
        let expired = m.at < cutoff;
        if expired {
            let _ = std::fs::remove_dir_all(dir);
        }
        !expired
    });
    let mut total: u64 = batches.iter().map(|(_, m)| m.files.iter().map(|(_, s)| s).sum::<u64>()).sum();
    while total > quotaBytes && batches.len() > 1 {
        let Some((dir, m)) = batches.pop() else { break };
        total = total.saturating_sub(m.files.iter().map(|(_, s)| s).sum::<u64>());
        let _ = std::fs::remove_dir_all(dir);
    }
    if let Ok(days) = std::fs::read_dir(bindingDir.join("trash")) {
        for day in days.flatten() {
            let _ = std::fs::remove_dir(day.path());
        }
    }
}
