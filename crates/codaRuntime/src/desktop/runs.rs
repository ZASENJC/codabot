//! 每个宿主一份活动执行表。查询只借用当前执行，登记按作用域回收。
use super::{AnyWeak, execution::Execution};
use parking_lot::Mutex;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
};

#[derive(Clone, Debug)]
#[cfg_attr(not(feature = "news"), allow(dead_code))]
pub(crate) struct ActiveRunSnapshot {
    pub workspace: PathBuf,
    pub file: String,
    pub startedAtMs: i64,
    pub isBot: bool,
}

// 外层 Arc 只标识这次登记。即使同一执行再次登记，旧守卫也不能移除新条目。
type Threads = HashMap<String, Arc<AnyWeak>>;

#[derive(Default)]
pub(super) struct RunRegistry {
    workspaces: Mutex<HashMap<PathBuf, Threads>>,
}

#[must_use]
pub(super) struct RunRegistration<'a> {
    registry: &'a RunRegistry,
    workspace: &'a Path,
    file: &'a str,
    entry: Arc<AnyWeak>,
}

impl Drop for RunRegistration<'_> {
    fn drop(&mut self) {
        let mut workspaces = self.registry.workspaces.lock();
        let Some(threads) = workspaces.get_mut(self.workspace) else {
            return;
        };
        if threads
            .get(self.file)
            .is_some_and(|entry| Arc::ptr_eq(entry, &self.entry))
        {
            threads.remove(self.file);
            if threads.is_empty() {
                workspaces.remove(self.workspace);
            }
        }
    }
}

impl RunRegistry {
    pub(super) fn register<'a>(&'a self, execution: &'a Execution) -> RunRegistration<'a> {
        let weak: AnyWeak = execution.own.clone();
        let entry = Arc::new(weak);
        self.workspaces
            .lock()
            .entry(execution.workspace.clone())
            .or_default()
            .insert(execution.file.clone(), entry.clone());
        RunRegistration {
            registry: self,
            workspace: &execution.workspace,
            file: &execution.file,
            entry,
        }
    }

    pub(super) fn get(&self, workspace: &Path, file: &str) -> Option<Arc<Execution>> {
        self.workspaces
            .lock()
            .get(workspace)?
            .get(file)?
            .upgrade()?
            .downcast()
            .ok()
    }

    /// 只在锁内获取存活的执行。访问页面通道等执行内部状态时，登记表锁已经释放。
    pub(super) fn executions(&self) -> Vec<Arc<Execution>> {
        self.workspaces
            .lock()
            .values()
            .flat_map(|threads| threads.values())
            .filter_map(|entry| entry.upgrade()?.downcast().ok())
            .collect()
    }

    pub(super) fn snapshot(&self) -> Vec<ActiveRunSnapshot> {
        self.executions()
            .into_iter()
            .filter(|exec| !exec.childFile.load(Ordering::Acquire))
            .map(|exec| ActiveRunSnapshot {
                workspace: exec.workspace.clone(),
                file: exec.file.clone(),
                startedAtMs: exec.startedAtMs,
                isBot: exec.isBot.load(Ordering::Acquire),
            })
            .collect()
    }

    pub(super) fn files(&self, workspace: &Path) -> HashSet<String> {
        self.workspaces
            .lock()
            .get(workspace)
            .into_iter()
            .flatten()
            .filter(|(_, entry)| entry.strong_count() > 0)
            .map(|(file, _)| file.clone())
            .collect()
    }

    pub(super) fn hasActive(&self) -> bool {
        self.workspaces
            .lock()
            .values()
            .any(|threads| threads.values().any(|entry| entry.strong_count() > 0))
    }

    pub(super) fn hasBotThreads(&self, home: &Path, file: &str) -> bool {
        let stem = file.strip_suffix(".jsonl").unwrap_or(file);
        let qqPrefix = format!("qq/{stem}/");
        let deviceThread = format!("devices/{file}");
        self.workspaces.lock().get(home).is_some_and(|threads| {
            threads.iter().any(|(key, entry)| {
                entry.strong_count() > 0
                    && (key == file || key == &deviceThread || key.starts_with(&qqPrefix))
            })
        })
    }
}
