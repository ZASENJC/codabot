//! 单个绑定的运行时：状态机、状态快照与 `sync.status` 节流事件（每绑定 ≤ 4 次/秒）。

use super::super::api::Event;
use super::super::link::Cancel;
use super::super::stream::StreamRegistry;
use super::super::syncApi::*;
use super::db::Db;
use super::pack::Progress;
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

/// 待审条目的版本标记：只取审阅类型与单调时间戳（远端每次写入都会推进），确认请求据此绑定展示过的版本。
/// 不含本机 mtime / 大小：本机编辑器保存、格式化或切分支碰到文件时后台检测会改写它们，带上就会让已展示的卡片永远确认不了。
pub(crate) fn reviewVersion(row: &super::db::FileRow) -> String {
    format!("{}:{}", row.reviewKind.as_deref().unwrap_or(""), row.reviewAt.unwrap_or(0))
}

pub(crate) struct RtState {
    pub state: SyncState,
    pub pause: Option<SyncPause>,
    pub error: Option<String>,
    pub transfer: Option<TransferInfo>,
    pub lastSyncAt: Option<i64>,
    pub localHead: Option<GitHead>,
    pub remoteHead: Option<GitHead>,
    /// 两端按 Git 比较的结果（后台检测刷新）。
    pub git: SyncGit,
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
    /// 远端仓库的工作树（随 `HEAD` 检查刷新）与当前工作树的真实路径（`pwd -P`）。
    pub worktrees: Vec<super::worktree::RemoteWorktree>,
    pub remoteReal: Option<String>,
    /// 已见过的工作树路径（持久化在状态库）；`None` 表示还没列出过，第一次列出的全部视为已见。
    pub knownWorktrees: Option<HashSet<String>>,
    /// 本机扫描遇到的嵌套仓库或工作树（相对路径，gitignore 模式）。
    pub nestedLocal: Vec<String>,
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
    /// 下一次检测连同未提交的改动数一起查。
    pub recheck: Mutex<bool>,
    /// 当前联调的停止标记，直接同步在落盘批次之间查看。
    pub directStop: Mutex<Option<Cancel>>,
    pub lock: Mutex<Option<SyncBindingLock>>,
    pub tasks: Mutex<Vec<JoinHandle<()>>>,
    pub reviews: Mutex<Vec<SyncReviewItem>>,
    /// 本机规则（联调期间由直接同步的扫描刷新），供联调判断文件是否参与同步。
    pub rules: Mutex<Option<Arc<RuleSet>>>,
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
                git: SyncGit::default(),
                userPaused: false,
                handoffBusy: false,
                heldBatch: Vec::new(),
                lastEmit: None,
                emitScheduled: false,
                mergeCount: 0,
                recentMerges: Vec::new(),
                worktrees: Vec::new(),
                remoteReal: None,
                knownWorktrees: None,
                nestedLocal: Vec::new(),
            }),
            op: tokio::sync::Mutex::new(()),
            wake: Notify::new(),
            recheck: Mutex::new(true),
            directStop: Mutex::new(None),
            lock: Mutex::new(None),
            tasks: Mutex::new(Vec::new()),
            reviews: Mutex::new(Vec::new()),
            rules: Mutex::new(None),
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

    /// 暂停（联调中的熔断、冲突需关注等）：保存原因并持久化。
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

    /// 让后台尽快检测一次（含未提交的改动数）。
    pub(crate) fn requestCheck(&self) {
        *self.recheck.lock() = true;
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
        let counts = SyncCounts {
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
            git: st.git.clone(),
            error: st.error.clone(),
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
