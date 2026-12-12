use crate::{
    embedded::{BoxFuture, CancellationToken, ModelTransport, SessionStore},
    history,
    kernel::{KernelError, Operation, Record, Result},
    media,
    run::{c3Model, usage},
};
use coda_contracts::KernelModel;
use coda_protocol::embedded::{
    Block, Content, Entry, Message, ModelDelta, ModelReply, ModelRequest, Snapshot,
};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum DispatchState {
    Prepared,
    Sent,
    Uncertain,
    Received,
    Saved,
}

/// 串行派发中的唯一凭据。只在本机传递，工具的 details、错误标志和文本均无权签发回执。
pub struct ToolDispatch {
    intentId: String,
    callId: String,
    name: String,
    state: Mutex<DispatchState>,
}
impl ToolDispatch {
    pub fn intentId(&self) -> &str {
        &self.intentId
    }
    pub fn sent(&self) {
        *self.state.lock() = DispatchState::Sent;
    }
    pub fn uncertain(&self) {
        *self.state.lock() = DispatchState::Uncertain;
    }
    pub fn saved(&self) -> bool {
        *self.state.lock() == DispatchState::Saved
    }
    pub(crate) fn received(&self, id: &str, name: &str) {
        let mut state = self.state.lock();
        if self.callId == id && self.name == name && *state == DispatchState::Sent {
            *state = DispatchState::Received;
        }
    }

    // 只有最终回调通过媒体检查才是权威回执。回调失败时嵌入引擎也会合成同形错误行。
    fn annotate(&self, row: &mut Value) -> bool {
        if row["type"] != "toolResult" || row["callId"] != self.callId || row["name"] != self.name {
            return false;
        }
        let outcome = match *self.state.lock() {
            DispatchState::Prepared => "notDispatched",
            DispatchState::Received => "completed",
            _ => "unknown",
        };
        row["metadata"]["kernel"] = json!({"intentId":self.intentId,"outcome":outcome});
        outcome != "unknown"
    }
}

impl crate::Kernel {
    /// 此时引擎已保存助手意图，尚未派发。只核对该批原始行，不反复反序列化整份历史。
    pub fn prepareDispatch(
        &self,
        sessionId: &str,
        runId: &str,
        callId: &str,
        name: &str,
        params: &Value,
    ) -> Result<Arc<ToolDispatch>> {
        let session = self.opened(sessionId)?;
        if !matches!(&*session.operation.lock(), Operation::Run { id, .. } if id == runId) {
            return Err(KernelError("UNKNOWN_RUN"));
        }
        let mut record = session.record.lock();
        if record.dispatch.is_some() {
            return Err(KernelError("TOOL_RECOVERY_REQUIRED"));
        }
        let mismatch = KernelError("TOOL_INTENT_MISMATCH");
        let line = record
            .tree
            .entries()
            .nth(record.intent.ok_or(mismatch)?)
            .ok_or(mismatch)?;
        let row: Value = serde_json::from_str(line).map_err(|_| mismatch)?;
        let mut calls = row["content"]
            .as_array()
            .ok_or(mismatch)?
            .iter()
            .filter(|b| b["type"] == "toolCall" && b["callId"] == callId);
        let call = calls.next().ok_or(mismatch)?;
        if calls.next().is_some() || call["name"] != name || &call["args"] != params {
            return Err(mismatch);
        }
        let dispatch = Arc::new(ToolDispatch {
            intentId: row["id"].as_str().ok_or(mismatch)?.to_owned(),
            callId: callId.to_owned(),
            name: name.to_owned(),
            state: Mutex::new(DispatchState::Prepared),
        });
        record.dispatch = Some(dispatch.clone());
        Ok(dispatch)
    }
}

