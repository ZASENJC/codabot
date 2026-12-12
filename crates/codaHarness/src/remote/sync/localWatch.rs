//! 本机侧监听（设计 §6.5 第 2 步）：
//! - macOS（FSEvents）与 Windows（ReadDirectoryChangesW）原生支持单句柄递归监听，只对根目录注册 1 条 `Recursive` 监听，
//!   避免 macOS 逐目录注册触发 `O(N²)` 重建与 `kFSEventStreamCreateFlagWatchRoot` 耗尽进程 FD 上限；忽略路径由规则集在事件层过滤。
//! - Linux（inotify）保持逐目录非递归注册，避免被忽略的 `node_modules` / `target` 占用 `max_user_watches`。
//!
//! 事件 250 ms 合批；溢出或要求重扫时请求完整对账。

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use super::localScan::scanLocal;
use super::super::syncApi::SyncFilter;
use super::rules::{RuleSet, tempPrefix};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use std::collections::HashSet;
use std::path::Path;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use std::path::PathBuf;
use tokio::sync::mpsc;

/// macOS（FSEvents）与 Windows（ReadDirectoryChangesW）使用单根递归监听；其余平台（Linux inotify）逐目录非递归监听。
pub(crate) const recursiveNative: bool = cfg!(any(target_os = "macos", target_os = "windows"));

pub(crate) enum LocalEvent {
    Paths(Vec<String>),
    /// 缓冲溢出或系统要求重扫。
    Rescan,
}

pub(crate) struct LocalWatch {
    #[allow(dead_code)]
    watcher: RecommendedWatcher,
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    root: PathBuf,
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    dirs: HashSet<String>,
    pub rx: mpsc::UnboundedReceiver<LocalEvent>,
    /// 部分目录注册失败（如监听数达上限）：需要靠更勤的完整对账兜底。
    pub degraded: bool,
}

fn relOf(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?.to_str()?.replace('\\', "/");
    (!rel.is_empty()).then_some(rel)
}

/// 在事件回调入口先过滤 `.codaSync-*` 临时文件与绝大多数 `.git` 内部变化，减少无意义唤醒。
fn keepWatchPath(rel: &str) -> bool {
    if rel == ".git" {
        return false;
    }
    if rel.starts_with(".git/") && rel != ".git/HEAD" && rel != ".git/info/exclude" {
        return false;
    }
    !rel.split('/').any(|part| part.starts_with(tempPrefix))
}

impl LocalWatch {
    pub(crate) fn start(root: &Path, filter: &SyncFilter) -> Option<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        let base = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let handlerBase = base.clone();
        let handler = move |res: notify::Result<Event>| {
            let msg = match res {
                Ok(event) if event.need_rescan() => LocalEvent::Rescan,
                Ok(event) => {
                    let paths: Vec<String> = event.paths.iter().filter_map(|p| relOf(&handlerBase, p)).filter(|rel| keepWatchPath(rel)).collect();
                    if paths.is_empty() {
                        return;
                    }
                    LocalEvent::Paths(paths)
                }
                Err(_) => LocalEvent::Rescan,
            };
            let _ = tx.send(msg);
        };
        let watcher = notify::recommended_watcher(handler).ok()?;
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            let mut watcher = watcher;
            let _ = filter;
            if watcher.watch(&base, RecursiveMode::Recursive).is_err() {
                return None;
            }
            Some(Self { watcher, rx, degraded: false })
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let mut me = Self { watcher, root: base, dirs: HashSet::new(), rx, degraded: false };
            let scan = scanLocal(&me.root, filter);
            me.sync(&scan.dirs);
            me.watchDir(".git");
            Some(me)
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn watchDir(&mut self, rel: &str) {
        if self.dirs.contains(rel) {
            return;
        }
        let abs = if rel.is_empty() { self.root.clone() } else { self.root.join(rel) };
        if self.watcher.watch(&abs, RecursiveMode::NonRecursive).is_ok() {
            self.dirs.insert(rel.to_owned());
        } else if abs.is_dir() {
            self.degraded = true;
        }
    }

