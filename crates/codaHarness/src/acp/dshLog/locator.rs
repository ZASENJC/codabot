//! 单条回放与批量摘要共用的 dsh 会话日志定位。只缓存命中的路径，指纹和缺失都在本次查询核对。
use super::maxCacheEntries;
use parking_lot::Mutex;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::OnceLock,
    time::UNIX_EPOCH,
};

const logFileName: &str = "session.v4.jsonl.zstd";

/// 日志文件位置与指纹。
#[derive(Clone, Debug)]
pub struct LogFile {
    pub path: PathBuf,
    pub mtimeMs: i64,
    pub size: u64,
}

fn locatedCache() -> &'static Mutex<HashMap<String, PathBuf>> {
    static CACHE: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// `dsh` 的数据目录：环境变量 `DSH_HOME`（须为绝对路径），否则用户主目录下的 `.dsh`。
fn dshHome() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("DSH_HOME").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(value);
        return path.is_absolute().then_some(path);
    }
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE");
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME");
    home.filter(|v| !v.is_empty())
        .map(|h| PathBuf::from(h).join(".dsh"))
}

/// `sessionId` 来自页面请求，拼进路径前只放行 UUID 一类的字符。
fn validSessionId(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn statLog(path: &Path) -> Option<LogFile> {
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let mtimeMs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Some(LogFile {
        path: path.to_path_buf(),
        mtimeMs,
        size: meta.len(),
    })
}

fn cachedLog(root: &Path, id: &str) -> Option<LogFile> {
    let path = locatedCache().lock().get(id).cloned()?;
    if path.parent()?.parent()?.parent()? != root {
        return None;
    }
    if let Some(file) = statLog(&path) {
        return Some(file);
    }
    locatedCache().lock().remove(id);
    None
}

fn projectLog(project: &Path, id: &str) -> Option<LogFile> {
    let file = statLog(&project.join(id).join(logFileName))?;
    let mut cache = locatedCache().lock();
    if cache.len() >= maxCacheEntries {
        cache.clear();
    }
    cache.insert(id.to_owned(), file.path.clone());
    Some(file)
}

/// 单个会话按原目录顺序查找，命中即停止。
pub fn locate(sessionId: &str) -> Option<LogFile> {
    if !validSessionId(sessionId) {
        return None;
    }
    let root = dshHome()?.join("sessions");
    cachedLog(&root, sessionId).or_else(|| {
        std::fs::read_dir(root)
            .ok()?
            .flatten()
            .find_map(|entry| projectLog(&entry.path(), sessionId))
    })
}

/// 仅在待查条目较多时做一次有界的目录预筛。目录较大、名称不可解析或无法枚举时直接查原路径。
/// 预筛兼容忽略大小写的文件系统，最终仍按原 ID 核实文件。
fn availableNames(project: &Path, pending: usize) -> Option<HashSet<String>> {
    if pending < 8 {
        return None;
    }
    let mut names = HashSet::new();
    for (index, item) in std::fs::read_dir(project).ok()?.enumerate() {
        if index >= pending {
            return None;
        }
        names.insert(item.ok()?.file_name().to_str()?.to_ascii_lowercase());
    }
    Some(names)
}

/// 一次列表只枚举一次工程根。每个 ID 命中第一个日志后退出后续查找，文件操作都在缓存锁外。
pub(super) fn locateBatch<'a>(ids: impl Iterator<Item = &'a str>) -> HashMap<&'a str, LogFile> {
    let mut found = HashMap::new();
    let Some(root) = dshHome().map(|home| home.join("sessions")) else {
        return found;
    };
    let mut pending = Vec::new();
    for id in ids.filter(|id| validSessionId(id)) {
        if let Some(file) = cachedLog(&root, id) {
            found.insert(id, file);
        } else {
            pending.push((id, id.to_ascii_lowercase()));
        }
    }
    if pending.is_empty() {
        return found;
    }
    let Ok(projects) = std::fs::read_dir(root) else {
        return found;
    };
    for project in projects.flatten() {
        let project = project.path();
        let names = availableNames(&project, pending.len());
        pending.retain(|(id, lower)| {
            if names.as_ref().is_some_and(|set| !set.contains(lower)) {
                return true;
            }
            let Some(file) = projectLog(&project, id) else {
                return true;
            };
            found.insert(*id, file);
            false
        });
        if pending.is_empty() {
            break;
        }
    }
    found
}
