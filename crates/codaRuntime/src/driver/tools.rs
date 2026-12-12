use super::*;
use crate::approval::{ApprovedCall, ToolCall, redactResult};
use coda_contracts::{KernelContent, KernelToolResult};

/// 工具执行过程中的增量进度回调。
pub type UpdateSink = Arc<dyn Fn(KernelToolResult) + Send + Sync>;

/// 只由实际登记的 Rust 执行器声明。插件清单、同名工具及模型参数不提供此权限。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToolEffect {
    ReadOnly,
    Session,
    External,
}
impl ToolEffect {
    pub(crate) fn files(name: &str) -> Self {
        match name {
            "read" | "ls" | "glob" | "grep" => Self::ReadOnly,
            _ => Self::External,
        }
    }
}

#[async_trait]
pub trait ApprovedExecutor: Send + Sync {
    fn effect(&self, _name: &str) -> ToolEffect {
        ToolEffect::External
    }
    fn changesBinding(&self, _call: &ToolCall) -> bool {
        false
    }
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        update: UpdateSink,
    ) -> Result<KernelToolResult>;
}
struct Entry {
    descriptor: Value,
    definition: e::ToolDefinition,
    validator: Arc<jsonschema::Validator>,
    executor: Arc<dyn ApprovedExecutor>,
}
pub struct DriverTools {
    pub revision: u64,
    entries: Vec<Entry>,
}
impl DriverTools {
    pub fn new(revision: u64) -> Self {
        Self {
            revision,
            entries: Vec::new(),
        }
    }
    pub fn insert(&mut self, descriptor: Value, executor: Arc<dyn ApprovedExecutor>) -> Result<()> {
        let mut definition: e::ToolDefinition = serde_json::from_value(descriptor.clone())?;
        // 契约的 KernelRecord 用 HashMap 存参数。只稳定模型副本的根键，保留 properties 顺序。
        definition.parameters.sort_keys();
        ensure!(
            !definition.name.trim().is_empty()
                && !self
                    .entries
                    .iter()
                    .any(|e| e.definition.name == definition.name),
            "INVALID_TOOL_REGISTRATION"
        );
        let validator = Arc::new(
            jsonschema::validator_for(&json!(definition.parameters))
                .map_err(|_| anyhow!("INVALID_TOOL_SCHEMA"))?,
        );
        self.entries.push(Entry {
            descriptor,
            definition,
            validator,
            executor,
        });
        Ok(())
    }
    pub fn descriptors(&self) -> Vec<Value> {
        self.entries.iter().map(|e| e.descriptor.clone()).collect()
    }
}

pub fn toolResult(mut value: Value) -> Result<KernelToolResult> {
    ensure!(value.is_object(), "INVALID_TOOL_RESULT");
    let mut details = value
        .get_mut("details")
        .map(Value::take)
        .unwrap_or_default();
    if value.get("usage").is_some() || details.get("codaHostToolResult").is_some() {
        details = json!({"codaHostToolResult":1,"details":details});
        if let Some(usage) = value.get("usage") {
            details["usage"] = usage.clone();
        }
    }
    let mut wire = json!({"content":value["content"],"details":details});
    if let Some(flag) = value.get("isError") {
        wire["isError"] = flag.clone();
    }
    Ok(serde_json::from_value(wire)?)
}
/// 契约块经内核的同一映射转换；媒体路径随后由内核的 `CheckedTools` 核对。
fn embedded(result: KernelToolResult) -> Result<e::ToolResult> {
    Ok(e::ToolResult {
        content: result
            .content
            .into_iter()
            .map(coda_kernel::media::content)
            .collect::<std::result::Result<_, _>>()?,
        details: result.details.0,
        is_error: result.is_error.unwrap_or(false),
    })
}
fn formatSchemaErrors(
    name: &str,
    validator: &jsonschema::Validator,
    params: &Value,
) -> Option<String> {
    let mut details = Vec::new();
    for err in validator.iter_errors(params).take(5) {
        let path = err.instance_path().to_string();
        let loc = if path.is_empty() {
            "根参数".to_owned()
        } else {
            format!("字段 {path}")
        };
        let mut msg = err.to_string();
        if msg.chars().count() > 160 {
            msg = format!("{}...", msg.chars().take(160).collect::<String>());
        }
        details.push(format!("{loc}：{msg}"));
    }
    if details.is_empty() {
        return None;
    }
    Some(format!(
        "「{name}」调用参数不符合 schema 要求：{}。请按参数定义修正后重试。",
        details.join("；")
    ))
}

