//! 单个绑定的运行时：状态机、脏路径集合、状态快照与 `sync.status` 节流事件（每绑定 ≤ 4 次/秒）。

use super::super::api::Event;
use super::super::stream::StreamRegistry;
use super::super::syncApi::*;
use super::db::Db;
use super::pack::Progress;
use super::remoteWatch::WatchMode;
use super::rules::{RuleSet, TrustGate};
use coda_core::lease::SyncBindingLock;
use parking_lot::Mutex;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

const emitGap: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(crate) struct Dirty {
    pub local: HashSet<String>,
    pub remote: HashSet<String>,
    pub fullLocal: bool,
    pub fullRemote: bool,
    /// 需要立即检查两端 `HEAD`。
    pub headCheck: bool,
}

pub(crate) struct TransferInfo {
    pub direction: SyncDirection,
    pub files: u32,
    pub bytes: u64,
    pub progress: Arc<Progress>,
    pub started: Instant,
}

pub(crate) struct RtState {
    pub state: SyncState,
    pub pause: Option<SyncPause>,
    pub error: Option<String>,
    pub transfer: Option<TransferInfo>,
    pub lastSyncAt: Option<i64>,
    pub localHead: Option<GitHead>,
    pub remoteHead: Option<GitHead>,
    pub newRemoteCommits: u32,
    /// 「继续同步」：下一轮跳过熔断检查。
    pub bypassBurst: bool,
    /// 分支切换后的一次性偏好（`PreferRemote` / `PreferLocal`）。
    pub prefer: Option<SyncSide>,
    pub mode: Option<WatchMode>,
    pub lastHeadCheck: Option<Instant>,
    /// 主人手动暂停（未持锁）。
    pub userPaused: bool,
    pub handoffBusy: bool,
    /// 熔断暂停时被搁置的批次（用于「撤销本批」）。
    pub heldBatch: Vec<super::cycle::Held>,
    pub lastEmit: Option<Instant>,
    pub emitScheduled: bool,
    /// 越权写计数与样本（自上次交接写者起）。
    pub overreachCount: u32,
    pub overreachSamples: Vec<SyncOverreachSample>,
    /// 自动合并计数与最近记录。
    pub mergeCount: u32,
    pub recentMerges: Vec<SyncMergeEntry>,
    /// 与本绑定匹配、正在工作的远端终端（用于「交回远端」提示）。
    pub remoteWorking: HashSet<String>,
    /// 远端仓库的工作树（随 `HEAD` 检查刷新）与当前工作树的真实路径（`pwd -P`）。
    pub worktrees: Vec<super::worktree::RemoteWorktree>,
    pub remoteReal: Option<String>,
    /// 已见过的工作树路径（持久化在状态库）；`None` 表示还没列出过，第一次列出的全部视为已见。
    pub knownWorktrees: Option<HashSet<String>>,
    /// 本机扫描遇到的嵌套仓库或工作树（相对路径，gitignore 模式）。
    pub nestedLocal: Vec<String>,
}

pub(crate) struct Rules {
    pub local: Option<Arc<RuleSet>>,
    pub remote: Option<Arc<RuleSet>>,
}

pub(crate) struct Runtime {
    pub id: String,
    pub binding: Mutex<SyncBinding>,
    pub alias: Mutex<String>,
    pub db: Arc<Db>,
    pub dir: PathBuf,
    pub st: Mutex<RtState>,
    /// 同一绑定的扫描、传输、屏障与冲突处理互斥。
    pub op: tokio::sync::Mutex<()>,
    pub wake: Notify,
    /// 立即检查一次远端（`vpsTerminalWait` / `vpsExec` 结束、适配器 `working → idle`）。
    pub nudge: Notify,
    pub dirty: Mutex<Dirty>,
    pub lock: Mutex<Option<SyncBindingLock>>,
    pub tasks: Mutex<Vec<JoinHandle<()>>>,
    pub reviews: Mutex<Vec<SyncReviewItem>>,
    pub rules: Mutex<Rules>,
    pub trust: TrustGate,
    pub streams: Arc<StreamRegistry>,
    pub caseInsensitive: bool,
    /// 本机回合读过的文件的远端改动延迟（设计 §6.5 第 6 项）。
    pub deferral: super::deferral::Deferral,
}

