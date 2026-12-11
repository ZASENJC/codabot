use super::{
    CompactEvent, CompactReason, LiveSystem, RequestHistory,
    compact::{instructions, running},
    compactTokensBefore,
    estimate::imageChars,
    exceedsCompactionThreshold,
    projection::{
        ProjectionHost, ProjectionOptions, collapseOldestTools, projectRequest,
        pruneCompactionMessages, shortenOldestTools,
    },
};
use crate::model::BoundModel;
use anyhow::{Result, ensure};
use coda_contracts::{KernelEvent, KernelEventReason};
use coda_kernel::{
    KernelError, RunFrame,
    embedded::{self as e, BoxFuture, CancellationToken, ModelTransport},
};
use parking_lot::Mutex;
use serde_json::Value;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::watch;

pub struct RequestSnapshot {
    pub history: RequestHistory,
    pub prompt: String,
    pub tools: Vec<Value>,
}
impl RequestSnapshot {
    pub fn live(&self) -> LiveSystem<'_> {
        LiveSystem {
            prompt: &self.prompt,
            tools: &self.tools,
        }
    }
}

pub trait RequestHost: Send + Sync {
    /// B 提供同一叶/修订的两种视图；C 提供此时的 prompt 和实际启用的工具。
    fn refresh<'a>(
        &'a self,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RequestSnapshot>>;
    /// 由持有本轮受权目录和可写历史的宿主提供文件读取、元数据追加和进度文案。
    fn projection(&self) -> Result<(ProjectionOptions, Box<dyn ProjectionHost + Send + '_>)>;
    /// 在一次模型或工具动作入场前应用临时会话的暂停/停止及 profile 资源检查。
    fn beforeAction<'a>(&'a self, cancel: &'a CancellationToken) -> BoxFuture<'a, Result<()>>;
    fn stopping(&self) -> bool;
    fn compactEvent(&self, event: CompactEvent<'_>);
}

#[derive(Clone)]
struct PendingSummary {
    previous: Option<String>,
    tokens: u64,
}

/// 一个内核操作独占一个实例。G 向 run 的消费循环提供 observeFrame，再转发该帧。
pub struct RequestBoundary {
    host: Arc<dyn RequestHost>,
    model: Arc<BoundModel>,
    cancel: CancellationToken,
    enabled: bool,
    first: AtomicBool,
    firstRequest: AtomicBool,
    initialPreflight: AtomicBool,
    hasModelOutput: AtomicBool,
    stoppedAtTurn: AtomicBool,
    summaryFailure: Mutex<Option<anyhow::Error>>,
    overflow: AtomicBool,
    pending: watch::Sender<Option<PendingSummary>>,
    compactionSeed: Mutex<Option<String>>,
    failure: Mutex<Option<anyhow::Error>>,
}

impl RequestBoundary {
    pub(super) fn new(
        host: Arc<dyn RequestHost>,
        model: Arc<BoundModel>,
        cancel: CancellationToken,
        enabled: bool,
    ) -> Self {
        Self {
            host,
            model,
            cancel,
            enabled,
            first: AtomicBool::new(true),
            firstRequest: AtomicBool::new(true),
            initialPreflight: AtomicBool::new(false),
            hasModelOutput: AtomicBool::new(false),
            stoppedAtTurn: AtomicBool::new(false),
            summaryFailure: Mutex::new(None),
            overflow: AtomicBool::new(false),
            pending: watch::channel(None).0,
            compactionSeed: Mutex::new(None),
            failure: Mutex::new(None),
        }
    }
    pub(super) fn seedCompaction(&self, branch: &[Value]) {
        let boundaryId = branch
            .iter()
            .rev()
            .find(|r| r["type"] == "custom" && r["customType"] == "codaPrune")
            .and_then(|r| r["data"]["toolCallId"].as_str())
            .map(str::to_owned);
        *self.compactionSeed.lock() = boundaryId;
    }
    pub(super) fn initialOverflow(&self) -> bool {
        self.overflow.load(Ordering::Acquire)
    }
    pub(crate) fn retryableOverflow(&self) -> bool {
        self.enabled && self.overflow.load(Ordering::Acquire)
    }
    pub(super) fn takeFailure(&self) -> Option<anyhow::Error> {
        self.failure.lock().take()
    }
    pub(crate) fn withFailure<R>(&self, f: impl FnOnce(&anyhow::Error) -> R) -> Option<R> {
        self.failure.lock().as_ref().map(f)
    }
    pub(super) fn takeSummaryFailure(&self) -> Option<anyhow::Error> {
        self.summaryFailure.lock().take()
    }
    fn retain<T>(&self, result: Result<T>) -> Result<T> {
        result.map_err(|error| {
            // 内核会把 callback 错误统一映射为 COMPACTION_DECISION/MODEL_COMPLETE。原错误只交给宿主。
            self.failure.lock().get_or_insert(error);
            KernelError("MODEL_HOST_CALLBACK").into()
        })
    }
    /// 返回 false 时当前帧属于正常的轮末停止，无需转发到产品事件流。
    pub async fn observeFrame(&self, frame: &mut RunFrame) -> Result<bool> {
        if self.stoppedAtTurn.load(Ordering::Acquire) {
            match frame {
                RunFrame::Event(KernelEvent::Error { code, .. })
                    if code.as_str() == "MODEL_COMPLETE" =>
                {
                    return Ok(false);
                }
                RunFrame::Event(KernelEvent::Done {
                    reason: reason @ KernelEventReason::Failed,
                }) => *reason = KernelEventReason::Completed,
                _ => (),
            }
        }
        if let RunFrame::Event(KernelEvent::Error { code, message }) = frame
            && code.as_str() == "MODEL_COMPLETE"
            && (self.overflow.load(Ordering::Acquire)
                || self
                    .failure
                    .lock()
                    .as_ref()
                    .and_then(|e| e.downcast_ref::<KernelError>())
                    == Some(&KernelError("MODEL_CONTEXT_LIMIT")))
        {
            *code = "MODEL_CONTEXT_LIMIT".try_into().expect("static error code");
            *message =
                "当前对话已达到所选模型的上下文上限。请压缩对话、新建对话或选择更大窗口的模型。"
                    .to_owned();
        }
        match frame {
            RunFrame::Event(
                KernelEvent::Start { .. } | KernelEvent::Error { .. } | KernelEvent::Done { .. },
            )
            | RunFrame::InputDelivered(_) => return Ok(true),
            _ => {
                self.hasModelOutput.store(true, Ordering::Release);
                self.overflow.store(false, Ordering::Release);
            }
        }
        match frame {
            RunFrame::Event(KernelEvent::Compaction { active: true }) => {
                ensure!(
                    self.pending.borrow().is_some(),
                    KernelError("UNEXPECTED_COMPACTION")
                );
                self.host
                    .compactEvent(CompactEvent::Start(CompactReason::Threshold));
            }
            RunFrame::CompactionEnd {
                compactionReason, ..
            } => {
                let pending = self
                    .pending
                    .borrow()
                    .clone()
                    .ok_or(KernelError("UNEXPECTED_COMPACTION"))?;
                let result = self.finishSummary(&pending, compactionReason).await;
                let result = self.retain(result);
                self.pending.send_replace(None);
                return result.map(|_| true);
            }
            _ => (),
        }
        Ok(true)
    }
    async fn finishSummary(
        &self,
        pending: &PendingSummary,
        reason: &KernelEventReason,
    ) -> Result<()> {
        let threshold = CompactReason::Threshold;
        match reason {
            KernelEventReason::Completed => {
                let state = self.host.refresh(&self.cancel).await?;
                let last = state
                    .history
                    .branch
                    .iter()
                    .rev()
                    .find(|r| r["type"] == "compaction")
                    .ok_or(KernelError("MISSING_COMPACTION_ENTRY"))?;
                let summary = last["summary"].as_str().filter(|s| !s.trim().is_empty());
                ensure!(
                    last["id"].as_str().is_some()
                        && last["id"].as_str() != pending.previous.as_deref()
                        && last["tokensBefore"].as_u64() == Some(pending.tokens),
                    KernelError("MISSING_COMPACTION_ENTRY")
                );
                self.host.compactEvent(CompactEvent::Saved(
                    threshold,
                    summary.ok_or(KernelError("MISSING_COMPACTION_ENTRY"))?,
                ));
            }
            KernelEventReason::Aborted => {
                self.host.compactEvent(CompactEvent::Cancelled(threshold))
            }
            KernelEventReason::Failed if self.cancel.is_cancelled() => {
                self.host.compactEvent(CompactEvent::Cancelled(threshold))
            }
            KernelEventReason::Failed => self.host.compactEvent(CompactEvent::Failed(
                threshold,
                &KernelError("COMPACTION_FAILED").into(),
            )),
        }
        Ok(())
    }
    async fn decision(
        &self,
        request: &e::ModelRequest,
        cancel: &CancellationToken,
    ) -> Result<e::CompactionDecision> {
        running(cancel)?;
        ensure!(
            request.purpose == e::RequestPurpose::Generation,
            KernelError("UNEXPECTED_REQUEST_PURPOSE")
        );
        let first = self.first.swap(false, Ordering::AcqRel);
        self.initialPreflight.store(first, Ordering::Release);
        if first || !self.enabled || self.host.stopping() {
            return Ok(e::CompactionDecision::Continue);
        }
        let state = self.host.refresh(cancel).await?;
        let tokens = compactTokensBefore(state.history.view(), state.live())
            + pendingTokens(&request.messages);
        let window = request
            .settings
            .context_window
            .unwrap_or(self.model.description().contextWindow);
        if !exceedsCompactionThreshold(tokens, window as u64) {
            return Ok(e::CompactionDecision::Continue);
        }
        self.host.beforeAction(cancel).await?;
        self.model.revalidate(cancel).await?;
        running(cancel)?;
        let previous = state
            .history
            .branch
            .iter()
            .rev()
            .find(|r| r["type"] == "compaction")
            .and_then(|r| r["id"].as_str())
            .map(str::to_owned);
        self.seedCompaction(&state.history.branch);
        self.pending
            .send_replace(Some(PendingSummary { previous, tokens }));
        Ok(e::CompactionDecision::Compact {
            instructions: instructions(),
            tokens_before: tokens,
        })
    }
    async fn beforeModel(
        &self,
        request: &e::ModelRequest,
        cancel: &CancellationToken,
    ) -> Result<e::ModelRequest> {
        let mut barrier = self.pending.subscribe();
        tokio::select! { biased;
            _ = cancel.cancelled() => return Err(KernelError("ABORTED").into()),
            ready = barrier.wait_for(Option::is_none) => { ready.map_err(|_| KernelError("COMPACTION_BARRIER_CLOSED"))?; }
        }
        ensure!(
            self.failure.lock().is_none(),
            KernelError("COMPACTION_FAILED")
        );
        self.host.beforeAction(cancel).await?;
        if self.host.stopping() {
            self.stoppedAtTurn.store(true, Ordering::Release);
            return Err(KernelError("STOP_AFTER_TURN").into());
        }
        self.model.revalidate(cancel).await?;
        let state = self.host.refresh(cancel).await?;
        ensure!(
            state.prompt == request.system_prompt,
            KernelError("MODEL_CONTEXT_CHANGED")
        );
        let host = self.host.clone();
        let request = request.clone();
        let cancel = cancel.clone();
        let vision = self.model.description().vision;
        tokio::task::spawn_blocking(move || {
            let (mut options, mut io) = host.projection()?;
            options.vision = vision;
            projectRequest(
                &state.history.view(),
                request,
                &options,
                io.as_mut(),
                &cancel,
            )
        })
        .await?
    }
    fn prepareCompaction(
        &self,
        request: &e::ModelRequest,
        cancel: &CancellationToken,
    ) -> Result<e::ModelRequest> {
        running(cancel)?;
        let mut projected = request.clone();
        let savedBoundaryId = self.compactionSeed.lock().clone();
        pruneCompactionMessages(&mut projected.messages, savedBoundaryId.as_deref());
        let mut preflight = self.model.preflight(&projected);
        while let Err(err) = &preflight
            && isCompactionBudgetError(err)
        {
            running(cancel)?;
            if shortenOldestTools(&mut projected.messages, 8_000)
                || collapseOldestTools(&mut projected.messages, 8_000, false)
                || collapseOldestTools(&mut projected.messages, 4_800, true)
            {
                preflight = self.model.preflight(&projected);
            } else {
                break;
            }
        }
        preflight?;
        Ok(projected)
    }
}

fn isCompactionBudgetError(error: &anyhow::Error) -> bool {
    error.downcast_ref::<KernelError>().is_some_and(|e| {
        matches!(
            e.0,
            "MODEL_CONTEXT_LIMIT"
                | "MODEL_RESPONSES_MIN_OUTPUT"
                | "MODEL_THINKING_BUDGET"
                | "MODEL_IMAGES_TOO_LARGE"
        )
    }) || error.to_string().contains("请求超过模型代理限制")
}

pub fn pendingTokens(messages: &[e::Message]) -> u64 {
    messages
        .iter()
        .rev()
        .map_while(|message| match message {
            e::Message::User { content } | e::Message::Custom(e::CustomMessage { content, .. }) => {
                Some(content)
            }
            _ => None,
        })
        .map(|parts| {
            parts
                .iter()
                .map(|part| match part {
                    e::Content::Text { text } => text.encode_utf16().count() as u64,
                    e::Content::Image { .. } => imageChars,
                    e::Content::Audio { .. }
                    | e::Content::Video { .. }
                    | e::Content::Resource { .. } => {
                        coda_kernel::media::estimatedChars(part).unwrap_or_default() as u64
                    }
                })
                .sum::<u64>()
                .div_ceil(4)
        })
        .sum()
}

impl ModelTransport for RequestBoundary {
    fn before_request<'a>(
        &'a self,
        request: &'a e::ModelRequest,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<e::CompactionDecision>> {
        Box::pin(async move {
            tokio::select! { biased;
                _ = self.cancel.cancelled() => self.retain(Err(KernelError("ABORTED").into())),
                result = self.decision(request, &cancel) => self.retain(result),
            }
        })
    }
    fn preflight(&self, request: &e::ModelRequest) -> Result<()> {
        running(&self.cancel)?;
        if request.purpose == e::RequestPurpose::Compaction {
            return self.prepareCompaction(request, &self.cancel).map(drop);
        }
        let result = self.model.preflight(request);
        if request.purpose == e::RequestPurpose::Generation
            && self.initialPreflight.swap(false, Ordering::AcqRel)
        {
            self.overflow.store(
                result
                    .as_ref()
                    .err()
                    .and_then(|e| e.downcast_ref::<KernelError>())
                    == Some(&KernelError("MODEL_CONTEXT_LIMIT")),
                Ordering::Release,
            );
        }
        result
    }
    fn complete<'a>(
        &'a self,
        request: &'a e::ModelRequest,
        emit: &'a (dyn Fn(e::ModelDelta) -> Result<()> + Sync + Send),
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<e::ModelReply>> {
        Box::pin(async move {
            let child = cancel.child_token();
            let initialRequest = request.purpose == e::RequestPurpose::Generation
                && self.firstRequest.swap(false, Ordering::AcqRel);
            let call = async {
                running(&child)?;
                let projected = match request.purpose {
                    e::RequestPurpose::Generation => {
                        let result = self.beforeModel(request, &child).await;
                        let projected = if self.stoppedAtTurn.load(Ordering::Acquire) {
                            result?
                        } else {
                            self.retain(result)?
                        };
                        Some(projected)
                    }
                    e::RequestPurpose::Compaction => None,
                };
                let result = async {
                    let request = match &projected {
                        Some(projected) => {
                            self.model.preflight(projected)?;
                            projected
                        }
                        None if request.purpose == e::RequestPurpose::Compaction => {
                            &self.prepareCompaction(request, &child)?
                        }
                        None => request,
                    };
                    self.model.complete(request, emit, child.clone()).await
                }
                .await;
                if initialRequest
                    && !self.hasModelOutput.load(Ordering::Acquire)
                    && result
                        .as_ref()
                        .err()
                        .and_then(|e| e.downcast_ref::<KernelError>())
                        == Some(&KernelError("MODEL_CONTEXT_LIMIT"))
                {
                    self.overflow.store(true, Ordering::Release);
                }
                // 普通显式摘要失败由内核区分阈值/手动/溢出。换权始终是本轮的终态。
                if request.run_id.is_some()
                    || result
                        .as_ref()
                        .err()
                        .and_then(|e| e.downcast_ref::<KernelError>())
                        == Some(&KernelError("MODEL_GRANT_CHANGED"))
                {
                    self.retain(result)
                } else {
                    result.map_err(|error| {
                        *self.summaryFailure.lock() = Some(error.context(SummaryFailure));
                        KernelError("MODEL_SUMMARY_FAILED").into()
                    })
                }
            };
            tokio::pin!(call);
            tokio::select! { biased;
                _ = self.cancel.cancelled() => { child.cancel(); let _ = call.await; Err(KernelError("ABORTED").into()) },
                result = &mut call => { running(&self.cancel)?; result }
            }
        })
    }
}

/// 只标记已确认的模型摘要失败，使阈值软失败仍可带回源错误。
#[derive(Debug)]
pub(super) struct SummaryFailure;
impl std::fmt::Display for SummaryFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("模型摘要请求失败")
    }
}
