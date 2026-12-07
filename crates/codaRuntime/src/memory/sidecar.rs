//! 旁路记忆提取调度器（M4b）：单会话单飞、3 分钟空闲或满 6 回合触发、25 秒超时与 512 Token 输出上限，
//! 复用 `buildMemoryExtraction` + `prepareExtraction` + `applyExtractionWithVectors`（`ExtractionMode::Sidecar`）。

use super::{
    ExtractionMode, ExtractionOutcome, MemoryContext, MemoryExtraction, MemoryScope, MemoryStore,
    SkipReason, jsLength, jsTrim, secret, slice, vector,
};
use crate::{
    history::HistoryDirectory,
    model::BoundModel,
    policy::{BotPolicy, MemoryCandidate, PolicyInput, PolicyOutput},
};
use chrono::{SecondsFormat, Utc};
use coda_kernel::{
    KernelError,
    embedded::{
        Block, CancellationToken, Content, Message, ModelRequest, ModelSettings, ModelTransport,
        RequestPurpose,
    },
};
use coda_plugin_host::Cancellation;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use tokio::task::JoinHandle;
use uuid::Uuid;

pub const sidecarIdleDelaySecs: u64 = 180;
pub const sidecarTurnThreshold: usize = 6;
pub const sidecarTimeoutSecs: u64 = 25;
pub const sidecarMaxOutputTokens: usize = 512;

const probeEmbedTimeoutSecs: u64 = 6;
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

enum BatchOutcome {
    Silent,
    Success,
    Issue(String),
}

enum SliceReadError {
    NotFound,
    Other(String),
}

impl SliceReadError {
    fn fromKernel(error: KernelError) -> Self {
        if error.0 == "ENOENT" {
            Self::NotFound
        } else {
            Self::Other(error.0.to_owned())
        }
    }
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