impl Runtime {
    pub(crate) fn new(binding: SyncBinding, alias: String, db: Arc<Db>, dir: PathBuf, streams: Arc<StreamRegistry>) -> Arc<Self> {
        let rt = Arc::new(Self {
            id: binding.bindingId.clone(),
            caseInsensitive: probeCaseInsensitive(&binding.localDirectory),
            binding: Mutex::new(binding),
            alias: Mutex::new(alias),
            db,
            dir,
            st: Mutex::new(RtState {
                state: SyncState::Offline,
                pause: None,
                error: None,
                transfer: None,
                lastSyncAt: None,
                localHead: None,
                remoteHead: None,
                newRemoteCommits: 0,
                bypassBurst: false,
                prefer: None,
                mode: None,
                lastHeadCheck: None,
                userPaused: false,
                handoffBusy: false,
                heldBatch: Vec::new(),
                lastEmit: None,
                emitScheduled: false,
                overreachCount: 0,
                overreachSamples: Vec::new(),
                mergeCount: 0,
                recentMerges: Vec::new(),
                remoteWorking: HashSet::new(),
                worktrees: Vec::new(),
                remoteReal: None,
                knownWorktrees: None,
                nestedLocal: Vec::new(),
            }),
            op: tokio::sync::Mutex::new(()),
            wake: Notify::new(),
            nudge: Notify::new(),
            dirty: Mutex::new(Dirty { fullLocal: true, fullRemote: true, headCheck: true, ..Dirty::default() }),
            lock: Mutex::new(None),
            tasks: Mutex::new(Vec::new()),
            reviews: Mutex::new(Vec::new()),
            rules: Mutex::new(Rules { local: None, remote: None }),
            trust: TrustGate::new(),
            streams,
            deferral: super::deferral::Deferral::default(),
        });
        rt.reloadReviews();
        rt
    }

    pub(crate) fn binding(&self) -> SyncBinding {
        self.binding.lock().clone()
    }

    pub(crate) fn root(&self) -> PathBuf {
        PathBuf::from(self.binding.lock().localDirectory.clone())
    }

    pub(crate) fn setState(self: &Arc<Self>, state: SyncState) {
        self.st.lock().state = state;
        self.emit();
    }

    /// 暂停（熔断、分支切换、冲突需关注等）：保存原因并持久化。
    pub(crate) fn setPause(self: &Arc<Self>, pause: SyncPause) {
        {
            let mut st = self.st.lock();
            st.state = SyncState::Paused;
            st.pause = Some(pause);
            st.transfer = None;
        }
        self.emit();
    }

    pub(crate) fn clearPause(self: &Arc<Self>) {
        {
            let mut st = self.st.lock();
            st.pause = None;
            st.heldBatch.clear();
            st.state = SyncState::Idle;
        }
        self.emit();
    }

    pub(crate) fn isPaused(&self) -> bool {
        self.st.lock().pause.is_some()
    }

    pub(crate) fn setError(self: &Arc<Self>, message: String) {
        {
            let mut st = self.st.lock();
            st.error = Some(message);
            st.state = SyncState::Error;
            st.transfer = None;
        }
        self.emit();
    }

    pub(crate) fn markDirtyLocal(&self, paths: impl IntoIterator<Item = String>) {
        self.dirty.lock().local.extend(paths);
        self.wake.notify_one();
    }

    pub(crate) fn markDirtyRemote(&self, paths: impl IntoIterator<Item = String>) {
        self.dirty.lock().remote.extend(paths);
        self.wake.notify_one();
    }

    pub(crate) fn requestFull(&self) {
        {
            let mut d = self.dirty.lock();
            d.fullLocal = true;
            d.fullRemote = true;
            d.headCheck = true;
        }
        self.wake.notify_one();
    }

    pub(crate) fn abortTasks(&self) {
        for task in self.tasks.lock().drain(..) {
            task.abort();
        }
    }

    /// 记录一次自动合并（保留最近 20 条）。
    pub(crate) fn recordMerge(&self, relPath: &str, added: u32, removed: u32) {
        let mut st = self.st.lock();
        st.mergeCount = st.mergeCount.saturating_add(1);
        st.recentMerges.push(SyncMergeEntry { relPath: relPath.to_owned(), at: super::model::nowMs(), added, removed });
        let extra = st.recentMerges.len().saturating_sub(20);
        st.recentMerges.drain(..extra);
    }

    pub(crate) fn reloadReviews(&self) {
        let items = self.db.reviews().unwrap_or_default();
        let list = items
            .into_iter()
            .map(|r| SyncReviewItem {
                relPath: r.relPath,
                category: if r.reviewCategory.as_deref() == Some("agent") { SyncReviewCategory::Agent } else { SyncReviewCategory::Exec },
                kind: changeKind(r.reviewKind.as_deref()),
                at: r.reviewAt.unwrap_or(0),
                committed: None,
            })
            .collect();
        *self.reviews.lock() = list;
    }

