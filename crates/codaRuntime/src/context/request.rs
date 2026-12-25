use super::{
    CompactEvent, CompactReason, LiveSystem, RequestHistory,
    compact::{instructions, running},
    estimate::{RequestLimits, historyTokens, imageChars},
    rolling::{Rolling, addUsage, maxParts},
    projection::{
        ProjectionHost, ProjectionOptions, projectRequest, pruneCompactionMessages,
        shortenOldestTools,
    },
};
use crate::model::BoundModel;
use anyhow::{Result, ensure};
use coda_contracts::{KernelEvent, KernelEventReason};
use coda_kernel::{
    KernelError, RunFrame,
    embedded::{self as e, BoxFuture, CancellationToken, ModelTransport},
    transport::{
        budgetToolOutputs, maxModelMessages, messageLimitCode, messageLimitHint,
        minimumModelOutput, modelRequestLimits, pairedToolResults, preflightToolOutputs,
    },
};
use parking_lot::Mutex;
use serde_json::Value;
use std::borrow::Cow;
use std::collections::HashSet;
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
    limits: RequestLimits,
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
        limits: RequestLimits,
    ) -> Self {
        Self {
            host,
            model,
            cancel,
            enabled,
            limits,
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
        // 摘要指令本身占一条，为下一批工具回执和插话留出 5%。空历史首轮至多
        // 1 条用户消息和 1,024 条插话，不会进入需要已提交历史的压缩分支。
        let nearMessageLimit = request.messages.len() >= maxModelMessages * 95 / 100;
        if (first && !nearMessageLimit) || !self.enabled || self.host.stopping() {
            return Ok(e::CompactionDecision::Continue);
        }
        let state = self.host.refresh(cancel).await?;
        // 续轮已提交部分止于助手或工具。首轮若由条数触发，末尾还可能有已入档的用户消息与快照。
        let mut tail = request.messages.as_slice();
        if first {
            let mut seenSnapshot = false;
            let archived = state
                .history
                .messages
                .iter()
                .rev()
                .take_while(|row| {
                    matches!(
                        row.message["role"].as_str(),
                        Some("user" | "custom" | "branchSummary")
                    )
                })
                // 内核只投影最后一条运行快照，同文用户消息仍逐条计入。
                .filter(|row| {
                    row.message["role"] != "custom"
                        || row.message["customType"] != "codaRuntimeContext"
                        || !std::mem::replace(&mut seenSnapshot, true)
                })
                .count();
            let start = tail
                .iter()
                .rposition(|m| !matches!(m, e::Message::User { .. } | e::Message::Custom(_)))
                .map_or(0, |index| index + 1);
            tail = &tail[(start + archived).min(tail.len())..];
        }
        let (window, maxOutput) =
            modelRequestLimits(request, self.limits.window, self.limits.maxOutput);
        let limits = RequestLimits {
            window,
            maxOutput,
            minimum: minimumModelOutput(
                self.model.description().protocol,
                &request.model.id,
                request.settings.thinking_level.as_deref(),
            ),
        };
        let estimate = historyTokens(
            state.history.view(),
            Some(state.live()),
            Some(limits),
            pendingTokens(tail),
        );
        if !nearMessageLimit && !estimate.needsCompaction {
            return Ok(e::CompactionDecision::Continue);
        }
        let tokens = estimate.tokens;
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
    ) -> Result<(e::ModelRequest, HashSet<String>)> {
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
        let model = self.model.clone();
        tokio::task::spawn_blocking(move || {
            let (mut options, mut io) = host.projection()?;
            options.vision = model.description().vision;
            projectRequest(
                &state.history.view(),
                request,
                &options,
                io.as_mut(),
                &cancel,
                model.workspace(),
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
        let workspace = self.model.workspace();
        let paired = pairedToolResults(&projected.messages);
        if paired {
            let seed = self.compactionSeed.lock().clone();
            pruneCompactionMessages(&mut projected.messages, seed.as_deref(), workspace);
        }
        loop {
            running(cancel)?;
            let prepared = budgetToolOutputs(
                Cow::Borrowed(&projected),
                self.limits.window,
                self.limits.maxOutput,
                self.model.description().protocol,
                workspace,
                &HashSet::new(),
            )
            .and_then(|copy| {
                self.model.preflight(&copy)?;
                Ok(copy)
            });
            match prepared {
                Ok(Cow::Owned(request)) => return Ok(request),
                Ok(Cow::Borrowed(_)) => return Ok(projected),
                Err(error) => {
                    if !paired
                        || !isCompactionBudgetError(&error)
                        || !(shortenOldestTools(&mut projected.messages, workspace, false)
                            || shortenOldestTools(&mut projected.messages, workspace, true))
                    {
                        return Err(error);
                    }
                }
            }
        }
    }

    /// 先用原样的历史做一次摘要。装不下，或上游按实际分词报超限时，改为分段滚动摘要。
    async fn summarize(
        &self,
        request: &e::ModelRequest,
        emit: &(dyn Fn(e::ModelDelta) -> Result<()> + Sync + Send),
        cancel: &CancellationToken,
    ) -> Result<e::ModelReply> {
        let whole = match self.prepareCompaction(request, cancel) {
            Ok(prepared) => self.model.complete(&prepared, emit, cancel.clone()).await,
            Err(error) => Err(error),
        };
        let error = match whole {
            Err(error) if needsParts(&error) => error,
            other => return other,
        };
        let (window, _) = modelRequestLimits(request, self.limits.window, self.limits.maxOutput);
        let mut rolling = Rolling::new(request, window);
        if rolling.finished() {
            return Err(error);
        }
        tracing::info!("历史超过单次摘要上限，改为分段摘要");
        let mut usage = None;
        let mut parts = 0;
        loop {
            running(cancel)?;
            let (part, count) = rolling.next(request);
            let result = match self.prepareCompaction(&part, cancel) {
                Ok(prepared) => self.model.complete(&prepared, emit, cancel.clone()).await,
                Err(error) => Err(error),
            };
            match result {
                Ok(mut reply) => {
                    parts += 1;
                    addUsage(&mut usage, reply.usage.take());
                    ensure!(rolling.accept(&reply, count), "分段摘要没有返回内容");
                    if rolling.finished() {
                        reply.usage = usage;
                        return Ok(reply);
                    }
                }
                Err(error)
                    if needsParts(&error) && rolling.shrink(maxParts.saturating_sub(parts)) => {}
                Err(error) => return Err(error),
            }
        }
    }
}

/// 历史太长或条数过多，换成分段记录即可继续。
fn needsParts(error: &anyhow::Error) -> bool {
    isCompactionBudgetError(error)
        || error
            .downcast_ref::<KernelError>()
            .is_some_and(|e| e.0 == messageLimitCode)
}

fn isCompactionBudgetError(error: &anyhow::Error) -> bool {
    error.downcast_ref::<KernelError>().is_some_and(|e| {
        matches!(
            e.0,
            "MODEL_CONTEXT_LIMIT" | "MODEL_RESPONSES_MIN_OUTPUT" | "MODEL_THINKING_BUDGET"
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
        let result = if request.purpose == e::RequestPurpose::Compaction {
            // 长度和条数由发送时的裁剪或分段处理，这里只拒绝其他错误。
            match self.model.preflight(request) {
                Err(error) if !needsParts(&error) => Err(error),
                _ => running(&self.cancel),
            }
        } else {
            preflightToolOutputs(
                self.model.as_ref(),
                request,
                self.limits.window,
                self.limits.maxOutput,
                self.model.description().protocol,
                self.model.workspace(),
            )
        };
        let code = result
            .as_ref()
            .err()
            .and_then(|e| e.downcast_ref::<KernelError>())
            .map(|error| error.0);
        if code == Some(messageLimitCode) {
            // 独立摘要没有运行事件，需让宿主也能取回可操作的诊断。
            self.failure.lock().get_or_insert_with(|| {
                crate::turnError::TurnError {
                    status: axum::http::StatusCode::PAYLOAD_TOO_LARGE,
                    message: messageLimitHint.to_owned(),
                    code: Some(messageLimitCode.to_owned()),
                }
                .into()
            });
        }
        if request.purpose == e::RequestPurpose::Generation
            && self.initialPreflight.swap(false, Ordering::AcqRel)
        {
            self.overflow
                .store(code == Some("MODEL_CONTEXT_LIMIT"), Ordering::Release);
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
                let result = if request.purpose == e::RequestPurpose::Generation {
                    let result = self.beforeModel(request, &child).await;
                    let (projected, progress) = if self.stoppedAtTurn.load(Ordering::Acquire) {
                        result?
                    } else {
                        self.retain(result)?
                    };
                    // 进度与图片投影可能重装工具正文。只对最终副本分配额度。
                    let prepared = budgetToolOutputs(
                        Cow::Owned(projected),
                        self.limits.window,
                        self.limits.maxOutput,
                        self.model.description().protocol,
                        self.model.workspace(),
                        &progress,
                    );
                    match prepared {
                        Ok(prepared) => {
                            self.model
                                .complete(prepared.as_ref(), emit, child.clone())
                                .await
                        }
                        Err(error) => Err(error),
                    }
                } else {
                    self.summarize(request, emit, &child).await
                };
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