/// 仅在引擎已独占该会话且本轮实际请求通过预检后，记录该次写入的审计字段。
#[derive(Clone)]
struct RequestAudit {
    model: KernelModel,
    thinking: Option<String>,
    tokensBefore: Option<u64>,
    purpose: crate::embedded::RequestPurpose,
    runId: Option<String>,
    definitions: Arc<Vec<crate::embedded::ToolDefinition>>,
    validators: Arc<HashMap<String, jsonschema::Validator>>,
}
pub(crate) struct Store {
    id: String,
    workspace: Arc<str>,
    record: Arc<Mutex<Record>>,
    model: Arc<dyn ModelTransport>,
    audit: Mutex<Option<RequestAudit>>,
    operation: Arc<Mutex<Operation>>,
}
impl Store {
    pub fn new(
        id: &str,
        workspace: Arc<str>,
        record: Arc<Mutex<Record>>,
        model: Arc<dyn ModelTransport>,
        operation: Arc<Mutex<Operation>>,
    ) -> Self {
        Self {
            id: id.to_owned(),
            workspace,
            record,
            model,
            audit: Mutex::new(None),
            operation,
        }
    }
    fn checkSession(&self, id: &str) -> Result<()> {
        if self.id == id {
            Ok(())
        } else {
            Err(KernelError("UNKNOWN_SESSION"))
        }
    }
    // 独立压缩在读取 C3 时已排除运行上下文。轮内压缩接收的是内核生成的 User 投影，
    // 只能按本轮已确认的位置与完整内容排除快照，不能按正文查找用户消息。
    fn modelRequest<'a>(&self, request: &'a ModelRequest) -> Result<Cow<'a, ModelRequest>> {
        let mut projected = Cow::Borrowed(request);
        if request.purpose == crate::embedded::RequestPurpose::Compaction
            && let Some(run) = &request.run_id
        {
            let index = match &*self.operation.lock() {
                Operation::Run {
                    id, runtimeContext, ..
                } if id == run => {
                    let Some((index, ctx)) = runtimeContext else {
                        return Ok(projected);
                    };
                    if !matches!(request.messages.get(*index), Some(Message::User { content }) if content == &ctx.content)
                    {
                        return Err(KernelError("INVALID_CONTEXT_PROJECTION"));
                    }
                    *index
                }
                _ => return Err(KernelError("UNKNOWN_RUN")),
            };
            projected.to_mut().messages.remove(index);
        }
        Ok(projected)
    }
}

