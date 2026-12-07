//! 旁路记忆提取调度器（M4b）：单会话单飞、3 分钟空闲或满 6 回合触发、25 秒超时与 512 Token 输出上限，
//! 复用 `buildMemoryExtraction` + `prepareExtraction` + `applyExtractionWithVectors`（`ExtractionMode::Sidecar`）。

mod batch;

use super::{MemoryContext, MemoryScope, MemoryStore};
use crate::model::BoundModel;
use batch::BatchOutcome;
use chrono::{SecondsFormat, Utc};
use parking_lot::Mutex;
use serde::Serialize;
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};
use tokio::task::JoinHandle;

pub const sidecarIdleDelaySecs: u64 = 180;
pub const sidecarTurnThreshold: usize = 6;
pub const sidecarTimeoutSecs: u64 = 25;
pub const sidecarMaxOutputTokens: usize = 512;

const maxIssueChars: usize = 160;

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarStatus {
    pub lastIssue: Option<String>,
    pub lastIssueAt: Option<String>,
    pub lastSuccessAt: Option<String>,
}

pub struct SidecarTurnEnd {
    pub store: Arc<MemoryStore>,
    pub sessionKey: String,
    pub scopeKey: String,
    pub workspace: PathBuf,
    pub sessionRelDir: String,
    pub sessionFileName: String,
    pub leaseClient: String,
    pub context: MemoryContext,
    pub model: Arc<BoundModel>,
    pub prevLeaf: Option<String>,
    pub endLeaf: Option<String>,
    pub tainted: bool,
}

/// 判定给定记忆上下文是否属于旁路提取适用范围（非垂直隔离库、含可写作用域且不含群聊作用域）。
pub fn isEligibleContext(context: &MemoryContext) -> bool {
    !context.isolated
        && !context.write.is_empty()
        && !context.write.iter().any(|(s, _)| *s == MemoryScope::Room)
}

/// 提取游标按作用域批量清理时使用的主作用域键（优先 `MemoryScope::Agent`，无则回落 `"owner"`）。
pub fn primaryScopeKey(context: &MemoryContext) -> String {
    context
        .write
        .iter()
        .find(|(s, _)| *s == MemoryScope::Agent)
        .map(|(_, key)| key.clone())
        .unwrap_or_else(|| "owner".to_owned())
}

struct SidecarLatest {
    store: Arc<MemoryStore>,
    scopeKey: String,
    workspace: PathBuf,
    sessionRelDir: String,
    sessionFileName: String,
    leaseClient: String,
    context: MemoryContext,
    model: Arc<BoundModel>,
    endLeaf: Option<String>,
}

struct SidecarJob {
    store: Arc<MemoryStore>,
    sessionKey: String,
    scopeKey: String,
    workspace: PathBuf,
    sessionRelDir: String,
    sessionFileName: String,
    leaseClient: String,
    context: MemoryContext,
    model: Arc<BoundModel>,
    firstPrevLeaf: Option<String>,
    endLeaf: Option<String>,
}

struct TaintedAdvance {
    store: Arc<MemoryStore>,
    scopeKey: String,
    endLeaf: String,
}

#[derive(Default)]
struct SessionSlot {
    epoch: u64,
    scopeKey: Option<String>,
    running: bool,
    pendingTurns: usize,
    firstPrevLeaf: Option<String>,
    latest: Option<SidecarLatest>,
    taintedAdvance: Option<(TaintedAdvance, u64)>,
    timerSeq: u64,
    timerTask: Option<JoinHandle<()>>,
}

impl SessionSlot {
    fn isCompletelyIdle(&self) -> bool {
        !self.running
            && self.pendingTurns == 0
            && self.latest.is_none()
            && self.taintedAdvance.is_none()
            && self.timerTask.is_none()
    }
}

enum NextWork {
    Tainted {
        advance: TaintedAdvance,
        epoch: u64,
    },
    Batch {
        job: Box<SidecarJob>,
        epoch: u64,
    },
}

enum CursorWrite {
    Updated,
    Ignored,
    Failed(String),
}

struct SessionRunGuard {
    extractor: Arc<SidecarExtractor>,
    sessionKey: String,
    armed: bool,
}

