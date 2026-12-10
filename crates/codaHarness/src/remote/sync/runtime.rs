//! 单个绑定的运行时：状态机、脏路径集合、待同步的远端改动、状态快照与 `sync.status` 节流事件（每绑定 ≤ 4 次/秒）。

use super::super::api::Event;
use super::super::stream::StreamRegistry;
use super::super::syncApi::*;
use super::db::Db;
use super::pack::Progress;
use super::remoteWatch::WatchMode;
use super::rules::{RuleSet, TrustGate};
use coda_core::lease::SyncBindingLock;
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashSet};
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

/// 检测到、还没同步到本机的一项远端改动（大小为远端文件大小）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Incoming {
    Added(u64),
    Modified(u64),
    Deleted,
    /// 本机也改过：同步时先三方合并，合并不了进冲突。`listed` 为真表示本机这一侧早已在库里登记为待推回；
    /// 否则它不入库，由待推回计数与清单从这里并入（合并结果随推回发往远端）。
    Both { listed: bool },
}

/// 状态里列出的样本路径数。
const incomingSamples: usize = 20;

pub(crate) struct TransferInfo {
    pub direction: SyncDirection,
    pub files: u32,
    pub bytes: u64,
    pub progress: Arc<Progress>,
    pub started: Instant,
}

/// 保证传输进度指示在正常结束、出错、超时或 future 被取消丢弃时必定清空并通知界面。
pub(crate) struct TransferGuard<'a>(&'a Arc<Runtime>);

impl<'a> TransferGuard<'a> {
    pub(crate) fn start(rt: &'a Arc<Runtime>, info: TransferInfo) -> Self {
        rt.st.lock().transfer = Some(info);
        rt.emit();
        Self(rt)
    }
}

impl Drop for TransferGuard<'_> {
    fn drop(&mut self) {
        let cleared = self.0.st.lock().transfer.take().is_some();
        if cleared {
            self.0.emit();
        }
    }
}

/// 待审条目的版本标记：涵盖审阅类型、基准摘要、单调时间戳与落盘元数据，确认请求据此绑定展示过的版本。
pub(crate) fn reviewVersion(row: &super::db::FileRow) -> String {
    format!(
        "{}:{}:{}:{}:{}",
        row.reviewKind.as_deref().unwrap_or(""),
        row.baseSha.as_deref().unwrap_or(""),
        row.reviewAt.unwrap_or(0),
        row.localMtime.unwrap_or(0),
        row.localSize.unwrap_or(0)
    )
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
    /// 分支切换后的一次性偏好（`PreferRemote` / `PreferLocal`）。
    pub prefer: Option<SyncSide>,
    pub mode: Option<WatchMode>,
    pub lastHeadCheck: Option<Instant>,
    /// 主人手动停止（未持锁；持久化在状态库，重启与重连后保持）。
    pub userPaused: bool,
    pub handoffBusy: bool,
    /// 熔断暂停时被搁置的批次（用于「撤销本批」）。
    pub heldBatch: Vec<super::cycle::Held>,
    pub lastEmit: Option<Instant>,
    pub emitScheduled: bool,
    /// 自动合并计数与最近记录。
    pub mergeCount: u32,
    pub recentMerges: Vec<SyncMergeEntry>,
    /// 检测到、还没同步到本机的远端改动（按路径；每轮检测按覆盖范围刷新）。
    pub incoming: BTreeMap<String, Incoming>,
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
                prefer: None,
                mode: None,
                lastHeadCheck: None,
                userPaused: false,
                handoffBusy: false,
                heldBatch: Vec::new(),
                lastEmit: None,
                emitScheduled: false,
                mergeCount: 0,
                recentMerges: Vec::new(),
                incoming: BTreeMap::new(),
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

    /// 用一轮检测的结果刷新待同步的远端改动：先清掉 `coverage` 范围内的旧记录（空串表示整树），再记下本轮发现的。
    pub(crate) fn noteIncoming(&self, coverage: &[String], found: Vec<(String, Incoming)>) {
        let mut st = self.st.lock();
        if coverage.iter().any(String::is_empty) {
            st.incoming.clear();
        } else if !coverage.is_empty() {
            st.incoming.retain(|rel, _| !super::classify::covered(coverage, rel));
        }
        st.incoming.extend(found);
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
            .map(|r| {
                let version = reviewVersion(&r);
                SyncReviewItem {
                    relPath: r.relPath,
                    category: if r.reviewCategory.as_deref() == Some("agent") { SyncReviewCategory::Agent } else { SyncReviewCategory::Exec },
                    kind: changeKind(r.reviewKind.as_deref()),
                    at: r.reviewAt.unwrap_or(0),
                    version,
                    committed: None,
                }
            })
            .collect();
        *self.reviews.lock() = list;
    }

    pub(crate) fn snapshot(&self) -> SyncStatus {
        let binding = self.binding();
        let mut counts = SyncCounts {
            tracked: self.db.count("WHERE remoteMtime IS NOT NULL"),
            pendingPush: self.db.count("WHERE pushState<>'none'"),
            pendingReview: self.db.count("WHERE reviewState='pending'"),
            conflicts: self.db.count("WHERE conflictState<>'none'"),
            incoming: 0,
        };
        let st = self.st.lock();
        counts.incoming = st.incoming.len() as u32;
        counts.pendingPush += st.incoming.values().filter(|kind| matches!(kind, Incoming::Both { listed: false })).count() as u32;
        let transfer = st.transfer.as_ref().map(|t| {
            let done = t.progress.doneBytes.load(Ordering::Relaxed).min(t.bytes.max(1));
            let secs = t.started.elapsed().as_secs_f64().max(0.001);
            let rate = (done as f64 / secs) as u64;
            let etaMs = (rate > 0 && t.bytes > done).then(|| ((t.bytes - done) as f64 / rate as f64 * 1000.0) as u64);
            SyncTransfer { direction: t.direction, files: t.files, bytes: t.bytes, doneBytes: done, rateBps: rate, etaMs }
        });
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
            incoming: incomingSummary(&st.incoming),
            merges: SyncMerges { count: st.mergeCount, recent: st.recentMerges.clone() },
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

fn incomingSummary(items: &BTreeMap<String, Incoming>) -> SyncIncoming {
    let mut out = SyncIncoming::default();
    for (rel, item) in items {
        match *item {
            Incoming::Added(bytes) => (out.added, out.bytes) = (out.added + 1, out.bytes + bytes),
            Incoming::Modified(bytes) => (out.modified, out.bytes) = (out.modified + 1, out.bytes + bytes),
            Incoming::Deleted => out.deleted += 1,
            Incoming::Both { .. } => out.both += 1,
        }
        if out.samples.len() < incomingSamples {
            out.samples.push(rel.clone());
        }
    }
    out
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