// 与 NoHumanCode 的 model_projection 保持一致：连续的中止标记会合入前一个助手块。
fn projectedPosition(messages: &[Message]) -> usize {
    messages.len()
        - messages
            .windows(2)
            .filter(|pair| {
                matches!(
                    pair,
                    [
                        Message::Assistant { .. } | Message::Aborted { .. },
                        Message::Aborted { .. }
                    ]
                )
            })
            .count()
}
impl ModelTransport for Store {
    fn before_request<'a>(
        &'a self,
        request: &'a ModelRequest,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, anyhow::Result<crate::embedded::CompactionDecision>> {
        Box::pin(async move {
            self.checkSession(&request.session_id)?;
            self.model.before_request(request, cancel).await
        })
    }
    fn preflight(&self, request: &ModelRequest) -> anyhow::Result<()> {
        self.checkSession(&request.session_id)?;
        if request.tools.len() > 256 {
            return Err(KernelError("TOO_MANY_TOOLS").into());
        }
        let cached = self
            .audit
            .lock()
            .as_ref()
            .filter(|a| a.runId == request.run_id && *a.definitions == request.tools)
            .map(|a| (a.definitions.clone(), a.validators.clone()));
        let (definitions, validators) = match cached {
            Some(validators) => validators,
            None => {
                let mut validators = HashMap::new();
                for tool in &request.tools {
                    let schema = jsonschema::validator_for(&json!(tool.parameters))
                        .map_err(|_| KernelError("INVALID_TOOL_SCHEMA"))?;
                    validators.insert(tool.name.clone(), schema);
                }
                (Arc::new(request.tools.clone()), Arc::new(validators))
            }
        };
        if let Operation::Run { id, started, .. } = &mut *self.operation.lock()
            && request.run_id.as_ref() == Some(id)
        {
            *started = true;
        }
        if let Err(error) = self.model.preflight(self.modelRequest(request)?.as_ref()) {
            if let Some(typed) = error.downcast_ref::<KernelError>()
                && let Operation::Run { id, inputError, .. } = &mut *self.operation.lock()
                && request.run_id.as_ref() == Some(id)
            {
                *inputError = Some(*typed);
            }
            return Err(error);
        }
        // 统计来自受信宿主的当前分支，与生成摘要的无工具请求有不同的系统提示和历史。
        let tokensBefore = match *self.operation.lock() {
            Operation::Compact(tokens) if request.run_id.is_none() => Some(tokens),
            _ => None,
        };
        *self.audit.lock() = Some(RequestAudit {
            model: c3Model(&request.model)?,
            thinking: request.settings.thinking_level.clone(),
            runId: request.run_id.clone(),
            definitions,
            validators,
            tokensBefore,
            purpose: request.purpose,
        });
        Ok(())
    }
    fn complete<'a>(
        &'a self,
        request: &'a ModelRequest,
        emit: &'a (dyn Fn(ModelDelta) -> anyhow::Result<()> + Send + Sync),
        cancel: CancellationToken,
    ) -> BoxFuture<'a, anyhow::Result<ModelReply>> {
        Box::pin(async move {
            let request = self.modelRequest(request)?;
            let reply = self.model.complete(request.as_ref(), emit, cancel).await?;
            // 来源四：模型回复的助手块。
            media::checkBlocks(&self.workspace, &reply.blocks)?;
            let audit = self.audit.lock();
            let audit = audit.as_ref().ok_or(KernelError("MISSING_MODEL_AUDIT"))?;
            for block in &reply.blocks {
                if let Block::ToolCall { call } = block
                    && !audit.validators.contains_key(&call.name)
                {
                    return Err(KernelError("UNDECLARED_TOOL").into());
                }
            }
            Ok(reply)
        })
    }
}
/// 与嵌入内核的 validate_history 同步。只修末尾缺少回执的批次，歧义或中间断裂交给内核拒绝。
fn interruptedToolRows(messages: &[Message]) -> Result<Vec<Value>> {
    let mut seen = HashSet::new();
    let mut pending = HashMap::new();
    let mut trailingContext = None;
    for message in messages {
        match message {
            Message::Tool { call_id, name, .. } => {
                if trailingContext.is_some()
                    || pending.remove(call_id).map(|(_, expected)| expected) != Some(name)
                {
                    return Ok(Vec::new());
                }
            }
            Message::Custom(ctx)
                if !pending.is_empty() && ctx.custom_type == "codaRuntimeContext" =>
            {
                trailingContext = Some(message);
            }
            _ if !pending.is_empty() => return Ok(Vec::new()),
            Message::Assistant { blocks } => {
                for (index, block) in blocks.iter().enumerate() {
                    if let Block::ToolCall { call } = block {
                        if call.id.trim().is_empty()
                            || call.name.trim().is_empty()
                            || !seen.insert(&call.id)
                        {
                            return Ok(Vec::new());
                        }
                        pending.insert(&call.id, (index, &call.name));
                    }
                }
            }
            _ => {}
        }
    }
    let mut missing: Vec<_> = pending.into_iter().collect();
    missing.sort_unstable_by_key(|(_, (index, _))| *index);
    let mut rows = Vec::with_capacity(missing.len() + usize::from(trailingContext.is_some()));
    for (id, (_, name)) in missing {
        let mut row = messageRow(&Message::Tool {
            call_id: id.clone(),
            name: name.clone(),
            result: coda_protocol::embedded::ToolResult {
                content: vec![Content::Text {
                    text: "未收到工具结果，操作可能已执行。请先核实实际状态，不要直接重试。".into(),
                }],
                details: Value::Null,
                is_error: true,
            },
        })?;
        row["metadata"]["kernel"] = json!({"outcome":"unknown"});
        rows.push(row);
    }
    // 历史只投影最后一条运行上下文。把它移到回执之后，避免隔开工具意图与回执。
    if let Some(ctx) = trailingContext {
        rows.push(messageRow(ctx)?);
    }
    Ok(rows)
}