pub(super) struct DeniedCall {
    name: String,
    params: Value,
    revision: u64,
    message: String,
}
pub(super) struct Callbacks {
    pub(super) history: std::sync::OnceLock<history::WeakHistory>,
    pub(super) single: bool,
    pub(super) toolFailure: parking_lot::Mutex<Option<String>>,
    pub(super) deniedCalls: parking_lot::Mutex<std::collections::HashMap<String, DeniedCall>>,
    pub(super) singleImages: parking_lot::Mutex<std::collections::HashMap<String, Value>>,
    pub(super) session: String,
    pub(super) activeRun: parking_lot::RwLock<String>,
    pub(super) approval: Arc<TurnApproval>,
    pub(super) tools: parking_lot::RwLock<Arc<DriverTools>>,
    pub(super) host: Arc<dyn DriverHost>,
    pub(super) cancel: CancellationToken,
}
impl Callbacks {
    fn history(&self) -> Result<DriverHistory> {
        self.history
            .get()
            .and_then(|h| h.upgrade())
            .ok_or_else(|| anyhow!("SESSION_CLOSED"))
    }
    fn deny(&self, call: ToolCall, message: String) {
        self.deniedCalls.lock().insert(
            call.toolCallId,
            DeniedCall {
                name: call.name,
                params: call.params,
                revision: call.revision,
                message,
            },
        );
    }
    fn current(&self, session: &str, run: &str) -> Result<Arc<DriverTools>> {
        ensure!(
            session == self.session && *self.activeRun.read() == run && !self.cancel.is_cancelled(),
            "STALE_RUN"
        );
        Ok(self.tools.read().clone())
    }
    fn lookup(
        &self,
        call: &e::Invocation,
    ) -> Result<(
        ToolCall,
        Arc<dyn ApprovedExecutor>,
        Arc<jsonschema::Validator>,
    )> {
        let tools = self.current(&call.session_id, &call.run_id)?;
        let tool = tools
            .entries
            .iter()
            .find(|entry| entry.definition.name == call.call.name)
            .ok_or_else(|| anyhow!("TOOL_NOT_ACTIVE"))?;
        Ok((
            ToolCall {
                toolCallId: call.call.id.clone(),
                name: call.call.name.clone(),
                label: tool.descriptor["label"].as_str().map(String::from),
                params: Value::Object(call.call.args.clone()),
                revision: tools.revision,
            },
            tool.executor.clone(),
            tool.validator.clone(),
        ))
    }
}
impl e::ToolHost for Callbacks {
    fn definitions(&self, session: &str, run: &str) -> Result<Vec<e::ToolDefinition>> {
        Ok(self
            .current(session, run)?
            .entries
            .iter()
            .map(|t| t.definition.clone())
            .collect())
    }
    fn review<'a>(
        &'a self,
        call: &'a e::Invocation,
        cancel: CancellationToken,
    ) -> e::BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let (call, executor, validator) = self.lookup(call)?;
            self.host.beforeAction(&cancel).await?;
            if let Some(message) = formatSchemaErrors(&call.name, &validator, &call.params) {
                // 参数不合 schema 时不进入 reviewToolCall 策略审查与授权签发，直接交由 execute 回传错误结果。
                self.deniedCalls.lock().insert(
                    call.toolCallId,
                    DeniedCall {
                        name: call.name,
                        params: call.params,
                        revision: call.revision,
                        message,
                    },
                );
                return Ok(true);
            }
            match self
                .history()?
                .checkCall(&call, executor.effect(&call.name), self.host.as_ref())
            {
                Err(KernelError("TOOL_ALREADY_APPLIED")) => {
                    self.deny(call, "主人已核实该操作已生效，已跳过重复执行。如主人确需再次执行相同操作，请让主人在新会话中重新授权。".into());
                    return Ok(true);
                }
                result => result?,
            }
            let reviewed = self.approval.review(&call, &cancel).await;
            ensure!(!cancel.is_cancelled(), "ABORTED");
            if let Err(denied) = reviewed {
                if denied.isToolError() {
                    // 策略硬拦截、主人点拒绝/取消或无提问通道：不签发许可，
                    // 由 execute 直接回传中文拒绝原因作为工具错误结果，避免内核写入裸 TOOL_DENIED 并强行中断整轮。
                    self.deny(call, denied.to_string());
                    return Ok(true);
                }
                *self.toolFailure.lock() = Some(denied.to_string());
                return Ok(false);
            }
            Ok(true)
        })
    }
    fn execute<'a>(
        &'a self,
        call: &'a e::Invocation,
        update: &'a (dyn Fn(e::ToolResult) -> Result<()> + Send + Sync),
        cancel: CancellationToken,
    ) -> e::BoxFuture<'a, Result<e::ToolResult>> {
        Box::pin(async move {
            let run = &call.run_id;
            let (call, executor, validator) = self.lookup(call)?;
            if let Some(denied) = self.deniedCalls.lock().remove(&call.toolCallId) {
                ensure!(!cancel.is_cancelled(), "ABORTED");
                ensure!(
                    denied.name == call.name
                        && denied.params == call.params
                        && denied.revision == call.revision,
                    "TOOL_DENIAL_MISMATCH"
                );
                return embedded(redactResult(KernelToolResult {
                    content: vec![KernelContent::Text {
                        text: denied.message,
                    }],
                    details: coda_contracts::KernelJson(Value::Null),
                    is_error: Some(true),
                }));
            }
            if let Some(message) = formatSchemaErrors(&call.name, &validator, &call.params) {
                return embedded(redactResult(KernelToolResult {
                    content: vec![KernelContent::Text { text: message }],
                    details: coda_contracts::KernelJson(Value::Null),
                    is_error: Some(true),
                }));
            }
            let guard = self.host.enterAction(&cancel).await?;
            self.host.beforeAction(&cancel).await?;
            self.host
                .beforeToolStart(&call.name, &call.toolCallId)
                .await;
            let mut approved = self.approval.take(&call)?;
            approved.checkActive()?;
            let history = self.history()?;
            let dispatch = history.start(
                run,
                &call,
                executor.effect(&call.name),
                self.host.as_ref(),
            )?;
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let child = cancel.child_token();
            if let Some(dispatch) = &dispatch {
                // pending 写入期间可能停止或撤权。尚未交给执行器时，合成回执可明确标记未派发。
                ensure!(
                    !self.cancel.is_cancelled() && !cancel.is_cancelled(),
                    "ABORTED"
                );
                approved.checkActive()?;
                approved.trackDispatch(dispatch.clone());
            }
            let execute = executor.execute(
                approved,
                child.clone(),
                Arc::new(move |result| {
                    let _ = tx.send(result);
                }),
            );
            tokio::pin!(execute);
            let mut failed = None;
            let mut updates = true;
            let mut deliver = |result| {
                if failed.is_none()
                    && let Err(error) = embedded(redactResult(result)).and_then(update)
                {
                    child.cancel();
                    failed = Some(error);
                }
            };
            let result = loop {
                tokio::select! {biased;
                    result=&mut execute=>break result,
                    part=rx.recv(),if updates=>if let Some(part)=part {deliver(part)}else{updates=false;},
                }
            };
            while let Ok(part) = rx.try_recv() {
                deliver(part);
            }
            drop(guard);
            if let Some(error) = failed {
                return Err(error);
            }
            if let Some(dispatch) = &dispatch {
                let changed = executor.changesBinding(&call)
                    && result.as_ref().is_ok_and(|r| r.is_error != Some(true));
                if self.cancel.is_cancelled()
                    || !self.approval.receiptActive(&call, &child, changed)
                {
                    dispatch.uncertain();
                }
            }
            let result = redactResult(result?);
            if !result
                .content
                .iter()
                .any(|p| matches!(p, KernelContent::Image { .. }))
            {
                self.host.afterToolExecuted(&call.name).await;
                return embedded(result);
            }
            let host = self.host.clone();
            let scope = child.clone();
            let raw = self.single.then(|| json!(&result));
            let saved = tokio::task::spawn_blocking(move || {
                let (_, projection) = host.projection(history)?;
                images::pack(result, projection.files(), &scope)
            })
            .await??;
            if let Some(raw) = raw {
                self.singleImages.lock().insert(call.toolCallId, raw);
            }
            self.host.afterToolExecuted(&call.name).await;
            embedded(saved)
        })
    }
}
