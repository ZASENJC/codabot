use super::*;

/// 一次回合绑定的旧 ToolContext。回合结束时丢弃即释放（Bun 取消其上仍在运行的调用）。
pub struct BoundContext {
    pub(super) generation: Arc<Generation>,
    pub(super) contextId: String,
    pub(super) target: RunTarget,
    pub(super) interactions: Arc<PageInteractions>,
    pub(super) catalogRevision: u64,
    pub(super) revision: u64,
    pub(super) tools: Vec<BridgeTool>,
}

impl Drop for BoundContext {
    fn drop(&mut self) {
        self.generation.release(&self.contextId);
    }
}

/// 执行请求；deadline 到时按取消处理。
pub type UpdateSink = Arc<dyn Fn(KernelToolResult) + Send + Sync>;
pub struct Execution {
    pub approved: ApprovedCall,
    pub deadline: Duration,
    pub onUpdate: UpdateSink,
}

struct SlotGuard<'a> {
    generation: &'a Generation,
    requestId: String,
    scope: CancellationToken,
    stop: Option<Envelope>,
}
impl Drop for SlotGuard<'_> {
    fn drop(&mut self) {
        self.scope.cancel();
        if let Some(stop) = &self.stop {
            self.generation.post(stop);
        }
        let mut state = self.generation.state.lock();
        state.calls.remove(&self.requestId);
        let stale: Vec<_> = state
            .chunks
            .keys()
            .filter(|(id, _)| id == &self.requestId)
            .cloned()
            .collect();
        for key in stale {
            if let Some(dropped) = state.chunks.remove(&key) {
                state.buffered = state.buffered.saturating_sub(dropped.bytes.len());
            }
        }
    }
}

impl BoundContext {
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn tools(&self) -> &[BridgeTool] {
        &self.tools
    }
    pub fn generation(&self) -> &str {
        &self.generation.id
    }

    fn frame(&self, approved: &ApprovedCall, requestId: &str, kind: Kind, body: Value) -> Envelope {
        Envelope {
            sessionId: approved.sessionId().to_owned(),
            runId: approved.runId().to_owned(),
            requestId: requestId.into(),
            toolCallId: approved.toolCallId().to_owned(),
            ..Envelope::new(kind, &self.generation.id, body)
        }
    }