fn runtimeSnapshot(messages: &[Message]) -> Option<(usize, &crate::embedded::CustomMessage)> {
    messages
        .iter()
        .enumerate()
        .find_map(|(index, message)| match message {
            Message::Custom(ctx) if ctx.custom_type == "codaRuntimeContext" => Some((index, ctx)),
            _ => None,
        })
}

impl SessionStore for Store {
    fn load<'a>(&'a self, id: &'a str) -> BoxFuture<'a, anyhow::Result<Snapshot>> {
        Box::pin(async move {
            self.checkSession(id)?;
            let record = self.record.clone();
            let workspace = self.workspace.clone();
            let (compact, canRepair) = match &mut *self.operation.lock() {
                Operation::Run { started, .. } => (false, !std::mem::replace(started, true)),
                Operation::Compact(_) => (true, true),
                Operation::Idle => (false, false),
            };
            let snapshot = tokio::task::spawn_blocking(move || -> Result<Snapshot> {
                let mut rec = record.lock();
                // 来源五：校验既有媒体路径后才允许追加。轮内压缩重载不再补写。
                let skipContext = compact && rec.prompt.is_none();
                let (mut messages, missingReceipts) = history::messages(&rec, skipContext)?;
                for message in &messages {
                    media::checkMessage(&workspace, message)?;
                }
                if canRepair && missingReceipts {
                    let mut rows = interruptedToolRows(&messages)?;
                    // 独立压缩会省略运行上下文。仅发现缺口时按续聊视图重核并保留它。
                    if skipContext && !rows.is_empty() {
                        let (full, _) = history::messages(&rec, false)?;
                        for message in &full {
                            media::checkMessage(&workspace, message)?;
                        }
                        rows = interruptedToolRows(&full)?;
                    }
                    if !rows.is_empty() {
                        let expected = rec.revision().to_owned();
                        rec.save(&expected, rows)?;
                        messages = history::messages(&rec, skipContext)?.0;
                    }
                }
                if canRepair && let Some(prompt) = rec.prompt.as_mut() {
                    // 只使用当前分支投影出的有效快照。摘要不发送它，生成首次加载时优先用历史里的新快照。
                    if compact {
                        if let Some(index) = runtimeSnapshot(&messages).map(|(index, _)| index)
                            && let Message::Custom(ctx) = messages.remove(index)
                        {
                            prompt.snapshot = Some(Box::new(ctx));
                        }
                    } else if let Some(ctx) = prompt.snapshot.take()
                        && runtimeSnapshot(&messages).is_none()
                    {
                        media::checkContent(&workspace, &ctx.content)?;
                        messages.push(Message::Custom(*ctx));
                    }
                }
                Ok(Snapshot {
                    revision: rec.revision().to_owned(),
                    messages,
                })
            })
            .await?;
            // EmbeddedEngine 的运行流只回 SESSION_LOAD。沿用当轮的错误槽保留这项可操作诊断。
            if let Err(error) = &snapshot
                && (matches!(*error, KernelError("UNSUPPORTED_SYSTEM_HISTORY") | media::invalidPath)
                    || storageFailure(*error).is_some())
                && let Operation::Run { inputError, .. } = &mut *self.operation.lock()
            {
                *inputError = Some(*error);
            }
            let mut snapshot = snapshot?;
            if let Operation::Run { runtimeContext, .. } = &mut *self.operation.lock() {
                let messages = &mut snapshot.messages;
                if let Some((i, ctx)) = runtimeSnapshot(messages) {
                    *runtimeContext =
                        Some((projectedPosition(&messages[..i]), Box::new(ctx.clone())));
                } else if !canRepair && let Some((index, ctx)) = runtimeContext {
                    // 成功压缩后的重载只在本轮内存中接回快照，不另写 C3 或改动修订号。
                    *index = projectedPosition(messages);
                    messages.push(Message::Custom((**ctx).clone()));
                }
            }
            Ok(snapshot)
        })
    }
    fn append<'a>(
        &'a self,
        id: &'a str,
        expected: &'a str,
        entries: &'a [Entry],
    ) -> BoxFuture<'a, anyhow::Result<String>> {
        Box::pin(async move {
            self.checkSession(id)?;
            // 来源二：插话与本轮其余待提交消息。引擎在发出模型请求前提交，失败时整批不落盘也不发送。
            for entry in entries {
                if let Entry::Message(message) = entry {
                    media::checkMessage(&self.workspace, message)?;
                }
            }
            let audit = self
                .audit
                .lock()
                .clone()
                .ok_or(KernelError("MISSING_MODEL_AUDIT"))?;
            let mut rows = rows(entries, &audit)?;
            let (record, expected) = (self.record.clone(), expected.to_owned());
            let saved = tokio::task::spawn_blocking(move || {
                let mut record = record.lock();
                let settled = record
                    .dispatch
                    .as_ref()
                    .is_some_and(|dispatch| rows.iter_mut().any(|row| dispatch.annotate(row)));
                let saved = record.save(&expected, rows);
                if saved.is_ok()
                    && settled
                    && let Some(dispatch) = record.dispatch.take()
                {
                    *dispatch.state.lock() = DispatchState::Saved;
                }
                saved
            })
            .await?;
            // 引擎把保存失败统一变成 SESSION_APPEND。只给发起这次写入的运行保留脱敏诊断。
            if let Err(error) = &saved
                && let Operation::Run {
                    id, appendError, ..
                } = &mut *self.operation.lock()
                && audit.runId.as_ref() == Some(id)
            {
                *appendError = Some(appendFailure(*error, entries));
            }
            Ok(saved?)
        })
    }
}

