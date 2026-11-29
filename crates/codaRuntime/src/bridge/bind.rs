use super::*;

/// 实际实例创建的候选项；G 负责核实插件发行身份、MCP 配置并送入 C 的 ToolCatalog。
pub struct Candidate {
    pub origin: String,
    pub label: String,
    pub descriptor: ToolDescriptor,
    pub guidelines: Vec<String>,
}
/// 尚不能执行。选择时消费此值，失败或放弃均释放 Bun 中的同一批实例。
pub struct Candidates {
    context: Option<BoundContext>,
    tools: Vec<Candidate>,
}
impl Candidates {
    pub fn tools(&self) -> &[Candidate] {
        &self.tools
    }
    pub async fn select(
        mut self,
        snapshot: &ToolSnapshot,
        cancel: &CancellationToken,
    ) -> Result<BoundContext, BridgeError> {
        let mut ctx = self.context.take().ok_or_else(unavailable)?;
        if snapshot.revision == 0 {
            return Err(unavailable());
        }
        for candidate in &self.tools {
            let Some(reg) = snapshot
                .tools
                .iter()
                .find(|r| r.descriptor.name == candidate.descriptor.name)
            else {
                continue;
            };
            let Some(origin) = bridgeOrigin(reg) else {
                continue;
            };
            let raw = &candidate.descriptor.description;
            let withRules = format!(
                "{}\n\nRules:\n- {}",
                raw.trim(),
                candidate.guidelines.join("\n- ")
            );
            if origin != candidate.origin
                || serde_json::to_value(&reg.descriptor.parameters).ok()
                    != serde_json::to_value(&candidate.descriptor.parameters).ok()
                || (&reg.descriptor.description != raw
                    && (candidate.guidelines.is_empty() || reg.descriptor.description != withRules))
            {
                return Err(BridgeError::Unavailable("候选工具与受信登记不一致".into()));
            }
            ctx.tools.push(BridgeTool {
                label: candidate.label.clone(),
                descriptor: reg.descriptor.clone(),
                origin,
            });
        }
        let names: Vec<_> = ctx
            .tools
            .iter()
            .map(|t| t.descriptor.name.as_str())
            .collect();
        ctx.generation.exchange(Kind::Select,&ctx.contextId,ctx.catalogRevision,json!({"contextId":ctx.contextId,"catalogRevision":ctx.catalogRevision,"names":names}),cancel).await?;
        ctx.revision = snapshot.revision;
        Ok(ctx)
    }
}
impl Generation {
    #[allow(clippy::too_many_arguments)]
    pub async fn discover(
        self: &Arc<Self>,
        target: RunTarget,
        profile: &crate::profile::Profile,
        interactions: Arc<PageInteractions>,
        catalog: &Catalog,
        mut binding: Value,
        cancel: &CancellationToken,
    ) -> Result<Candidates, BridgeError> {
        if catalog.generation != self.id
            || catalog.revision == 0
            || binding["sessionId"].as_str() != Some(&target.sessionId)
            || target.runId.is_empty()
        {
            return Err(unavailable());
        }
        if binding["restricted"].as_bool() != Some(profile.restricted())
            || binding["localClient"].as_bool() != Some(profile.localClient())
            || binding["question"] == true
                && (!profile.hasQuestion()
                    || (interactions.question.is_none() && interactions.singleQuestion.is_none()))
            || !binding["canvas"].is_null()
                && (!profile.hasCanvas() || interactions.canvas.is_none())
            || binding["documents"] == true
                && (!profile.hasWorkbenchBridge() || interactions.workbench.is_none())
            || profile.chatOnly()
            || profile.restricted() && binding["includeMcp"] == true
        {
            return Err(unavailable());
        }
        binding["runId"] = json!(target.runId);
        binding["workspaceAvailable"] = json!(profile.hasWorkspace());
        let contextId = Uuid::new_v4().to_string();
        let context = BoundContext {
            generation: self.clone(),
            contextId: contextId.clone(),
            target,
            interactions,
            catalogRevision: catalog.revision,
            revision: 0,
            tools: vec![],
        };
        let body = self
            .exchange(
                Kind::Bind,
                &contextId,
                catalog.revision,
                json!({"contextId":contextId,"binding":binding,"catalogRevision":catalog.revision}),
                cancel,
            )
            .await?;
        let mut tools = Vec::new();
        for raw in body["tools"].as_array().ok_or_else(unavailable)? {
            let descriptor: ToolDescriptor=serde_json::from_value(json!({"name":raw["name"],"description":raw["description"],"parameters":raw["parameters"]})).map_err(|_|unavailable())?;
            if tools
                .iter()
                .any(|c: &Candidate| c.descriptor.name == descriptor.name)
            {
                return Err(unavailable());
            }
            tools.push(Candidate {
                descriptor,
                origin: raw["origin"].as_str().ok_or_else(unavailable)?.into(),
                label: raw["label"].as_str().ok_or_else(unavailable)?.into(),
                guidelines: serde_json::from_value(raw["rules"].clone())
                    .map_err(|_| unavailable())?,
            });
        }
        Ok(Candidates {
            context: Some(context),
            tools,
        })
    }
    /// Rust 已核实的临时会话身份。使用与绑定相同的代、应答和超时，避免 HTTP 伪造归属。
    pub(crate) async fn temporaryOwner(
        &self,
        id: Uuid,
        body: Value,
        cancel: &CancellationToken,
    ) -> Result<(), BridgeError> {
        self.exchange(Kind::TemporaryOwner, &id.to_string(), 1, body, cancel)
            .await
            .map(|_| ())
    }
    /// 代际内的团队资料/传输调用。release 用于取消长轮询，返回时保留远端确认的状态。
    pub(crate) async fn team(
        &self,
        request: Value,
        cancel: &CancellationToken,
    ) -> Result<Value, BridgeError> {
        self.teamStream(request, cancel, None).await
    }
    pub(crate) async fn teamStream(
        &self,
        request: Value,
        cancel: &CancellationToken,
        events: Option<mpsc::Sender<Value>>,
    ) -> Result<Value, BridgeError> {
        if cancel.is_cancelled() {
            return Err(BridgeError::Cancelled);
        }
        let id = Uuid::new_v4().to_string();
        if let Some(events) = events {
            self.state.lock().teamEvents.insert(id.clone(), events);
        }

        let (reply, mut answer) = oneshot::channel();
        self.state.lock().binds.insert(id.clone(), reply);
        let mut guard = BindGuard {
            generation: self,
            contextId: Some(&id),
            requestId: &id,
        };
        let frame = Envelope {
            requestId: id.clone(),
            ..Envelope::new(Kind::Team, &self.id, request)
        };
        self.write(&frame).await?;
        let result = tokio::select! { result=&mut answer=>result, _=cancel.cancelled()=>{self.release(&id); tokio::time::timeout(Duration::from_secs(18),answer).await.map_err(|_|BridgeError::Unknown("团队取消未获确认".into()))?} };
        guard.contextId.take();
        result
            .map_err(|_| BridgeError::Unknown("团队传输通道已关闭".into()))?
            .and_then(|v| v.get("value").cloned().ok_or_else(unavailable))
    }
    async fn exchange(
        &self,
        kind: Kind,
        contextId: &str,
        revision: u64,
        body: Value,
        cancel: &CancellationToken,
    ) -> Result<Value, BridgeError> {
        let requestId = Uuid::new_v4().to_string();
        let mut guard = BindGuard {
            generation: self,
            contextId: Some(contextId),
            requestId: &requestId,
        };
        let body = self.request(kind, &requestId, body, cancel).await?;
        if body["contextId"] != contextId || body["revision"].as_u64() != Some(revision) {
            return Err(unavailable());
        }
        guard.contextId.take();
        Ok(body)
    }

