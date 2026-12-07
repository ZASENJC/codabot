//! 基准内容库 `<bindingDir>/base/<sha256>`（设计 §3.1、§6.6）：两端内容一致时留存文本文件的内容，
//! 供两端同时改动时做三方自动合并。按内容摘要寻址，原子写入；不再被任何记录引用的内容由定期清理删除。

use super::model::hex;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// 参与自动合并与留存基准的单文件上限。
pub(crate) const mergeMax: u64 = 1 << 20;
/// 基准库总容量上限；超出时先删最旧的无引用内容。
const totalCap: u64 = 256 << 20;
/// 无引用内容的宽限期：刚写入、记录尚未落库的内容不会被误删。
pub(crate) const graceDefault: Duration = Duration::from_secs(600);

/// 内容是否适合做行级合并：不超过上限、无 NUL 且为合法 UTF-8。
pub(crate) fn mergeable(data: &[u8]) -> bool {
    data.len() as u64 <= mergeMax && !data.contains(&0) && std::str::from_utf8(data).is_ok()
}

pub(crate) struct BaseStore {
    dir: PathBuf,
}

impl BaseStore {
    pub(crate) fn new(bindingDir: &Path) -> Self {
        Self { dir: bindingDir.join("base") }
    }

    fn blob(&self, sha: &str) -> Option<PathBuf> {
        (sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit())).then(|| self.dir.join(sha))
    }

    /// 读取某摘要对应的基准内容；内容与摘要不符（被改坏）视为不存在。
    pub(crate) fn get(&self, sha: &str) -> Option<Vec<u8>> {
        let data = std::fs::read(self.blob(sha)?).ok()?;
        (hex(&Sha256::digest(&data)) == sha).then_some(data)
    }

    /// 留存一份内容（须适合合并）；已存在则只刷新时间，返回其摘要。
    pub(crate) fn put(&self, data: &[u8]) -> Option<String> {
        if !mergeable(data) {
            return None;
        }
        let sha = hex(&Sha256::digest(data));
        let path = self.blob(&sha)?;
        if path.is_file() {
            let _ = std::fs::File::options().write(true).open(&path).and_then(|f| f.set_modified(SystemTime::now()));
            return Some(sha);
        }
        std::fs::create_dir_all(&self.dir).ok()?;
        let temp = self.dir.join(format!("{sha}.{}.tmp", uuid::Uuid::new_v4().simple()));
        let written = std::fs::write(&temp, data).and_then(|_| std::fs::rename(&temp, &path));
        if written.is_err() {
            let _ = std::fs::remove_file(&temp);
            return None;
        }
        Some(sha)
    }

    /// 留存本机文件的内容（两端一致时调用）；文件已变得与 `expectSha` 不符则不留存。
    pub(crate) fn capture(&self, abs: &Path, expectSha: &str) {
        let Ok(meta) = std::fs::symlink_metadata(abs) else { return };
        if !meta.is_file() || meta.len() > mergeMax {
            return;
        }
        let Ok(data) = std::fs::read(abs) else { return };
        if hex(&Sha256::digest(&data)) == expectSha {
            self.put(&data);
        }
    }

    /// 清理：删除不被 `referenced` 引用且超过宽限期的内容；仍超出总容量时继续删最旧的无引用内容。
    pub(crate) fn sweep(&self, referenced: &HashSet<String>, grace: Duration) {
        let Ok(read) = std::fs::read_dir(&self.dir) else { return };
        let now = SystemTime::now();
        let mut total = 0u64;
        let mut loose: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
        for entry in read.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            let modified = meta.modified().unwrap_or(now);
            total += meta.len();
            if name.ends_with(".tmp") {
                if now.duration_since(modified).unwrap_or_default() > Duration::from_secs(3600) {
                    let _ = std::fs::remove_file(entry.path());
                }
            } else if !referenced.contains(&name) {
                loose.push((modified, meta.len(), entry.path()));
            }
        }
        loose.sort_by_key(|(modified, ..)| *modified);
        for (modified, size, path) in loose {
            let expired = now.duration_since(modified).unwrap_or_default() >= grace;
            if !expired && total <= totalCap {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }
}
