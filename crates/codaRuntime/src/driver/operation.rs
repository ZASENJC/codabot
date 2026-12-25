use super::*;
use crate::{
    context::{
        CompactEvent, KernelOutcome, PromptHost, RequestBoundary, RequestHost, RequestSnapshot,
    },
    events::EventMapper,
    turnError::TurnError,
};
use axum::http::StatusCode;
use coda_contracts::{CompactSession, KernelEvent, KernelEventReason};
use coda_kernel::RunFrame;
use parking_lot::RwLock;
use tokio::sync::Mutex;

fn sessionWriteStatus(code: &str) -> Option<StatusCode> {
    Some(match code {
        "SESSION_TOO_LARGE" | "EFBIG" => StatusCode::PAYLOAD_TOO_LARGE,
        "ESTALE" | "leaseLost" | "LEASE_LOST" => StatusCode::CONFLICT,
        "EACCES" | "EPERM" => StatusCode::FORBIDDEN,
        "ENOSPC" => StatusCode::INSUFFICIENT_STORAGE,
        "SESSION_WRITE" | "EIO" | "SESSION_APPEND" => StatusCode::INTERNAL_SERVER_ERROR,
        _ => return None,
    })
}

#[derive(Clone, Debug)]
struct ModelFailureSnapshot {
    status: Option<u16>,
    code: Option<String>,
    message: Option<String>,
    noCharge: bool,
}

fn failureSnapshot(err: &anyhow::Error) -> Option<ModelFailureSnapshot> {
    if let Some(detail) = coda_kernel::transport::proxyFailureDetail(err) {
        let status = detail.status.as_u16();
        let mut mapped = coda_core::desktopAccount::mapGatewayErrorMessage(
            status,
            detail.code,
            detail.message,
            detail.retryAfterSecs,
        );
        if status >= 500 {
            mapped = Some(match mapped {
                Some(msg)
                    if msg != "服务暂时不可用，请稍后再试"
                        && msg != "模型上游暂时异常，请稍后再试" =>
                {
                    if msg.contains(&format!("HTTP {status}")) {
                        msg
                    } else {
                        format!("{msg}（HTTP {status}），请稍后重试或切换模型")
                    }
                }
                _ => format!("模型服务暂时异常（HTTP {status}），请稍后重试或切换模型"),
            });
        } else if mapped.is_none() {
            mapped = detail
                .message
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| Some(format!("模型代理返回 HTTP {status}")));
        }
        return Some(ModelFailureSnapshot {
            status: Some(status),
            code: detail.code.map(str::to_owned),
            message: mapped,
            noCharge: detail.noCharge,
        });
    }
    use coda_kernel::transport::{TransportFailureKind, transportFailureKind};
    transportFailureKind(err).map(|kind| {
        let (status, code, message) = match kind {
            TransportFailureKind::OutputTruncated => (
                502,
                "MODEL_OUTPUT_TRUNCATED",
                "模型输出达到上限被截断，可发送「继续」让模型接着输出，或精简问题后重试",
            ),
            TransportFailureKind::StreamIdleTimeout => (
                504,
                "MODEL_STREAM_TIMEOUT",
                "模型响应长时间无输出超时（超过 300 秒未收到新数据），请稍后重试或切换模型",
            ),
            TransportFailureKind::StreamTimeout => (
                504,
                "MODEL_STREAM_TIMEOUT",
                "模型单次回复总时长超时（超过 60 分钟），请精简任务或切换模型重试",
            ),
            TransportFailureKind::ContentRefused => (
                502,
                "MODEL_CONTENT_REFUSED",
                "模型拒绝或过滤了本次输出，请调整提示内容或切换模型重试",
            ),
            TransportFailureKind::InvalidStreamResponse => (
                502,
                "MODEL_INVALID_RESPONSE",
                "模型返回了不完整或无法解析的响应，请稍后重试或切换模型",
            ),
        };
        ModelFailureSnapshot {
            status: Some(status),
            code: Some(code.to_owned()),
            message: Some(message.to_owned()),
            noCharge: false,
        }
    })
}