pub(crate) fn storageFailure(error: KernelError) -> Option<&'static str> {
    Some(match error.0 {
        "SESSION_TOO_LARGE" | "EFBIG" => "会话文件已达到大小上限。",
        "ESTALE" => "会话内容已被其他操作更改。",
        "leaseLost" | "LEASE_LOST" => "当前客户端已失去工作区占用权。",
        "EACCES" | "EPERM" => "没有写入会话文件的权限。",
        "ENOSPC" => "磁盘空间不足。",
        "SESSION_WRITE" | "EIO" => "写入会话文件失败，请检查磁盘状态。",
        _ => return None,
    })
}

fn appendFailure(error: KernelError, entries: &[Entry]) -> (&'static str, String) {
    let reason = storageFailure(error).unwrap_or_default();
    let code = if reason.is_empty() {
        "SESSION_APPEND"
    } else {
        error.0
    };
    let detail = match entries.first() {
        Some(Entry::Message(Message::Tool { .. })) => {
            "工具结果未能保存。操作可能已生效，请先核实实际结果，避免重复执行。"
        }
        Some(Entry::Message(Message::User { .. } | Message::Custom(_))) => {
            "本批输入未能保存，未发送给模型。"
        }
        _ => "本次会话记录未能保存。",
    };
    (code, format!("{reason}{detail}"))
}