impl SessionRunGuard {
    fn new(extractor: Arc<SidecarExtractor>, sessionKey: String) -> Self {
        Self {
            extractor,
            sessionKey,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for SessionRunGuard {
    fn drop(&mut self) {
        if self.armed {
            self.extractor.releaseAfterAbort(&self.sessionKey);
        }
    }
}

pub struct SidecarExtractor {
    sessions: Mutex<HashMap<String, SessionSlot>>,
    status: Mutex<SidecarStatus>,
}

impl Default for SidecarExtractor {
    fn default() -> Self {
        Self::new()
    }
}

impl SidecarExtractor {
    pub fn new() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            status: Mutex::new(SidecarStatus::default()),
        }
    }

    pub fn status(&self) -> SidecarStatus {
        self.status.lock().clone()
    }

    /// 清理最近一次失败或跳过提示（切换/关闭提取模型或清库时调用）。
    pub fn clearIssue(&self) {
        let mut status = self.status.lock();
        status.lastIssue = None;
        status.lastIssueAt = None;
    }

    /// 失效全部会话槽位并取消待触发延时（用于清空记忆库、关闭记忆/旁路或交接存储）。
    pub fn invalidateAll(&self) {
        let mut sessions = self.sessions.lock();
        for slot in sessions.values_mut() {
            invalidateSlotLocked(slot);
        }
        sessions.retain(|_, slot| slot.running);
    }

    /// 失效属于指定作用域集合的会话槽位并取消待触发延时（用于删除 Bot 会话或按作用域清理）。
    pub fn invalidateScopes(&self, scopes: &[String]) {
        if scopes.is_empty() {
            return;
        }
        let mut sessions = self.sessions.lock();
        for slot in sessions.values_mut() {
            if slot
                .scopeKey
                .as_deref()
                .is_some_and(|key| scopes.iter().any(|scope| scope == key))
            {
                invalidateSlotLocked(slot);
            }
        }
        sessions.retain(|_, slot| !slot.isCompletelyIdle());
    }

    /// 新回合开始时调用：取消该会话尚未触发的 3 分钟空闲延时（纯内存操作，零 I/O）。
    pub fn notifyTurnStarted(&self, sessionKey: &str) {
        let mut sessions = self.sessions.lock();
        if let Some(slot) = sessions.get_mut(sessionKey) {
            cancelTimer(slot);
            if slot.isCompletelyIdle() {
                sessions.remove(sessionKey);
            }
        }
    }

    /// 回合因异常或中断未登记时，若该会话此前仍有未提取回合，恢复 3 分钟空闲延时避免遗漏。
    pub(crate) fn resumeIdleTimerIfPending(self: &Arc<Self>, sessionKey: &str) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let mut sessions = self.sessions.lock();
        if let Some(slot) = sessions.get_mut(sessionKey)
            && !slot.running
            && slot.pendingTurns > 0
            && slot.latest.is_some()
            && slot.timerTask.is_none()
        {
            self.armTimerLocked(&runtime, sessionKey, slot);
        }
    }

    /// 主人交互回合结束时登记（同步非阻塞，不拖慢主回合）。
    pub fn registerTurn(self: &Arc<Self>, turn: SidecarTurnEnd) {
        let Ok(config) = turn.store.currentConfig() else {
            return;
        };
        if !config.enabled || config.extractorModel.is_none() {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };

        let sessionKey = turn.sessionKey;
        let immediateWork = {
            let mut sessions = self.sessions.lock();
            let slot = sessions.entry(sessionKey.clone()).or_default();
            slot.scopeKey = Some(turn.scopeKey.clone());

            if turn.tainted {
                slot.epoch = slot.epoch.wrapping_add(1);
                let taintedEpoch = slot.epoch;
                cancelTimer(slot);
                slot.pendingTurns = 0;
                slot.firstPrevLeaf = None;
                slot.latest = None;

                if let Some(endLeaf) = turn.endLeaf {
                    let advance = TaintedAdvance {
                        store: turn.store,
                        scopeKey: turn.scopeKey,
                        endLeaf,
                    };
                    if slot.running {
                        slot.taintedAdvance = Some((advance, taintedEpoch));
                        None
                    } else {
                        slot.running = true;
                        Some(NextWork::Tainted {
                            advance,
                            epoch: taintedEpoch,
                        })
                    }
                } else {
                    if slot.isCompletelyIdle() {
                        sessions.remove(&sessionKey);
                    }
                    None
                }
            } else {
                cancelTimer(slot);
                if slot.pendingTurns == 0 {
                    slot.firstPrevLeaf = turn.prevLeaf;
                }
                slot.pendingTurns = slot.pendingTurns.saturating_add(1);
                slot.latest = Some(SidecarLatest {
                    store: turn.store,
                    scopeKey: turn.scopeKey,
                    workspace: turn.workspace,
                    sessionRelDir: turn.sessionRelDir,
                    sessionFileName: turn.sessionFileName,
                    leaseClient: turn.leaseClient,
                    context: turn.context,
                    model: turn.model,
                    endLeaf: turn.endLeaf,
                });

                if slot.running {
                    None
                } else if slot.pendingTurns >= sidecarTurnThreshold {
                    if let Some(job) = takeBatchJob(&sessionKey, slot) {
                        let epoch = slot.epoch;
                        slot.running = true;
                        Some(NextWork::Batch {
                            job: Box::new(job),
                            epoch,
                        })
                    } else {
                        None
                    }
                } else {
                    self.armTimerLocked(&runtime, &sessionKey, slot);
                    None
                }
            }
        };

        if let Some(firstWork) = immediateWork {
            let extractor = self.clone();
            runtime.spawn(async move {
                extractor.runSessionLoop(sessionKey, firstWork).await;
            });
        }
    }

