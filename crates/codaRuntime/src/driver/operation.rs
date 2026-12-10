use super::*;
use crate::{
    context::{
        CompactEvent, KernelOutcome, PromptHost, RequestBoundary, RequestHost, RequestSnapshot,
    },
    events::EventMapper,
};
use coda_contracts::{CompactSession, KernelEvent, KernelEventReason};
use coda_kernel::RunFrame;
use parking_lot::RwLock;
use tokio::sync::Mutex;

#[derive(Clone, Debug)]
struct ModelFailureSnapshot {
    code: Option<String>,
    message: Option<String>,
    noCharge: bool,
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
            if req.purpose == e::RequestPurpose::Generation {
                let op = self
                    .operation
                    .read()
                    .upgrade()
                    .ok_or_else(|| anyhow!("RUN_ENDED"))?;
                op.delivered().await?;
            }
            *self.lastModelFailure.lock() = None;
            let result = self.get()?.complete(req, emit, cancel).await;
            if let Err(ref err) = result
                && let Some(detail) = coda_kernel::transport::proxyFailureDetail(err)
            {
                let mapped = coda_core::desktopAccount::mapGatewayErrorMessage(
                    detail.status.as_u16(),
                    detail.code,
                    detail.message,
                    detail.retryAfterSecs,
                );
                *self.lastModelFailure.lock() = Some(ModelFailureSnapshot {
                    code: detail.code.map(str::to_owned),
                    message: mapped,
                    noCharge: detail.noCharge,
                });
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
    ) -> Result<()> {
        let mut mapper = EventMapper::new(self.target);
        let mut error = None;
        let mut lastNoCharge = false;
        let mut aborted = false;
        loop {
            let mut frame = tokio::select! {biased;_=self.cancel.cancelled(),if !aborted=>{aborted=true;mapper.markCancelled();self.kernel.abort(&self.session,runId).await;continue;},frame=rx.recv()=>frame.ok_or(KernelError("KERNEL_WORKER"))?};
            if !boundary.observeFrame(&mut frame).await? {
                continue;
            }
            if let RunFrame::Event(KernelEvent::Error { code, message }) = &mut frame {
                if matches!(code.as_str(), "TOOL_DENIED" | "TOOL_EXECUTION")
                    && let Some(reason) = self.handles.callbacks.toolFailure.lock().take()
                {
                    *message = reason;
                } else if let Some(failure) = self.transport.lastModelFailure.lock().take() {
                    if let Some(mapped) = failure.message {
                        *message = mapped;
                    }
                    if let Some(errCode) = failure.code
                        && (code.is_empty()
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
                    lastNoCharge = failure.noCharge;
                }
            }
            let done = match &frame {
                RunFrame::Event(KernelEvent::Error { code, message }) => {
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
                        other => anyhow!("{other}: {message}"),
                    });
                    None
                }
                RunFrame::Event(KernelEvent::Done { reason }) => Some(*reason),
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
            let mut cursor = self.cursor.lock().await;
            let events = self
                .handles
                .steering
                .publicFrames(frame, &mut mapper, &mut cursor)
                .map_err(|e| anyhow!(e.message))?;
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
                    event["stats"] = work.detail("", leaf.as_deref())?["stats"].clone();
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
        Box::pin(self.host.beforeAction(cancel))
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
        Box::pin(async move {
            *self.transport.active.write() = Some(boundary.clone());
            let attempt = self.attempt.fetch_add(1, Ordering::AcqRel);
            let mut options = self.options.clone();
            if attempt > 0 {
                let nextId = uuid::Uuid::new_v4().to_string();
                options.run_id = nextId.try_into()?;
                *self.handles.callbacks.activeRun.write() = options.run_id.to_string();
                if self.handles.history.hasDeliveredInitialUser() {
                    self.handles.history.suppressNextUser();
                }
            }
            let id = options.run_id.to_string();
            let mut rx = self
                .handles
                .steering
                .startRun(options, self.max)
                .await
                .map_err(|e| anyhow!(e.message))?;
            let result = self.consume(&id, &boundary, &mut rx).await;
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
            let result = self
                .kernel
                .compact(compact, tokens)
                .await
                .map(|r| r.entry_id.to_string())
                .map_err(Into::into);
            self.handles.history.view()?;
            Ok(KernelOutcome::Settled(result))
        })
    }
}