fn contentRow(p: &Content) -> Value {
    match p {
        Content::Text { text } => json!({"type":"text","text":text}),
        Content::Image { mime_type, data } => {
            json!({"type":"image","mimeType":mime_type,"data":data})
        }
        // codaKernel/1.1 形状；缺省的可选字段不写出。SessionFile 再按契约整行校验。
        Content::Audio { .. } | Content::Video { .. } | Content::Resource { .. } => {
            media::row(p).unwrap_or(Value::Null)
        }
    }
}
fn blockRow(b: &Block) -> Value {
    match b {
        Block::Text { text } => json!({"type":"text","text":text}),
        Block::Thinking { text } => json!({"type":"thinking","text":text}),
        Block::Image { mime_type, data } => {
            json!({"type":"image","mimeType":mime_type,"data":data})
        }
        Block::ToolCall { call } => {
            json!({"type":"toolCall","callId":call.id,"name":call.name,"args":call.args})
        }
        Block::Audio { .. } | Block::Video { .. } | Block::Resource { .. } => {
            media::blockRow(b).unwrap_or(Value::Null)
        }
    }
}
fn messageRow(message: &Message) -> Result<Value> {
    Ok(match message {
        Message::System { content } | Message::User { content } => {
            json!({"type":"message","role":if matches!(message,Message::System{..}) {"system"} else {"user"},"content":content.iter().map(contentRow).collect::<Vec<_>>() })
        }
        Message::Custom(custom) => {
            let mut row = json!({"type":"customMessage","name":custom.custom_type,"display":custom.display,"content":custom.content.iter().map(contentRow).collect::<Vec<_>>()});
            if let Some(details) = &custom.details {
                row["details"] = json!({"value":details});
            }
            row
        }
        Message::Assistant { blocks } => {
            json!({"type":"message","role":"assistant","content":blocks.iter().map(blockRow).collect::<Vec<_>>() })
        }
        Message::Aborted { run_id, partial } => {
            json!({"type":"message","role":"assistant","content":partial.iter().map(blockRow).collect::<Vec<_>>(),"metadata":{"kernel":{"runId":run_id,"stopReason":"aborted"}}})
        }
        Message::Tool {
            call_id,
            name,
            result,
        } => {
            json!({"type":"toolResult","callId":call_id,"name":name,"content":result.content.iter().map(contentRow).collect::<Vec<_>>(),"isError":result.is_error,"metadata":{"details":result.details}})
        }
        Message::Summary { .. } => return Err(KernelError("INVALID_ENTRY")),
    })
}
impl crate::Kernel {
    /// Only a worker interrupted during the append lacks a receipt. Check the selected CAS
    /// branch before returning any of that batch for host-side persistence.
    pub fn reconcileInput(
        &self,
        id: &str,
        batch: crate::embedded::UnconfirmedInput,
    ) -> Result<Vec<crate::embedded::SteeringMessage>> {
        let session = self.opened(id)?;
        let record = session.record.lock();
        if record.revision() == batch.expected_revision {
            return Ok(batch.messages);
        }
        let conflict = KernelError("STEERING_COMMIT_UNCONFIRMED");
        let branch = record
            .tree
            .branch(record.leaf.as_deref())
            .map_err(|_| conflict)?;
        let mut appended = Vec::new();
        let mut found = batch.expected_revision.is_empty();
        for line in branch {
            let mut row: Value = serde_json::from_str(line).map_err(|_| conflict)?;
            if found {
                if row["type"] == "message" || row["type"] == "customMessage" {
                    let fields = row.as_object_mut().ok_or(conflict)?;
                    for key in ["id", "parentId", "timestamp"] {
                        fields.remove(key);
                    }
                    appended.push(row);
                }
            } else {
                found = row["id"] == batch.expected_revision;
            }
        }
        let expected = batch
            .messages
            .into_iter()
            .map(|m| messageRow(&Message::from(m)))
            .collect::<Result<Vec<_>>>()?;
        if found && appended.ends_with(&expected) {
            Ok(Vec::new())
        } else {
            Err(conflict)
        }
    }
}
fn rows(entries: &[Entry], audit: &RequestAudit) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    for entry in entries {
        match entry {
            Entry::Message(m) => {
                if matches!(m, Message::User {..}) {
                    rows.push(json!({"type":"model","model":audit.model}));
                    if let Some(level) = &audit.thinking { rows.push(json!({"type":"thinkingLevel","level":level})); }
                }
                rows.push(messageRow(m)?);
            }
            Entry::Usage(u) => rows.push(json!({"type":"usage","category":if audit.purpose == crate::embedded::RequestPurpose::Compaction {"compaction"} else {"model"},"model":audit.model,"usage":usage(*u)?})),
            Entry::Compaction {summary, tokens_before} => rows.push(json!({"type":"compaction","summary":summary,"tokensBefore":tokens_before.or(audit.tokensBefore).ok_or(KernelError("MISSING_MODEL_AUDIT"))?,"metadata":{"kernel":{"tokensBeforeEstimated":true}}})),
        }
    }
    Ok(rows)
}