    fn armTimerLocked(
        self: &Arc<Self>,
        runtime: &tokio::runtime::Handle,
        sessionKey: &str,
        slot: &mut SessionSlot,
    ) {
        cancelTimer(slot);
        let seq = slot.timerSeq;
        let extractor = self.clone();
        let key = sessionKey.to_owned();
        slot.timerTask = Some(runtime.spawn(async move {
            tokio::time::sleep(Duration::from_secs(sidecarIdleDelaySecs)).await;
            let firstWork = {
                let mut sessions = extractor.sessions.lock();
                let Some(slot) = sessions.get_mut(&key) else {
                    return;
                };
                if slot.timerSeq != seq || slot.running {
                    return;
                }
                slot.timerTask = None;
                if let Some((advance, epoch)) = slot.taintedAdvance.take() {
                    slot.running = true;
                    NextWork::Tainted { advance, epoch }
                } else if slot.pendingTurns > 0
                    && let Some(job) = takeBatchJob(&key, slot)
                {
                    let epoch = slot.epoch;
                    slot.running = true;
                    NextWork::Batch {
                        job: Box::new(job),
                        epoch,
                    }
                } else {
                    if slot.isCompletelyIdle() {
                        sessions.remove(&key);
                    }
                    return;
                }
            };
            extractor.runSessionLoop(key, firstWork).await;
        }));
    }

    async fn runSessionLoop(self: Arc<Self>, sessionKey: String, firstWork: NextWork) {
        let mut guard = SessionRunGuard::new(self.clone(), sessionKey.clone());
        let mut current = firstWork;
        loop {
            match current {
                NextWork::Tainted { advance, epoch } => {
                    self.executeTaintedAdvance(&sessionKey, advance, epoch)
                        .await;
                }
                NextWork::Batch { job, epoch } => {
                    self.executeBatch(*job, epoch).await;
                }
            }
            match self.takeNextOrFinish(&sessionKey, &mut guard) {
                Some(next) => current = next,
                None => return,
            }
        }
    }

