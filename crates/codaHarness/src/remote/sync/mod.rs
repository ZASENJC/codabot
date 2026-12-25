//! 工作树镜像同步（设计 §3.1～§3.3、§6）：绑定存储与状态库、两端 Git 状态检测与只传提交的手动同步（`gitSync`）、
//! 只供联调使用的逐文件直接同步（`handoff::direct` 与 `cycle`）、待审与回收目录。对外只经 [`RemoteHub`](super::RemoteHub) 的同步方法暴露。

pub(crate) mod base;
pub(crate) mod classify;
pub(crate) mod conflictOrigin;
pub(crate) mod cycle;
pub(crate) mod db;
pub(crate) mod gitAlign;
pub(crate) mod gitLocal;
pub(crate) mod gitSides;
pub(crate) mod gitSync;
pub(crate) mod gitTrust;
pub(crate) mod handoff;
pub(crate) mod history;
pub(crate) mod landing;
pub(crate) mod lifecycle;
pub(crate) mod localScan;
pub(crate) mod loops;
pub(crate) mod merge3;
pub(crate) mod model;
pub(crate) mod names;
pub(crate) mod pack;
pub(crate) mod preflight;
pub(crate) mod push;
pub(crate) mod remoteScan;
pub(crate) mod remoteTools;
pub(crate) mod resolve;
pub(crate) mod rules;
pub(crate) mod runtime;
pub(crate) mod store;
pub(crate) mod trash;
pub(crate) mod worktree;
pub(crate) mod worktreeProject;

use super::RemoteHub;
use parking_lot::{Mutex, RwLock};
use remoteTools::Tools;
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
}

impl SyncHub {
    pub(crate) fn new(harnessDir: &Path) -> Self {
        Self { store: store::BindingStore::load(harnessDir), runtimes: RwLock::new(HashMap::new()), weak: OnceLock::new(), tools: Mutex::new(HashMap::new()) }
    }

    pub(crate) fn runtime(&self, bindingId: &str) -> Option<Arc<Runtime>> {
        self.runtimes.read().get(bindingId).cloned()
    }

    pub(crate) fn all(&self) -> Vec<Arc<Runtime>> {
        self.runtimes.read().values().cloned().collect()
    }

    pub(crate) fn forget(&self, bindingId: &str) {
        self.runtimes.write().remove(bindingId);
    }

    /// 某主机上的所有绑定。
    pub(crate) fn forHost(&self, hostId: &str) -> Vec<Arc<Runtime>> {
        self.all().into_iter().filter(|rt| rt.binding.lock().hostId == hostId).collect()
    }

    /// 尽快检测一次（见 [`RemoteHub::nudgeSync`]）。
    pub(crate) fn nudge(&self, hostId: &str) {
        for rt in self.forHost(hostId) {
            rt.requestCheck();
        }
    }
}
