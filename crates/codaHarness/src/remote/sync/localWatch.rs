//! 本机侧监听（设计 §6.5 第 2 步）：`notify` 逐目录非递归注册（被忽略的 `node_modules` 等不占监听数），
//! 事件 250 ms 合批；溢出或要求重扫时请求完整对账。

use super::localScan::scanLocal;
use super::super::syncApi::SyncFilter;
use super::rules::RuleSet;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use tokio::sync::mpsc;

pub(crate) enum LocalEvent {
    Paths(Vec<String>),
    /// 缓冲溢出或系统要求重扫。
    Rescan,
}

pub(crate) struct LocalWatch {
    watcher: RecommendedWatcher,
    root: PathBuf,
    dirs: HashSet<String>,
    pub rx: mpsc::UnboundedReceiver<LocalEvent>,
    /// 部分目录注册失败（如监听数达上限）：需要靠更勤的完整对账兜底。
    pub degraded: bool,
}

fn relOf(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?.to_str()?.replace('\\', "/");
    (!rel.is_empty()).then_some(rel)
}

impl LocalWatch {
    pub(crate) fn start(root: &Path, filter: &SyncFilter) -> Option<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        let base = root.to_path_buf();
        let handler = move |res: notify::Result<Event>| {
            let msg = match res {
                Ok(event) if event.need_rescan() => LocalEvent::Rescan,
                Ok(event) => {
                    let paths: Vec<String> = event.paths.iter().filter_map(|p| relOf(&base, p)).filter(|rel| !rel.starts_with(".git/") || rel == ".git/HEAD").collect();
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
        let mut me = Self { watcher, root: root.to_path_buf(), dirs: HashSet::new(), rx, degraded: false };
        let scan = scanLocal(root, filter);
        me.sync(&scan.dirs);
        me.watchDir(".git");
        Some(me)
    }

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

    /// 新建目录出现时，补注册它及其规则内的子目录。
    pub(crate) fn addTree(&mut self, rel: &str, rules: &RuleSet) {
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