pub(super) struct Transport {
    pub(super) operation: RwLock<std::sync::Weak<Operation>>,
    active: RwLock<Option<Arc<RequestBoundary>>>,
    lastModelFailure: parking_lot::Mutex<Option<ModelFailureSnapshot>>,
    pub(super) host: Arc<dyn DriverHost>,
}
impl Transport {
    pub(super) fn new(host: Arc<dyn DriverHost>) -> Self {
        Self {
            active: RwLock::new(None),
            operation: Default::default(),
            lastModelFailure: parking_lot::Mutex::new(None),
            host,
        }
    }
    fn get(&self) -> Result<Arc<RequestBoundary>> {
        self.active
            .read()
            .clone()
            .ok_or_else(|| anyhow!("NO_MODEL_OPERATION"))
    }
    pub(super) fn clear(&self) {
        *self.active.write() = None;
        *self.lastModelFailure.lock() = None;
    }
}
impl e::ModelTransport for Transport {
    fn before_request<'a>(
        &'a self,
        req: &'a e::ModelRequest,
        cancel: CancellationToken,
    ) -> e::BoxFuture<'a, Result<e::CompactionDecision>> {
        Box::pin(async move { self.get()?.before_request(req, cancel).await })
    }
    fn preflight(&self, req: &e::ModelRequest) -> Result<()> {
        self.get()?.preflight(req)
    }
    fn complete<'a>(
        &'a self,
        req: &'a e::ModelRequest,
        emit: &'a (dyn Fn(e::ModelDelta) -> Result<()> + Send + Sync),
        cancel: CancellationToken,
    ) -> e::BoxFuture<'a, Result<e::ModelReply>> {
        Box::pin(async move {
            let _guard = self.host.enterAction(&cancel).await?;
            let op = self
                .operation
                .read()
                .upgrade()
                .ok_or_else(|| anyhow!("RUN_ENDED"))?;
            op.handles.history.checkRecovery()?;
            if req.purpose == e::RequestPurpose::Generation {
                op.delivered().await?;
                self.host.reserveGeneration().await?;
            }
            *self.lastModelFailure.lock() = None;
            let boundary = self.get()?;
            let result = boundary.complete(req, emit, cancel).await;
            if let Err(ref err) = result {
                *self.lastModelFailure.lock() = failureSnapshot(err)
                    .or_else(|| boundary.withFailure(failureSnapshot).flatten());
            }
            result
        })
    }
}
pub(super) struct Operation {
    options: RunOptions,
    kernel: Kernel,
    handles: DriverHandles,
    host: Arc<dyn DriverHost>,
    transport: Arc<Transport>,
    session: String,
    max: NonZeroU16,
    target: EventTarget,
    cancel: CancellationToken,
    cursor: Mutex<Option<String>>,
    terminal: Arc<parking_lot::Mutex<Vec<Value>>>,
    attempt: std::sync::atomic::AtomicUsize,
}
impl Operation {
    pub(super) fn new(driver: &Driver, options: RunOptions) -> Result<Self> {
        let (_, leaf) = driver.handles.history.view()?;
        Ok(Self {
            options,
            kernel: driver.kernel.clone(),
            handles: driver.handles.clone(),
            host: driver.transport.host.clone(),
            session: driver.session.clone(),
            max: driver.config.maxRequests,
            target: driver.config.target,
            transport: driver.transport.clone(),
            cancel: driver.cancel.clone(),
            cursor: Mutex::new(leaf),
            terminal: driver.terminal.clone(),
            attempt: std::sync::atomic::AtomicUsize::new(0),
        })
    }
    async fn delivered(&self) -> Result<()> {
        if self.target == EventTarget::Single {
            return Ok(());
        }
        let mut cursor = self.cursor.lock().await;
        for event in self
            .handles
            .steering
            .deliveredSince(&mut cursor)
            .map_err(|e| anyhow!(e.message))?
        {
            self.host.emit(event).await?;
        }
        Ok(())
    }
    async fn consume(
        &self,
        runId: &str,
        boundary: &RequestBoundary,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<RunFrame>,
        sawInputDelivered: &mut bool,
    ) -> Result<()> {
        let mut mapper = EventMapper::new(self.target);
        let mut error = None;
        let mut lastStatus = None;
        let mut lastNoCharge = false;
        let mut aborted = false;
        loop {
            let mut frame = tokio::select! {biased;_=self.cancel.cancelled(),if !aborted=>{aborted=true;mapper.markCancelled();self.kernel.abort(&self.session,runId).await;continue;},frame=rx.recv()=>frame.ok_or(KernelError("KERNEL_WORKER"))?};
            if !boundary.observeFrame(&mut frame).await? {
                continue;
            }
            let mut writeStatus = None;
            if let RunFrame::Event(KernelEvent::Error { code, message }) = &mut frame {
                lastStatus = None;
                lastNoCharge = false;
                writeStatus = sessionWriteStatus(code.as_str());
                if writeStatus.is_none()
                    && !aborted
                    && self.handles.history.checkRecovery().is_err()
                {
                    writeStatus = Some(StatusCode::CONFLICT);
                    *code = "TOOL_RECOVERY_REQUIRED"
                        .try_into()
                        .expect("static error code");
                    *message = "工具执行结果待核实，请主人核实后再继续。".into();
                } else if matches!(code.as_str(), "TOOL_DENIED" | "TOOL_EXECUTION")
                    && let Some(reason) = self.handles.callbacks.toolFailure.lock().take()
                {
                    *message = reason;
                } else if writeStatus.is_none()
                    && let Some(failure) = self.transport.lastModelFailure.lock().take()
                {
                    if let Some(mapped) = failure.message {
                        *message = mapped;
                    }
                    if let Some(errCode) = failure.code {
                        if (code.is_empty()
                            || matches!(
                                code.as_str(),
                                "MODEL_COMPLETE"
                                    | "MODEL_ERROR"
                                    | "UPSTREAM_ERROR"
                                    | "INTERNAL_ERROR"
                            ))
                            && let Ok(parsedCode) = errCode.try_into()
                        {
                            *code = parsedCode;
                        }
                    } else if code.as_str() == "MODEL_COMPLETE"
                        && let Ok(parsedCode) = "UPSTREAM_ERROR".try_into()
                    {
                        // 代理返回 5xx/429 且无 JSON code 时避免内核泛化代号 MODEL_COMPLETE 在映射层覆盖 HTTP 文案。
                        *code = parsedCode;
                    }
                    lastStatus = failure.status;
                    lastNoCharge = failure.noCharge;
                }
            }
            let done = match (&frame, writeStatus) {
                (RunFrame::Event(KernelEvent::Error { code, message }), Some(status)) => {
                    error = Some(
                        TurnError {
                            status,
                            code: Some(code.to_string()),
                            message: message.clone(),
                        }
                        .into(),
                    );
                    None
                }
                (RunFrame::Event(KernelEvent::Error { code, message }), None) => {
                    error = Some(match code.as_str() {
                        "MODEL_CONTEXT_LIMIT" => KernelError("MODEL_CONTEXT_LIMIT").into(),
                        "TOOL_DENIED" => ToolStopped {
                            code: "TOOL_DENIED",
                            message: message.clone(),
                        }
                        .into(),
                        // 授权环节本身出错（工具已变更、回合正在停止等）：本轮已不能继续，但不是服务故障。
                        "TOOL_REVIEW" => ToolStopped {
                            code: "TOOL_REVIEW",
                            message: "工具授权未能完成，本次回复已停止，请重新发送".into(),
                        }
                        .into(),
                        other => KernelFailure {
                            code: other.to_owned(),
                            message: message.clone(),
                            status: lastStatus,
                            noCharge: lastNoCharge,
                        }
                        .into(),
                    });
                    None
                }
                (RunFrame::Event(KernelEvent::Done { reason }), _) => Some(*reason),
                _ => None,
            };
            if done.is_some()
                && boundary.retryableOverflow()
                && error.as_ref().is_some_and(|e: &anyhow::Error| {
                    e.downcast_ref::<KernelError>() == Some(&KernelError("MODEL_CONTEXT_LIMIT"))
                })
            {
                return Err(error.take().unwrap());
            }
            if let RunFrame::Event(KernelEvent::ToolResult { call_id, .. }) = &frame
                && let Some(raw) = self
                    .handles
                    .callbacks
                    .singleImages
                    .lock()
                    .remove(call_id.as_str())
            {
                mapper.rememberImageResult(call_id, raw);
            }
            let isInputDelivered = matches!(frame, RunFrame::InputDelivered(_));
            let mut cursor = self.cursor.lock().await;
            let events = self
                .handles
                .steering
                .publicFrames(frame, &mut mapper, &mut cursor)
                .map_err(|e| anyhow!(e.message))?;
            if isInputDelivered {
                *sawInputDelivered = true;
            }
            for mut event in events {
                if done.is_some()
                    && matches!(
                        event["type"].as_str(),
                        Some("done" | "error" | "complete" | "status")
                    )
                {
                    if event["type"] == "error" && lastNoCharge {
                        event["noCharge"] = json!(true);
                    }
                    self.terminal.lock().push(event);
                    continue;
                }
                if event["type"] == "stats" && self.target != EventTarget::Single {
                    let (work, leaf) = self.handles.history.view()?;
                    event["stats"] = crate::history::work::branchStats(&work.branch(leaf.as_deref())?);
                }
                self.host.emit(event).await?;
            }
            drop(cursor);
            if let Some(done) = done {
                return match done {
                    KernelEventReason::Completed => Ok(()),
                    KernelEventReason::Aborted => Err(KernelError("ABORTED").into()),
                    KernelEventReason::Failed => {
                        Err(error.unwrap_or_else(|| anyhow!("KERNEL_FAILED")))
                    }
                };
            }
        }
    }
}
impl RequestHost for Operation {
    fn refresh<'a>(
        &'a self,
        _: &'a CancellationToken,
    ) -> e::BoxFuture<'a, Result<RequestSnapshot>> {
        Box::pin(async move {
            let (work, leaf) = self.handles.history.view()?;
            let rows = work.branch(leaf.as_deref())?.into_iter().cloned().collect();
            Ok(RequestSnapshot {
                history: snapshot(rows),
                prompt: self.options.system_prompt.clone(),
                tools: self.handles.callbacks.tools.read().descriptors(),
            })
        })
    }
    fn projection(&self) -> Result<(ProjectionOptions, Box<dyn ProjectionHost + Send + '_>)> {
        self.host.projection(self.handles.history.clone())
    }
    fn beforeAction<'a>(&'a self, cancel: &'a CancellationToken) -> e::BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.handles.history.checkRecovery()?;
            self.host.beforeAction(cancel).await
        })
    }
    fn stopping(&self) -> bool {
        self.host.stopping()
    }
    fn compactEvent(&self, event: CompactEvent<'_>) {
        self.host.compactEvent(event)
    }
}
impl PromptHost for Operation {
    fn run<'a>(
        &'a self,
        boundary: Arc<RequestBoundary>,
        _: &'a str,
    ) -> e::BoxFuture<'a, Result<KernelOutcome<()>>> {
        struct SuppressGuard<'a> {
            history: &'a DriverHistory,
            armed: bool,
        }
        impl Drop for SuppressGuard<'_> {
            fn drop(&mut self) {
                if self.armed {
                    self.history.clearSuppressNextUser();
                }
            }
        }
        Box::pin(async move {
            *self.transport.active.write() = Some(boundary.clone());
            let attempt = self.attempt.fetch_add(1, Ordering::AcqRel);
            let mut options = self.options.clone();
            let mut suppressGuard = SuppressGuard {
                history: &self.handles.history,
                armed: false,
            };
            if attempt > 0 {
                let nextId = uuid::Uuid::new_v4().to_string();
                options.run_id = nextId.try_into()?;
                *self.handles.callbacks.activeRun.write() = options.run_id.to_string();
                if self.handles.history.hasDeliveredInitialUser() {
                    self.handles.history.suppressNextUser();
                    suppressGuard.armed = true;
                }
            }
            let id = options.run_id.to_string();
            let mut rx = self
                .handles
                .steering
                .startRun(options, self.host.requestLimit(self.max)?)
                .await
                .map_err(|e| anyhow!(e.message))?;
            let mut sawInputDelivered = false;
            let result = self
                .consume(&id, &boundary, &mut rx, &mut sawInputDelivered)
                .await;
            if sawInputDelivered {
                suppressGuard.armed = false;
            }
            // 未观测到本次尝试的 InputDelivered 即失败或取消时立即复位，防止误吞后续用户/插话消息。
            drop(suppressGuard);
            if result.is_err() {
                self.kernel.abort(&self.session, &id).await;
            }
            self.handles
                .steering
                .unbind(&id)
                .await
                .map_err(|e| anyhow!(e.message))?;
            self.handles.history.view()?;
            Ok(KernelOutcome::Settled(result))
        })
    }
    fn compact<'a>(
        &'a self,
        boundary: Arc<RequestBoundary>,
        instructions: &'static str,
        tokens: u64,
    ) -> e::BoxFuture<'a, Result<KernelOutcome<String>>> {
        Box::pin(async move {
            *self.transport.active.write() = Some(boundary);
            let compact = CompactSession {
                session_id: self.session.as_str().try_into()?,
                model: self.options.model.clone(),
                instructions: Some(instructions.into()),
            };
            // 内核只在回复途中的自动压缩发事件。发送前和超限后的压缩可能要一两分钟，同样告诉界面。
            let shown = self.target != EventTarget::Single;
            if shown {
                self.host
                    .emit(json!({"type":"compaction","active":true}))
                    .await?;
            }
            let result = self.kernel.compact(compact, tokens).await;
            if shown {
                self.host
                    .emit(json!({"type":"compaction","active":false}))
                    .await?;
            }
            let result = result
                .map(|r| r.entry_id.to_string())
                .map_err(Into::into);
            self.handles.history.view()?;
            Ok(KernelOutcome::Settled(result))
        })
    }
}