    /// 请 Bun 按当前磁盘重读一次插件目录。目录帧先于应答发出、同一控制线按序处理，
    /// 返回时 `catalog()` 即本次结果。插件安装状态的写入方不必逐个通知工具桥。
    pub(crate) async fn refreshCatalog(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Option<Catalog>, BridgeError> {
        let requestId = Uuid::new_v4().to_string();
        let _guard = BindGuard {
            generation: self,
            contextId: None,
            requestId: &requestId,
        };
        self.request(Kind::Refresh, &requestId, json!({}), cancel)
            .await?;
        Ok(self.catalog())
    }

    /// 发一帧并等唯一应答；调用方持有 `BindGuard` 负责清理等待项。
    async fn request(
        &self,
        kind: Kind,
        requestId: &str,
        body: Value,
        cancel: &CancellationToken,
    ) -> Result<Value, BridgeError> {
        let (reply, answer) = oneshot::channel();
        self.state.lock().binds.insert(requestId.to_owned(), reply);
        let frame = Envelope {
            requestId: requestId.to_owned(),
            ..Envelope::new(kind, &self.id, body)
        };
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(BridgeError::Cancelled),
            _ = tokio::time::sleep(bindTimeout) => Err(unavailable()),
            outcome = async { self.write(&frame).await?; answer.await.unwrap_or_else(|_| Err(unavailable())) } => outcome,
        }
    }
}
struct BindGuard<'a> {
    generation: &'a Generation,
    contextId: Option<&'a str>,
    requestId: &'a str,
}
impl Drop for BindGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.generation.state.lock();
        state.binds.remove(self.requestId);
        state.teamEvents.remove(self.requestId);
        if let Some(chunks) = state.chunks.remove(&(self.requestId.to_owned(), 1)) {
            state.buffered -= chunks.bytes.len();
        }
        drop(state);
        if let Some(context) = self.contextId {
            self.generation.release(context);
        }
    }
}