    async fn executeTaintedAdvance(
        self: &Arc<Self>,
        sessionKey: &str,
        tainted: TaintedAdvance,
        taintedEpoch: u64,
    ) {
        if !self.isEpochCurrent(sessionKey, taintedEpoch) {
            return;
        }
        let extractor = self.clone();
        let key = sessionKey.to_owned();
        let res = tokio::task::spawn_blocking(move || {
            let checkKey = key.clone();
            tainted.store.setExtractionCursorGuarded(
                &key,
                &tainted.scopeKey,
                &tainted.endLeaf,
                move || extractor.isEpochCurrent(&checkKey, taintedEpoch),
            )
        })
        .await;
        match res {
            Ok(Ok(_)) => (),
            Ok(Err(err)) if err.status == 503 => (),
            Ok(Err(err)) => {
                self.recordIssue(format!("旁路游标推进失败：{}", conciseError(&err.message)));
            }
            Err(err) => {
                self.recordIssue(format!(
                    "旁路游标推进失败：{}",
                    conciseError(&err.to_string())
                ));
            }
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

    async fn runBatch(self: &Arc<Self>, job: SidecarJob, batchEpoch: u64) -> BatchOutcome {
        // 重查当前配置：记忆关闭或已清空提取模型时静默结束，不碰游标。
        let config = match job.store.currentConfig() {
            Ok(cfg) => cfg,
            Err(_) => return BatchOutcome::Silent,
        };
        let Some(extId) = config.extractorModel.filter(|_| config.enabled) else {
            return BatchOutcome::Silent;
        };
        if !self.isEpochCurrent(&job.sessionKey, batchEpoch) {
            return BatchOutcome::Silent;
        }

        // 多端与离线模型边界（§4.4.4）：跳过且不推游标。
        if extId.starts_with("custom:") && !job.model.isLocalOwner() {
            return BatchOutcome::Issue("接力会话不能使用本机自定义提取模型，已跳过".to_owned());
        }
        if !extId.starts_with("custom:") && job.model.isCustom() {
            return BatchOutcome::Issue("离线模型会话不做旁路提取，已跳过".to_owned());
        }

        // 先读游标与会话文件，确认文件存在后再决定是否持久化首次启用锚点，防止已删会话游标复活。
        let cursor = match tokio::task::spawn_blocking({
            let store = job.store.clone();
            let sessionKey = job.sessionKey.clone();
            move || store.getExtractionCursor(&sessionKey)
        })
        .await
        {
            Ok(Ok(value)) => value,
            Ok(Err(err)) if err.status == 503 => return BatchOutcome::Silent,
            Ok(Err(err)) => {
                return BatchOutcome::Issue(format!(
                    "旁路读取游标失败：{}",
                    conciseError(&err.message)
                ));
            }
            Err(err) => {
                return BatchOutcome::Issue(format!(
                    "旁路读取游标失败：{}",
                    conciseError(&err.to_string())
                ));
            }
        };

        let effectiveCursor = cursor.clone().or_else(|| job.firstPrevLeaf.clone());

        // 只读读取会话文件并构建切片（锚定本批已结束回合的 endLeaf，避免吞入并发进行中的新回合）。
        let sliceOutcome = match tokio::task::spawn_blocking({
            let workspace = job.workspace.clone();
            let relDir = job.sessionRelDir.clone();
            let fileName = job.sessionFileName.clone();
            let leaseClient = job.leaseClient.clone();
            let targetLeaf = job.endLeaf.clone();
            move || -> Result<Option<slice::SliceOutcome>, SliceReadError> {
                let wsStr = workspace
                    .to_str()
                    .ok_or_else(|| SliceReadError::Other("无效工作区路径".to_owned()))?;
                let dir = HistoryDirectory::open(wsStr, &relDir, &leaseClient)
                    .map_err(SliceReadError::fromKernel)?;
                let view = dir.read(&fileName).map_err(SliceReadError::fromKernel)?;
                let branch = match targetLeaf.as_deref() {
                    Some(leaf) => match view.work.branch(Some(leaf)) {
                        Ok(rows) => rows,
                        Err(_) => view
                            .work
                            .branch(view.work.lastLeaf())
                            .map_err(SliceReadError::fromKernel)?,
                    },
                    None => view
                        .work
                        .branch(view.work.lastLeaf())
                        .map_err(SliceReadError::fromKernel)?,
                };
                Ok(slice::buildSidecarSlice(&branch, effectiveCursor.as_deref()))
            }
        })
        .await
        {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(SliceReadError::NotFound)) => return BatchOutcome::Silent,
            Ok(Err(SliceReadError::Other(msg))) => {
                return BatchOutcome::Issue(format!("旁路读取会话失败：{}", conciseError(&msg)));
            }
            Err(err) => {
                return BatchOutcome::Issue(format!(
                    "旁路读取会话失败：{}",
                    conciseError(&err.to_string())
                ));
            }
        };

        let (anchor, sliceText, endLeaf) = match sliceOutcome {
            None => return BatchOutcome::Silent,
            Some(slice::SliceOutcome::CursorReset { currentLeaf }) => {
                return self.advanceCursorOnly(&job, batchEpoch, currentLeaf).await;
            }
            Some(slice::SliceOutcome::NoOp { endLeaf }) => {
                return self.advanceCursorOnly(&job, batchEpoch, endLeaf).await;
            }
            Some(slice::SliceOutcome::Ready {
                anchor,
                slice,
                endLeaf,
            }) => (anchor, slice, endLeaf),
        };

        if !self.isEpochCurrent(&job.sessionKey, batchEpoch) {
            return BatchOutcome::Silent;
        }

        let combined = if anchor.is_empty() {
            sliceText.clone()
        } else {
            format!("前文锚点（仅供参考，勿重复提取）：\n{anchor}\n\n待提取对话切片：\n{sliceText}")
        };

        // 预检工作区写租约（已失效则提前短路免耗模型 Token；落盘阶段仍保留锁内二次校验）并准备候选快照。
        let snapshot = match tokio::task::spawn_blocking({
            let store = job.store.clone();
            let context = job.context.clone();
            let query = sliceText;
            move || -> Result<Option<MemoryExtraction>, Result<SkipReason, super::MemoryError>> {
                if let Some(ref target) = context.archiveTarget
                    && target.requiresWorkspaceLease()
                    && target.assertWriteLease().is_err()
                {
                    return Err(Ok(SkipReason::LeaseLost));
                }
                store
                    .prepareExtraction(&context, &query, ExtractionMode::Sidecar)
                    .map_err(Err)
            }
        })
        .await
        {
            Ok(Ok(Some(snapshot))) => snapshot,
            Ok(Ok(None)) => return BatchOutcome::Silent,
            Ok(Err(Ok(reason))) => {
                return BatchOutcome::Issue(format!("旁路提取已跳过：{}", reason.label()));
            }
            Ok(Err(Err(err))) if err.status == 503 => return BatchOutcome::Silent,
            Ok(Err(Err(err))) => {
                return BatchOutcome::Issue(format!(
                    "旁路准备候选失败：{}",
                    conciseError(&err.message)
                ));
            }
            Err(err) => {
                return BatchOutcome::Issue(format!(
                    "旁路准备候选失败：{}",
                    conciseError(&err.to_string())
                ));
            }
        };

        // 首次启用且文件存在、租约有效、进入模型提取前，锚定 prevLeaf 防失败重试时回扫历史。
        if cursor.is_none()
            && let Some(ref prev) = job.firstPrevLeaf
        {
            let extractor = self.clone();
            let store = job.store.clone();
            let sessionKey = job.sessionKey.clone();
            let scopeKey = job.scopeKey.clone();
            let prevLeaf = prev.clone();
            match tokio::task::spawn_blocking(move || {
                let checkKey = sessionKey.clone();
                store.setExtractionCursorGuarded(&sessionKey, &scopeKey, &prevLeaf, move || {
                    extractor.isEpochCurrent(&checkKey, batchEpoch)
                })
            })
            .await
            {
                Ok(Ok(true)) => (),
                Ok(Ok(false)) => return BatchOutcome::Silent,
                Ok(Err(err)) if err.status == 503 => return BatchOutcome::Silent,
                Ok(Err(err)) => {
                    return BatchOutcome::Issue(format!(
                        "旁路初始化游标失败：{}",
                        conciseError(&err.message)
                    ));
                }
                Err(err) => {
                    return BatchOutcome::Issue(format!(
                        "旁路初始化游标失败：{}",
                        conciseError(&err.to_string())
                    ));
                }
            }
        }

        let cancel = CancellationToken::new();
        let future = self.extractAndApply(
            &job,
            batchEpoch,
            &extId,
            combined,
            snapshot,
            endLeaf,
            &cancel,
        );
        match tokio::time::timeout(Duration::from_secs(sidecarTimeoutSecs), future).await {
            Ok(outcome) => outcome,
            Err(_) => {
                cancel.cancel();
                BatchOutcome::Issue(format!("旁路提取超时（{sidecarTimeoutSecs} 秒）"))
            }
        }
    }

    async fn advanceCursorOnly(
        self: &Arc<Self>,
        job: &SidecarJob,
        batchEpoch: u64,
        leaf: String,
    ) -> BatchOutcome {
        if !self.isEpochCurrent(&job.sessionKey, batchEpoch) {
            return BatchOutcome::Silent;
        }
        let extractor = self.clone();
        match tokio::task::spawn_blocking({
            let store = job.store.clone();
            let sessionKey = job.sessionKey.clone();
            let scopeKey = job.scopeKey.clone();
            move || {
                let checkKey = sessionKey.clone();
                store.setExtractionCursorGuarded(&sessionKey, &scopeKey, &leaf, move || {
                    extractor.isEpochCurrent(&checkKey, batchEpoch)
                })
            }
        })
        .await
        {
            Ok(Ok(_)) => BatchOutcome::Silent,
            Ok(Err(err)) if err.status == 503 => BatchOutcome::Silent,
            Ok(Err(err)) => BatchOutcome::Issue(format!(
                "旁路推进游标失败：{}",
                conciseError(&err.message)
            )),
            Err(err) => BatchOutcome::Issue(format!(
                "旁路推进游标失败：{}",
                conciseError(&err.to_string())
            )),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn extractAndApply(
        self: &Arc<Self>,
        job: &SidecarJob,
        batchEpoch: u64,
        extId: &str,
        combined: String,
        snapshot: MemoryExtraction,
        endLeaf: String,
        cancel: &CancellationToken,
    ) -> BatchOutcome {
        let activeModel = match job.model.rebind(extId, cancel).await {
            Ok(model) => Arc::new(model),
            Err(err) => {
                return BatchOutcome::Issue(format!(
                    "旁路绑定提取模型失败：{}",
                    conciseError(&err.to_string())
                ));
            }
        };

        let policy = match tokio::task::spawn_blocking(BotPolicy::start).await {
            Ok(Ok(policy)) => Arc::new(policy),
            Ok(Err(err)) => {
                return BatchOutcome::Issue(format!(
                    "旁路启动策略引擎失败：{}",
                    conciseError(&err.to_string())
                ));
            }
            Err(err) => {
                return BatchOutcome::Issue(format!(
                    "旁路启动策略引擎失败：{}",
                    conciseError(&err.to_string())
                ));
            }
        };

        let existing: Vec<MemoryCandidate> = match snapshot
            .candidates()
            .iter()
            .cloned()
            .map(serde_json::from_value)
            .collect()
        {
            Ok(list) => list,
            Err(err) => {
                return BatchOutcome::Issue(format!(
                    "旁路构造候选列表失败：{}",
                    conciseError(&err.to_string())
                ));
            }
        };

        let buildInput = PolicyInput::BuildMemoryExtraction {
            summary: combined,
            scopes: snapshot.scopeMeanings(),
            existing,
            restricted: true,
            slice: true,
        };
        let prompt = match tokio::task::spawn_blocking({
            let policy = policy.clone();
            move || policy.callBot(buildInput, Cancellation::new())
        })
        .await
        {
            Ok(Ok(PolicyOutput::BuildMemoryExtraction(pair))) => pair,
            Ok(Ok(_)) => return BatchOutcome::Issue("旁路策略未返回提取提示词".to_owned()),
            Ok(Err(err)) => {
                return BatchOutcome::Issue(format!(
                    "旁路构造提示词失败：{}",
                    conciseError(&err.to_string())
                ));
            }
            Err(err) => {
                return BatchOutcome::Issue(format!(
                    "旁路构造提示词失败：{}",
                    conciseError(&err.to_string())
                ));
            }
        };

        // 向量调用始终锚定原会话句柄，避免提取模型切到 custom: 时丢失原账号快照。
        let embedder = match job.model.embedding(&job.store).await {
            Ok(emb) => emb,
            Err(err) if err.status == 503 => return BatchOutcome::Silent,
            Err(_) => None,
        };

        let maxTokens = activeModel
            .description()
            .maxOutputTokens
            .min(sidecarMaxOutputTokens);
        let request = ModelRequest {
            purpose: RequestPurpose::Generation,
            session_id: Uuid::new_v4().to_string(),
            run_id: Some(Uuid::new_v4().to_string()),
            model: activeModel.selectedModel(),
            settings: ModelSettings {
                thinking_level: None,
                context_window: None,
                max_output_tokens: Some(maxTokens),
            },
            system_prompt: prompt.systemPrompt,
            messages: vec![Message::User {
                content: vec![Content::Text {
                    text: prompt.prompt,
                }],
            }],
            tools: vec![],
        };

        if let Err(err) = activeModel.preflight(&request) {
            return BatchOutcome::Issue(format!(
                "旁路模型预检失败：{}",
                conciseError(&err.to_string())
            ));
        }

        if !self.isEpochCurrent(&job.sessionKey, batchEpoch) {
            return BatchOutcome::Silent;
        }

        let reply = match activeModel
            .complete(&request, &|_| Ok(()), cancel.clone())
            .await
        {
            Ok(reply) => reply,
            Err(err) => {
                return BatchOutcome::Issue(format!(
                    "旁路提取模型调用失败：{}",
                    conciseError(&err.to_string())
                ));
            }
        };

        let rawText = reply
            .blocks
            .into_iter()
            .filter_map(|block| {
                if let Block::Text { text } = block {
                    Some(text)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("\n");

        let stripped = match tokio::task::spawn_blocking({
            let policy = policy.clone();
            move || {
                policy.callBot(
                    PolicyInput::StripThinkingChain { text: rawText },
                    Cancellation::new(),
                )
            }
        })
        .await
        {
            Ok(Ok(PolicyOutput::StripThinkingChain(text))) => text,
            Ok(Ok(_)) => return BatchOutcome::Issue("旁路策略未返回正文".to_owned()),
            Ok(Err(err)) => {
                return BatchOutcome::Issue(format!(
                    "旁路清理回复失败：{}",
                    conciseError(&err.to_string())
                ));
            }
            Err(err) => {
                return BatchOutcome::Issue(format!(
                    "旁路清理回复失败：{}",
                    conciseError(&err.to_string())
                ));
            }
        };

        if !hasValidExtractionJson(&stripped) {
            return BatchOutcome::Issue("旁路提取模型返回格式无效（非 JSON）".to_owned());
        }

        let ops = match tokio::task::spawn_blocking({
            let policy = policy.clone();
            move || {
                policy.callBot(
                    PolicyInput::ParseMemoryExtraction { text: stripped },
                    Cancellation::new(),
                )
            }
        })
        .await
        {
            Ok(Ok(PolicyOutput::ParseMemoryExtraction(ops))) => ops,
            Ok(Ok(_)) => return BatchOutcome::Issue("旁路策略未返回操作列表".to_owned()),
            Ok(Err(err)) => {
                return BatchOutcome::Issue(format!(
                    "旁路解析操作失败：{}",
                    conciseError(&err.to_string())
                ));
            }
            Err(err) => {
                return BatchOutcome::Issue(format!(
                    "旁路解析操作失败：{}",
                    conciseError(&err.to_string())
                ));
            }
        };
        drop(policy);

        let opsValue = match serde_json::to_value(&ops) {
            Ok(value) => value,
            Err(err) => {
                return BatchOutcome::Issue(format!(
                    "旁路序列化操作失败：{}",
                    conciseError(&err.to_string())
                ));
            }
        };

        if !self.isEpochCurrent(&job.sessionKey, batchEpoch) {
            return BatchOutcome::Silent;
        }

        // 锁外计算非密钥 add 条目的新颖度探测向量（失败时优雅降级为 None，不阻断本批）。
        let probeData = computeAddProbeVectors(
            &job.store,
            &job.context,
            embedder.as_deref(),
            &opsValue,
        )
        .await;

        let outcome = match tokio::task::spawn_blocking({
            let store = job.store.clone();
            move || {
                let addVectors = probeData
                    .as_ref()
                    .map(|(model, vecs)| (model.as_str(), vecs.as_slice()));
                store.applyExtractionWithVectors(snapshot, &opsValue, embedder, addVectors)
            }
        })
        .await
        {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(err)) if err.status == 503 => return BatchOutcome::Silent,
            Ok(Err(err)) => {
                return BatchOutcome::Issue(format!(
                    "旁路写入记忆失败：{}",
                    conciseError(&err.message)
                ));
            }
            Err(err) => {
                return BatchOutcome::Issue(format!(
                    "旁路写入记忆失败：{}",
                    conciseError(&err.to_string())
                ));
            }
        };

        match outcome {
            ExtractionOutcome::Applied(_) => {
                if self.isEpochCurrent(&job.sessionKey, batchEpoch) {
                    let extractor = self.clone();
                    match tokio::task::spawn_blocking({
                        let store = job.store.clone();
                        let sessionKey = job.sessionKey.clone();
                        let scopeKey = job.scopeKey.clone();
                        move || {
                            let checkKey = sessionKey.clone();
                            store.setExtractionCursorGuarded(
                                &sessionKey,
                                &scopeKey,
                                &endLeaf,
                                move || extractor.isEpochCurrent(&checkKey, batchEpoch),
                            )
                        }
                    })
                    .await
                    {
                        Ok(Ok(true)) => BatchOutcome::Success,
                        Ok(Ok(false)) => BatchOutcome::Silent,
                        Ok(Err(err)) if err.status == 503 => BatchOutcome::Silent,
                        Ok(Err(err)) => BatchOutcome::Issue(format!(
                            "旁路推进游标失败：{}",
                            conciseError(&err.message)
                        )),
                        Err(err) => BatchOutcome::Issue(format!(
                            "旁路推进游标失败：{}",
                            conciseError(&err.to_string())
                        )),
                    }
                } else {
                    BatchOutcome::Silent
                }
            }
            ExtractionOutcome::Skipped(reason) => {
                if self.isEpochCurrent(&job.sessionKey, batchEpoch) {
                    BatchOutcome::Issue(format!("旁路提取已跳过：{}", reason.label()))
                } else {
                    BatchOutcome::Silent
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

fn hasValidExtractionJson(text: &str) -> bool {
    let Some(start) = text.find('{') else {
        return false;
    };
    let Some(end) = text.rfind('}') else {
        return false;
    };
    if end < start {
        return false;
    }
    serde_json::from_str::<Value>(&text[start..=end])
        .ok()
        .is_some_and(|val| val.is_object() && val.get("operations").is_some_and(Value::is_array))
}

async fn computeAddProbeVectors(
    store: &MemoryStore,
    context: &MemoryContext,
    embedder: Option<&dyn super::MemoryEmbedder>,
    opsValue: &Value,
) -> Option<(String, Vec<Option<Vec<f32>>>)> {
    let emb = embedder?;
    let embModel = store.embeddingModel().ok()??;
    let arr = opsValue.as_array()?;
    let limit = arr.len().min(5);

    let mut probeIndices: Vec<usize> = Vec::new();
    let mut probeTexts: Vec<String> = Vec::new();
    for (idx, op) in arr.iter().take(limit).enumerate() {
        if op["op"].as_str() != Some("add") {
            continue;
        }
        let scope = op["scope"]
            .as_str()
            .filter(|s| jsLength(s) <= 20)
            .map(jsTrim)
            .filter(|s| !s.is_empty());
        if !context.write.iter().any(|(s, _)| Some(s.name()) == scope) {
            continue;
        }
        let Some(rawContent) = op["content"].as_str() else {
            continue;
        };
        if jsLength(rawContent) > 500 {
            continue;
        }
        let trimmed = jsTrim(rawContent);
        if trimmed.is_empty() {
            continue;
        }
        // 严禁把疑似密钥送往向量接口（content 与 why 均须检查）。
        if secret::isSecretLike(rawContent)
            || op["why"].as_str().is_some_and(secret::isSecretLike)
        {
            continue;
        }
        probeIndices.push(idx);
        probeTexts.push(trimmed.to_owned());
    }

    if probeTexts.is_empty() {
        return None;
    }

    let vectors = vector::embed(
        emb,
        &embModel,
        &probeTexts,
        Duration::from_secs(probeEmbedTimeoutSecs),
    )
    .await
    .ok()?;
    if vectors.len() != probeIndices.len() {
        return None;
    }

    let mut aligned: Vec<Option<Vec<f32>>> = vec![None; limit];
    for (slotIdx, vec) in probeIndices.into_iter().zip(vectors) {
        aligned[slotIdx] = Some(vec);
    }
    Some((embModel, aligned))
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