    pub(crate) fn snapshot(&self) -> SyncStatus {
        let binding = self.binding();
        let counts = SyncCounts {
            tracked: self.db.count("WHERE remoteMtime IS NOT NULL"),
            pendingPush: self.db.count("WHERE pushState<>'none'"),
            pendingReview: self.db.count("WHERE reviewState='pending'"),
            conflicts: self.db.count("WHERE conflictState<>'none'"),
        };
        let st = self.st.lock();
        let transfer = st.transfer.as_ref().map(|t| {
            let done = t.progress.doneBytes.load(Ordering::Relaxed).min(t.bytes.max(1));
            let secs = t.started.elapsed().as_secs_f64().max(0.001);
            let rate = (done as f64 / secs) as u64;
            let etaMs = (rate > 0 && t.bytes > done).then(|| ((t.bytes - done) as f64 / rate as f64 * 1000.0) as u64);
            SyncTransfer { direction: t.direction, files: t.files, bytes: t.bytes, doneBytes: done, rateBps: rate, etaMs }
        });
        let handBackHint = binding.delivery == SyncDelivery::Live && binding.writer == SyncSide::Local && !st.remoteWorking.is_empty();
        let worktrees = super::worktree::views(&st, &binding.remotePath);
        SyncStatus {
            binding,
            hostAlias: self.alias.lock().clone(),
            state: st.state,
            pause: st.pause.clone(),
            counts,
            transfer,
            lastSyncAt: st.lastSyncAt,
            localHead: st.localHead.clone(),
            remoteHead: st.remoteHead.clone(),
            newRemoteCommits: st.newRemoteCommits,
            error: st.error.clone(),
            overreach: SyncOverreach { count: st.overreachCount, samples: st.overreachSamples.clone() },
            merges: SyncMerges { count: st.mergeCount, recent: st.recentMerges.clone() },
            handBackHint,
            worktrees,
        }
    }

    fn broadcast(&self) {
        self.streams.broadcast(Event::SyncStatus { status: Box::new(self.snapshot()) });
    }

    /// 发出 `sync.status`：距上次不足 250 ms 时合并为一次尾随发送（≤ 4 次/秒）。
    pub(crate) fn emit(self: &Arc<Self>) {
        let wait = {
            let mut st = self.st.lock();
            let elapsed = st.lastEmit.map(|t| t.elapsed());
            match elapsed {
                Some(e) if e < emitGap => {
                    if st.emitScheduled {
                        return;
                    }
                    st.emitScheduled = true;
                    Some(emitGap - e)
                }
                _ => {
                    st.lastEmit = Some(Instant::now());
                    None
                }
            }
        };
        match wait {
            None => self.broadcast(),
            Some(delay) => {
                let rt = self.clone();
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    handle.spawn(async move {
                        tokio::time::sleep(delay).await;
                        {
                            let mut st = rt.st.lock();
                            st.emitScheduled = false;
                            st.lastEmit = Some(Instant::now());
                        }
                        rt.broadcast();
                    });
                }
            }
        }
    }
}

pub(crate) fn changeKind(text: Option<&str>) -> SyncChangeKind {
    match text {
        Some("added") => SyncChangeKind::Added,
        Some("deleted") => SyncChangeKind::Deleted,
        _ => SyncChangeKind::Modified,
    }
}

pub(crate) fn kindText(kind: SyncChangeKind) -> &'static str {
    match kind {
        SyncChangeKind::Added => "added",
        SyncChangeKind::Modified => "modified",
        SyncChangeKind::Deleted => "deleted",
    }
}

/// 本机文件系统是否不区分大小写：写一个探针文件，再用另一种大小写访问。
pub(crate) fn probeCaseInsensitive(directory: &str) -> bool {
    let dir = std::path::Path::new(directory);
    if !dir.is_dir() {
        return cfg!(any(windows, target_os = "macos"));
    }
    let name = format!(".codaSync-case{}", uuid::Uuid::new_v4().simple());
    let probe = dir.join(&name);
    if std::fs::write(&probe, b"").is_err() {
        return cfg!(any(windows, target_os = "macos"));
    }
    let insensitive = dir.join(name.to_uppercase()).exists();
    let _ = std::fs::remove_file(&probe);
    insensitive
}
