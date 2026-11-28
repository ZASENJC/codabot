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
use std::{collections::HashMap, sync::Arc};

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
        if let Err(error) = self.model.preflight(request) {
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
            let reply = self.model.complete(request, emit, cancel).await?;
            // 来源四：模型回复的助手块。
            media::checkBlocks(&self.workspace, &reply.blocks)?;
            let audit = self.audit.lock();
            let audit = audit.as_ref().ok_or(KernelError("MISSING_MODEL_AUDIT"))?;
            for block in &reply.blocks {
                if let Block::ToolCall { call } = block {
                    let validator = audit
                        .validators
                        .get(&call.name)
                        .ok_or(KernelError("UNDECLARED_TOOL"))?;
                    if !validator.is_valid(&Value::Object(call.args.clone())) {
                        return Err(KernelError("INVALID_TOOL_ARGUMENTS").into());
                    }
                }
            }
            Ok(reply)
        })
    }
}
impl SessionStore for Store {
    fn load<'a>(&'a self, id: &'a str) -> BoxFuture<'a, anyhow::Result<Snapshot>> {
        Box::pin(async move {
            self.checkSession(id)?;
            let record = self.record.clone();
            let workspace = self.workspace.clone();
            let compact = matches!(*self.operation.lock(), Operation::Compact(_));
            let snapshot = tokio::task::spawn_blocking(move || -> Result<Snapshot> {
                let rec = record.lock();
                let messages = history::messages(&rec, compact)?;
                // 来源五：读回的会话历史。
                for message in &messages {
                    media::checkMessage(&workspace, message)?;
                }
                Ok(Snapshot {
                    revision: rec.revision().to_owned(),
                    messages,
                })
            })
            .await?;
            // EmbeddedEngine 的运行流只回 SESSION_LOAD。沿用当轮的错误槽保留这项可操作诊断。
            if let Err(error @ (KernelError("UNSUPPORTED_SYSTEM_HISTORY") | media::invalidPath)) =
                &snapshot
                && let Operation::Run { inputError, .. } = &mut *self.operation.lock()
            {
                *inputError = Some(*error);
            }
            Ok(snapshot?)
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
            let rows = rows(entries, &audit)?;
            let (record, expected) = (self.record.clone(), expected.to_owned());
            Ok(tokio::task::spawn_blocking(move || record.lock().save(&expected, rows)).await??)
        })
    }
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
