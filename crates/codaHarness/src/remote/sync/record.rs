//! 删除绑定后留存的同步记录（设计 §6.13、`H-D23`）：每个文件最后一次两端一致时的内容摘要，按「主机 + 远端目录 + 本机目录」存
//! `syncRecords/<id>.meta.json`（谁的记录）与 `<id>.json`（路径 → 摘要），保留 30 天。重建同一对目录时，首次对齐据此认出
//! 「本机文件还是上次从远端同步来的内容」，直接更新为远端版本，而不是因为远端历史里查不到（例如当年同步的是远端未提交的草稿）报冲突。
//! 新绑定首次对齐用过后即删除。

use super::db::FileRow;
use super::store::sameDirectory;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// 留存天数。
const keepMs: i64 = 30 * 24 * 3600 * 1000;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    hostId: String,
    remotePath: String,
    localDirectory: String,
    savedAt: i64,
    files: u32,
}

/// 一份同步记录。
#[derive(Clone, Debug, Default)]
pub(crate) struct SyncRecord {
    pub savedAt: i64,
    /// 相对路径 → 最后一次两端一致时的摘要（与状态库 `baseSha` 同算法）。
    pub files: HashMap<String, String>,
}

fn nowMs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// 记录目录下所有未过期的记录（过期的顺手删除）。
fn metas(dir: &Path) -> Vec<(PathBuf, Meta)> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let now = nowMs();
    let mut out = Vec::new();
    for entry in read.flatten() {
        let path = entry.path();
        let Some(id) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".meta.json")).map(str::to_owned) else { continue };
        let meta = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Meta>(&b).ok());
        match meta {
            Some(m) if now - m.savedAt < keepMs => out.push((dir.join(id), m)),
            _ => {
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_file(dir.join(format!("{id}.json")));
            }
        }
    }
    out
}

fn matching(dir: &Path, hostId: &str, remotePath: &str, localDirectory: &str) -> Vec<(PathBuf, Meta)> {
    let mut list: Vec<(PathBuf, Meta)> = metas(dir).into_iter().filter(|(_, m)| m.hostId == hostId && m.remotePath == remotePath && sameDirectory(&m.localDirectory, localDirectory)).collect();
    list.sort_by_key(|(_, m)| std::cmp::Reverse(m.savedAt));
    list
}

/// 删除绑定前留存：只记有基准摘要的普通文件与链接。同一对目录的旧记录被替换。
pub(crate) fn save(dir: &Path, hostId: &str, remotePath: &str, localDirectory: &str, rows: &HashMap<String, FileRow>) {
    let files: HashMap<&str, &str> = rows.values().filter(|r| r.kind == "file" || r.kind == "link").filter_map(|r| r.baseSha.as_deref().map(|sha| (r.relPath.as_str(), sha))).collect();
    if files.is_empty() || std::fs::create_dir_all(dir).is_err() {
        return;
    }
    discard(dir, hostId, remotePath, localDirectory);
    let id = uuid::Uuid::new_v4().simple().to_string();
    let meta = Meta { hostId: hostId.to_owned(), remotePath: remotePath.to_owned(), localDirectory: localDirectory.to_owned(), savedAt: nowMs(), files: files.len() as u32 };
    let (Ok(body), Ok(head)) = (serde_json::to_vec(&files), serde_json::to_vec(&meta)) else { return };
    // 先写内容、再写 meta：meta 在即表示记录完整
    let base = dir.join(&id);
    if std::fs::write(base.with_extension("json"), body).is_ok() {
        let temp = dir.join(format!("{id}.meta.tmp"));
        if std::fs::write(&temp, head).is_ok() {
            let _ = std::fs::rename(&temp, dir.join(format!("{id}.meta.json")));
        }
    }
}

/// 同一对目录是否有未过期的记录（只读 meta）。
pub(crate) fn exists(dir: &Path, hostId: &str, remotePath: &str, localDirectory: &str) -> bool {
    !matching(dir, hostId, remotePath, localDirectory).is_empty()
}

/// 读出同一对目录最新的记录。
pub(crate) fn load(dir: &Path, hostId: &str, remotePath: &str, localDirectory: &str) -> Option<SyncRecord> {
    let (base, meta) = matching(dir, hostId, remotePath, localDirectory).into_iter().next()?;
    let files = std::fs::read(base.with_extension("json")).ok().and_then(|b| serde_json::from_slice::<HashMap<String, String>>(&b).ok())?;
    Some(SyncRecord { savedAt: meta.savedAt, files })
}

/// 删除同一对目录的记录（新绑定已用过，或被更新的记录替换）。
pub(crate) fn discard(dir: &Path, hostId: &str, remotePath: &str, localDirectory: &str) {
    for (base, _) in matching(dir, hostId, remotePath, localDirectory) {
        let _ = std::fs::remove_file(base.with_extension("json"));
        let _ = std::fs::remove_file(base.with_extension("meta.json"));
    }
}
