//! 单条回放与批量摘要共用的 dsh 会话日志定位。只缓存命中的路径，指纹和缺失都在本次查询核对。
use super::maxCacheEntries;
use parking_lot::Mutex;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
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

/// 切换数据目录后，旧查询只更新自己持有的路径表。每批只核对一次根目录。
struct Locations {
    root: PathBuf,
    paths: Mutex<HashMap<String, Arc<Path>>>,
}

impl Locations {
    fn current() -> Option<Arc<Self>> {
        static cache: Mutex<Option<Arc<Locations>>> = Mutex::new(None);
        let root = dshHome()?.join("sessions");
        let mut active = cache.lock();
        if let Some(current) = active.as_ref().filter(|c| c.root == root) {
            return Some(current.clone());
        }
        let next = Arc::new(Self {
            root,
            paths: Mutex::default(),
        });
        *active = Some(next.clone());
        Some(next)
    }

    fn cached(&self, id: &str) -> Option<LogFile> {
        let path = self.paths.lock().get(id).cloned()?;
        if let Some(file) = statLog(&path) {
            return Some(file);
        }
        // 查文件时不持锁，另一批请求可能已经补上了新路径。
        let mut paths = self.paths.lock();
        if paths.get(id).is_some_and(|p| Arc::ptr_eq(p, &path)) {
            paths.remove(id);
        }
        None
    }

    fn inProject(&self, project: &Path, id: &str) -> Option<LogFile> {
        let file = statLog(&project.join(id).join(logFileName))?;
        let mut paths = self.paths.lock();
        // 同一 ID 的另一批查找可能已先完成，迟到的结果不能覆盖新条目。
        if paths.contains_key(id) {
            return Some(file);
        }
        if paths.len() >= maxCacheEntries {
            paths.clear();
        }
        paths.insert(id.to_owned(), Arc::from(file.path.as_path()));
        Some(file)
    }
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

/// 单个会话按原目录顺序查找，命中即停止。
pub fn locate(sessionId: &str) -> Option<LogFile> {
    if !validSessionId(sessionId) {
        return None;
    }
    let locations = Locations::current()?;
    locations.cached(sessionId).or_else(|| {
        std::fs::read_dir(&locations.root)
            .ok()?
            .flatten()
            .find_map(|entry| locations.inProject(&entry.path(), sessionId))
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

/// 每个输入保留一个位置。无需读日志的活动会话传 None，未命中的位置也保持为空。
/// 一批只枚举一次工程根，文件 I/O 均在缓存锁外。
pub(super) fn locateBatch<'a>(ids: impl Iterator<Item = Option<&'a str>>) -> Vec<Option<LogFile>> {
    let Some(locations) = Locations::current() else {
        return ids.map(|_| None).collect();
    };
    let mut files = Vec::with_capacity(ids.size_hint().0);
    let mut pending = Vec::new();
    for id in ids {
        let file = id.filter(|id| validSessionId(id)).and_then(|id| {
            let file = locations.cached(id);
            if file.is_none() {
                pending.push((files.len(), id, id.to_ascii_lowercase()));
            }
            file
        });
        files.push(file);
    }
    if pending.is_empty() {
        return files;
    }
    let Ok(projects) = std::fs::read_dir(&locations.root) else {
        return files;
    };
    for project in projects.flatten() {
        let project = project.path();
        let names = availableNames(&project, pending.len());
        pending.retain(|(index, id, lower)| {
            if names.as_ref().is_some_and(|set| !set.contains(lower)) {
                return true;
            }
            files[*index] = locations.inProject(&project, id);
            files[*index].is_none()
        });
        if pending.is_empty() {
            break;
        }
    }
    files
}
