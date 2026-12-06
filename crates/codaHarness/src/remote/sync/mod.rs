//! 工作树镜像同步引擎（设计 §3.1～§3.3、§6）：绑定存储与状态库、规则集、本机与远端检测、
//! 打包传输与落盘、熔断与待审、回收目录、同步屏障与历史回流。对外只经 [`RemoteHub`](super::RemoteHub) 的同步方法暴露。

pub(crate) mod base;
pub(crate) mod classify;
pub(crate) mod conflictOrigin;
pub(crate) mod cycle;
pub(crate) mod db;
pub(crate) mod deferral;
pub(crate) mod gitAlign;
pub(crate) mod gitLocal;
pub(crate) mod gitTrust;
pub(crate) mod handoff;
pub(crate) mod heads;
pub(crate) mod history;
pub(crate) mod landing;
pub(crate) mod live;
pub(crate) mod lifecycle;
pub(crate) mod localScan;
pub(crate) mod localWatch;
pub(crate) mod loops;
pub(crate) mod merge3;
pub(crate) mod model;
pub(crate) mod names;
pub(crate) mod pack;
pub(crate) mod preflight;
pub(crate) mod push;
pub(crate) mod record;
pub(crate) mod remoteScan;
pub(crate) mod remoteWatch;
pub(crate) mod resolve;
pub(crate) mod rules;
pub(crate) mod runtime;
pub(crate) mod store;
pub(crate) mod trash;
pub(crate) mod worktree;
pub(crate) mod worktreeProject;
pub(crate) mod writer;

use super::RemoteHub;
use parking_lot::{Mutex, RwLock};
use remoteWatch::Tools;
use runtime::Runtime;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, OnceLock, Weak};

/// 同步引擎在中枢里的全局状态。
pub(crate) struct SyncHub {
    pub store: store::BindingStore,
    pub runtimes: RwLock<HashMap<String, Arc<Runtime>>>,
    pub weak: OnceLock<Weak<RemoteHub>>,
    pub tools: Mutex<HashMap<String, (u64, Tools)>>,
    scan: Mutex<HashMap<String, ScanInfo>>,
}

#[derive(Default, Clone)]
struct ScanInfo {
    isGit: bool,
    dirs: usize,
    ignored: Vec<String>,
}

impl SyncHub {
    pub(crate) fn new(harnessDir: &Path) -> Self {
        Self { store: store::BindingStore::load(harnessDir), runtimes: RwLock::new(HashMap::new()), weak: OnceLock::new(), tools: Mutex::new(HashMap::new()), scan: Mutex::new(HashMap::new()) }
    }

    pub(crate) fn runtime(&self, bindingId: &str) -> Option<Arc<Runtime>> {
        self.runtimes.read().get(bindingId).cloned()
    }

    pub(crate) fn all(&self) -> Vec<Arc<Runtime>> {
        self.runtimes.read().values().cloned().collect()
    }

    pub(crate) fn noteScan(&self, bindingId: &str, isGit: bool, dirs: usize, ignored: Vec<String>) {
        self.scan.lock().insert(bindingId.to_owned(), ScanInfo { isGit, dirs, ignored });
    }

    pub(crate) fn isGit(&self, bindingId: &str) -> bool {
        self.scan.lock().get(bindingId).is_some_and(|s| s.isGit)
    }

    pub(crate) fn watchDirCount(&self, bindingId: &str) -> usize {
        self.scan.lock().get(bindingId).map_or(0, |s| s.dirs)
    }

    pub(crate) fn ignoredDirs(&self, bindingId: &str) -> Vec<String> {
        self.scan.lock().get(bindingId).map(|s| s.ignored.clone()).unwrap_or_default()
    }

    pub(crate) fn forget(&self, bindingId: &str) {
        self.scan.lock().remove(bindingId);
        self.runtimes.write().remove(bindingId);
    }

    /// 某主机上的所有绑定。
    pub(crate) fn forHost(&self, hostId: &str) -> Vec<Arc<Runtime>> {
        self.all().into_iter().filter(|rt| rt.binding.lock().hostId == hostId).collect()
    }

    /// 尚未做完的远端改动检查：立即触发一次（见 [`RemoteHub::nudgeSync`]）。
    pub(crate) fn nudge(&self, hostId: &str) {
        for rt in self.forHost(hostId) {
            rt.nudge.notify_one();
            rt.dirty.lock().headCheck = true;
            rt.wake.notify_one();
        }
    }

}