    fn takeNextOrFinish(
        self: &Arc<Self>,
        sessionKey: &str,
        guard: &mut SessionRunGuard,
    ) -> Option<NextWork> {
        let mut sessions = self.sessions.lock();
        let Some(slot) = sessions.get_mut(sessionKey) else {
            guard.disarm();
            return None;
        };
        if let Some((advance, epoch)) = slot.taintedAdvance.take() {
            return Some(NextWork::Tainted { advance, epoch });
        }
        if slot.pendingTurns >= sidecarTurnThreshold
            && let Some(job) = takeBatchJob(sessionKey, slot)
        {
            cancelTimer(slot);
            let epoch = slot.epoch;
            return Some(NextWork::Batch {
                job: Box::new(job),
                epoch,
            });
        }
        slot.running = false;
        if slot.pendingTurns > 0 && slot.latest.is_some() {
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                self.armTimerLocked(&runtime, sessionKey, slot);
            }
        } else if slot.isCompletelyIdle() {
            sessions.remove(sessionKey);
        }
        guard.disarm();
        None
    }

    fn releaseAfterAbort(self: &Arc<Self>, sessionKey: &str) {
        let runtime = tokio::runtime::Handle::try_current().ok();
        let nextWork = {
            let mut sessions = self.sessions.lock();
            let Some(slot) = sessions.get_mut(sessionKey) else {
                return;
            };
            slot.running = false;
            if let Some(ref rt) = runtime {
                if let Some((advance, epoch)) = slot.taintedAdvance.take() {
                    slot.running = true;
                    Some(NextWork::Tainted { advance, epoch })
                } else if slot.pendingTurns >= sidecarTurnThreshold
                    && let Some(job) = takeBatchJob(sessionKey, slot)
                {
                    cancelTimer(slot);
                    let epoch = slot.epoch;
                    slot.running = true;
                    Some(NextWork::Batch {
                        job: Box::new(job),
                        epoch,
                    })
                } else {
                    if slot.pendingTurns > 0 && slot.latest.is_some() {
                        self.armTimerLocked(rt, sessionKey, slot);
                    } else if slot.isCompletelyIdle() {
                        sessions.remove(sessionKey);
                    }
                    None
                }
            } else {
                if slot.isCompletelyIdle() {
                    sessions.remove(sessionKey);
                }
                None
            }
        };
        if let (Some(rt), Some(work)) = (runtime, nextWork) {
            let extractor = self.clone();
            let key = sessionKey.to_owned();
            rt.spawn(async move {
                extractor.runSessionLoop(key, work).await;
            });
        }
    }

    fn isEpochCurrent(&self, sessionKey: &str, expectedEpoch: u64) -> bool {
        self.sessions
            .lock()
            .get(sessionKey)
            .is_some_and(|slot| slot.epoch == expectedEpoch)
    }

    fn recordSuccess(&self) {
        let mut status = self.status.lock();
        status.lastIssue = None;
        status.lastIssueAt = None;
        status.lastSuccessAt = Some(nowIso());
    }

    fn recordIssue(&self, message: impl Into<String>) {
        let mut status = self.status.lock();
        status.lastIssue = Some(message.into());
        status.lastIssueAt = Some(nowIso());
    }

    async fn writeCursorGuarded(
        self: &Arc<Self>,
        store: Arc<MemoryStore>,
        sessionKey: String,
        scopeKey: String,
        leaf: String,
        expectedEpoch: u64,
    ) -> CursorWrite {
        let extractor = self.clone();
        match tokio::task::spawn_blocking(move || {
            let checkKey = sessionKey.clone();
            store.setExtractionCursorGuarded(&sessionKey, &scopeKey, &leaf, move || {
                extractor.isEpochCurrent(&checkKey, expectedEpoch)
            })
        })
        .await
        {
            Ok(Ok(true)) => CursorWrite::Updated,
            Ok(Ok(false)) => CursorWrite::Ignored,
            Ok(Err(err)) if err.status == 503 => CursorWrite::Ignored,
            Ok(Err(err)) => CursorWrite::Failed(conciseError(&err.message)),
            Err(err) => CursorWrite::Failed(conciseError(&err.to_string())),
        }
    }

    async fn executeTaintedAdvance(
        self: &Arc<Self>,
        sessionKey: &str,
        tainted: TaintedAdvance,
        taintedEpoch: u64,
    ) {
        if !self.isEpochCurrent(sessionKey, taintedEpoch) {
            return;
        }
        if let CursorWrite::Failed(msg) = self
            .writeCursorGuarded(
                tainted.store,
                sessionKey.to_owned(),
                tainted.scopeKey,
                tainted.endLeaf,
                taintedEpoch,
            )
            .await
        {
            self.recordIssue(format!("旁路游标推进失败：{msg}"));
        }
    }

    async fn executeBatch(self: &Arc<Self>, job: SidecarJob, batchEpoch: u64) {
        let sessionKey = job.sessionKey.clone();
        match self.runBatch(job, batchEpoch).await {
            BatchOutcome::Silent => (),
            BatchOutcome::Success => {
                if self.isEpochCurrent(&sessionKey, batchEpoch) {
                    self.recordSuccess();
                }
            }
            BatchOutcome::Issue(message) => {
                if self.isEpochCurrent(&sessionKey, batchEpoch) {
                    self.recordIssue(message);
                }
            }
        }
    }
}

fn invalidateSlotLocked(slot: &mut SessionSlot) {
    slot.epoch = slot.epoch.wrapping_add(1);
    cancelTimer(slot);
    slot.pendingTurns = 0;
    slot.firstPrevLeaf = None;
    slot.latest = None;
    slot.taintedAdvance = None;
}

fn cancelTimer(slot: &mut SessionSlot) {
    if let Some(timer) = slot.timerTask.take() {
        timer.abort();
    }
    slot.timerSeq = slot.timerSeq.wrapping_add(1);
}

fn takeBatchJob(sessionKey: &str, slot: &mut SessionSlot) -> Option<SidecarJob> {
    let latest = slot.latest.take()?;
    let firstPrevLeaf = slot.firstPrevLeaf.take();
    slot.pendingTurns = 0;
    Some(SidecarJob {
        store: latest.store,
        sessionKey: sessionKey.to_owned(),
        scopeKey: latest.scopeKey,
        workspace: latest.workspace,
        sessionRelDir: latest.sessionRelDir,
        sessionFileName: latest.sessionFileName,
        leaseClient: latest.leaseClient,
        context: latest.context,
        model: latest.model,
        firstPrevLeaf,
        endLeaf: latest.endLeaf,
    })
}

fn nowIso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn conciseError(raw: &str) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    let mut prevSpace = false;
    for ch in raw.trim().chars() {
        if ch.is_whitespace() {
            if !prevSpace {
                out.push(' ');
                count += 1;
                prevSpace = true;
            }
        } else {
            out.push(ch);
            count += 1;
            prevSpace = false;
        }
        if count >= maxIssueChars {
            out.push('…');
            break;
        }
    }
    if out.is_empty() {
        "未知错误".to_owned()
    } else {
        out
    }
}