    /// 让监听集合与目录列表一致（新增注册、已不存在的取消）。
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    pub(crate) fn sync(&mut self, dirs: &[String]) {
        let wanted: HashSet<&String> = dirs.iter().collect();
        let stale: Vec<String> = self.dirs.iter().filter(|d| !wanted.contains(d) && d.as_str() != ".git").cloned().collect();
        for dir in stale {
            let abs = if dir.is_empty() { self.root.clone() } else { self.root.join(&dir) };
            let _ = self.watcher.unwatch(&abs);
            self.dirs.remove(&dir);
        }
        for dir in dirs {
            self.watchDir(dir);
        }
    }

    /// 新建目录出现时，补注册它及其规则内的子目录（单根递归监听平台为空操作）。
    pub(crate) fn addTree(&mut self, rel: &str, rules: &RuleSet) {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            let _ = (rel, rules);
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let mut stack = vec![rel.to_owned()];
            while let Some(dir) = stack.pop() {
                if !self.root.join(&dir).is_dir() || !rules.allowed(&dir, true) {
                    continue;
                }
                self.watchDir(&dir);
                if let Ok(read) = std::fs::read_dir(self.root.join(&dir)) {
                    for item in read.flatten() {
                        if item.file_type().is_ok_and(|t| t.is_dir()) && let Some(name) = item.file_name().to_str() {
                            stack.push(format!("{dir}/{name}"));
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    use std::time::Duration;

    #[test]
    fn keepWatchPathFiltersTempAndGitInternals() {
        assert!(keepWatchPath("src/main.rs"));
        assert!(keepWatchPath(".git/HEAD"));
        assert!(keepWatchPath(".git/info/exclude"));
        assert!(!keepWatchPath(".git"));
        assert!(!keepWatchPath(".git/index.lock"));
        assert!(!keepWatchPath(".git/objects/ab/cdef"));
        assert!(!keepWatchPath("src/.codaSync-deadbeef"));
        assert!(!keepWatchPath(".codaSync-deadbeef"));
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[tokio::test]
    async fn recursiveRootWatchReceivesNestedSubdirEventsWithoutDegrading() {
        let base = std::env::temp_dir().join(format!("codaWatchTest-{}", uuid::Uuid::new_v4().simple()));
        for i in 0..20 {
            std::fs::create_dir_all(base.join(format!("sub{i}/nested"))).unwrap();
        }
        std::fs::create_dir_all(base.join(".git/objects")).unwrap();

        let filter = SyncFilter {
            mode: super::super::super::syncApi::SyncFilterMode::Gitignore,
            syncEnv: false,
            syncMemory: false,
            rules: Vec::new(),
            forceInclude: Vec::new(),
            exclude: Vec::new(),
        };
        let mut watch = LocalWatch::start(&base, &filter).expect("LocalWatch::start");
        assert!(!watch.degraded, "native recursive watch must not degrade");
        assert!(recursiveNative);

        // 创建全新的深层子目录并写入文件（无需调用 addTree），同时写入应被过滤的临时文件与 .git/objects
        let newDir = base.join("fresh/deep");
        std::fs::create_dir_all(&newDir).unwrap();
        std::fs::write(newDir.join(".codaSync-ignored"), b"tmp").unwrap();
        std::fs::write(base.join(".git/objects/noise"), b"git").unwrap();
        std::fs::write(newDir.join("hello.txt"), b"ok").unwrap();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let mut sawHello = false;
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout_at(deadline, watch.rx.recv()).await {
                Ok(Some(LocalEvent::Paths(paths))) => {
                    for p in &paths {
                        assert!(!p.contains(tempPrefix), "temp file leaked into watch events: {p}");
                        assert!(!p.starts_with(".git/objects"), "git internals leaked: {p}");
                        if p == "fresh/deep/hello.txt" {
                            sawHello = true;
                        }
                    }
                    if sawHello {
                        break;
                    }
                }
                Ok(Some(LocalEvent::Rescan)) => {
                    sawHello = true;
                    break;
                }
                _ => break,
            }
        }
        assert!(sawHello, "expected nested file event from recursive root watch");
        let _ = std::fs::remove_dir_all(&base);
    }
}