    /// 在 Bun 中执行一次已审定的旧工具调用。每个 requestId 只有一个终态；结果经许可统一脱敏。
    pub async fn execute(
        &self,
        request: Execution,
        cancel: &CancellationToken,
    ) -> Result<KernelToolResult, BridgeError> {
        let generation = &self.generation;
        if generation.sender().is_none() {
            return Err(unavailable());
        }
        let Execution {
            approved,
            deadline,
            onUpdate,
        } = request;
        let approved = Arc::new(approved);
        let deadline = deadline.min(Duration::from_millis(i32::MAX as u64));
        let deadlineAt = tokio::time::Instant::now() + deadline;
        let deadlineMs = nowMs() + deadline.as_millis() as u64;
        let rejected = || BridgeError::Rejected {
            code: "inactive".into(),
            message: "工具许可与上下文不符或已过期".into(),
        };
        let mut serial = tokio::select! { biased;
            _ = cancel.cancelled() => return Err(BridgeError::Cancelled),
            _ = approved.cancelled() => return Err(BridgeError::Cancelled),
            _ = tokio::time::sleep_until(deadlineAt) => return Err(rejected()),
            guard = generation.serial.lock() => guard,
        };
        if self.target.sessionId != approved.sessionId()
            || self.target.runId != approved.runId()
            || self.revision != approved.revision()
            || generation
                .catalog()
                .is_none_or(|c| c.revision != self.catalogRevision)
        {
            return Err(rejected());
        }
        let tool = self
            .tools
            .iter()
            .find(|t| t.descriptor.name.as_str() == approved.name())
            .ok_or_else(rejected)?;
        let ownerQuestion = approved.name() == "askUser" && tool.origin == "plugin:askUser";
        *serial = serial
            .checked_add(1)
            .filter(|n| *n < (1 << 53))
            .ok_or_else(unavailable)?;
        let requestId = serial.to_string();
        let (events, mut inbound) = mpsc::channel(eventCapacity);
        let (terminal, mut ended) = oneshot::channel();
        let scope = cancel.child_token();
        generation.state.lock().calls.insert(
            requestId.clone(),
            CallSlot {
                sessionId: approved.sessionId().to_owned(),
                runId: approved.runId().to_owned(),
                toolCallId: approved.toolCallId().to_owned(),
                contextId: self.contextId.clone(),
                lastSeq: 0,
                scope: scope.clone(),
                deadline: deadlineAt,
                approved: approved.clone(),
                events,
                onUpdate,
                terminal: Some(terminal),
            },
        );
        let guard = SlotGuard {
            generation,
            requestId: requestId.clone(),
            scope,
            stop: None,
        };
        let body = json!({"contextId": self.contextId, "catalogRevision": self.catalogRevision,
            "toolName": approved.name(), "args": approved.params(), "deadlineMs": deadlineMs});
        let execute = self.frame(&approved, &requestId, Kind::Execute, body);
        let sender = generation.sender().ok_or_else(unavailable)?;
        for line in wire::encode(&execute).ok_or_else(rejected)? {
            let reserved = tokio::select! {biased;
                _ = cancel.cancelled() => return Err(BridgeError::Cancelled),
                _ = approved.cancelled() => return Err(BridgeError::Cancelled),
                _ = generation.revoked.cancelled() => return Err(unavailable()),
                _ = tokio::time::sleep_until(deadlineAt) => return Err(rejected()),
                slot = sender.reserve() => slot.map_err(|_|unavailable())?,
            };
            approved.checkActive().map_err(|_| rejected())?;
            if cancel.is_cancelled() || nowMs() >= deadlineMs {
                return Err(rejected());
            }
            reserved.send(line);
        }
        drop(serial);
        let stop = Envelope {
            seq: (1 << 53) - 1,
            ..self.frame(&approved, &requestId, Kind::Cancel, json!({}))
        };
        let mut guard = guard;
        guard.stop = Some(stop.clone());
        let mut ackBy: Option<tokio::time::Instant> = None;
        loop {
            let stopping = ackBy;
            let ackWait = async move {
                match stopping {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                biased;
                end = &mut ended => {return match end.unwrap_or(Terminal::Unknown("调用记录已丢失".into())) {
                    Terminal::Result(_, _) if ackBy.is_some() => Err(BridgeError::Unknown("取消未获确认".into())),
                    Terminal::Result(result, notCreated) => { guard.stop.take(); Ok(approved.finish(result, notCreated)) },
                    Terminal::Rejected { code, message } => { guard.stop.take(); Err(BridgeError::Rejected { code, message }) },
                    Terminal::Cancelled => {guard.stop.take(); Err(BridgeError::Cancelled)},
                    Terminal::Unknown(message) => Err(BridgeError::Unknown(message)),
                };},
                _ = generation.revoked.cancelled() => {
                    return Err(BridgeError::Unknown("桌面服务已断开".into()));
                }
                _ = ackWait => return Err(BridgeError::Unknown("取消未获确认".into())),
                _ = async {tokio::select!{_ = cancel.cancelled()=>{}, _ = approved.cancelled()=>{}, _ = tokio::time::sleep_until(deadlineAt)=>{}}}, if ackBy.is_none() => {
                    guard.scope.cancel();
                    let at = tokio::time::Instant::now() + cancelAckTimeout;
                    ackBy = Some(at);
                    if !matches!(tokio::time::timeout_at(at,generation.write(&stop)).await,Ok(Ok(()))) {
                        return Err(BridgeError::Unknown("取消请求未能送达".into()));
                    }
                }
                event = inbound.recv() => match event {
                    None => return Err(BridgeError::Unknown("交互通道已关闭".into())),
                    Some(_) if guard.scope.is_cancelled() => {},
                    Some(Inbound::Interaction { kind, interactionId, seq, body }) => {
                        self.spawnInteraction(approved.clone(), ownerQuestion, &requestId, &guard.scope, self.interactions.clone(), kind, interactionId, seq, body);
                    }
                },
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn spawnInteraction(
        &self,
        approved: Arc<ApprovedCall>,
        ownerQuestion: bool,
        requestId: &str,
        scope: &CancellationToken,
        handler: Arc<PageInteractions>,
        kind: InteractionKind,
        interactionId: String,
        seq: u64,
        body: Value,
    ) {
        let generation = self.generation.clone();
        let reply = Envelope {
            seq,
            ..self.frame(&approved, requestId, Kind::Answer, Value::Null)
        };
        let scope = scope.clone();
        tokio::spawn(async move {
            let outcome = tokio::select! {
                biased;
                _ = scope.cancelled() => return,
                outcome = handler.handle(kind, &approved, ownerQuestion, body, &scope) => outcome,
            };
            let body = match outcome {
                Ok(value) => json!({"interactionId": interactionId, "value": value}),
                Err(error) => json!({"interactionId": interactionId, "error": error}),
            };
            let frame = Envelope { body, ..reply };
            tokio::select! {biased; _ = scope.cancelled()=>{}, _ = generation.write(&frame)=>{} }
        });
    }
}
