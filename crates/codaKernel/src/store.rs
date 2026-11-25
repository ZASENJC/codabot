use crate::{
    embedded::{BoxFuture, CancellationToken, ModelTransport, SessionStore},
    history,
    kernel::{KernelError, Operation, Record, Result},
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
    runId: Option<String>,
    definitions: Arc<Vec<crate::embedded::ToolDefinition>>,
    validators: Arc<HashMap<String, jsonschema::Validator>>,
}
pub(crate) struct Store {
    id: String,
    record: Arc<Mutex<Record>>,
    model: Arc<dyn ModelTransport>,
    audit: Mutex<Option<RequestAudit>>,
    operation: Arc<Mutex<Operation>>,
}
impl Store {
    pub fn new(
        id: &str,
        record: Arc<Mutex<Record>>,
        model: Arc<dyn ModelTransport>,
        operation: Arc<Mutex<Operation>>,
    ) -> Self {
        Self {
            id: id.to_owned(),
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
        // 显式压缩的最后一条是摘要指令；tokensBefore 仅估算此前的模型投影，绝不用于额度或准入。
        let tokensBefore = request.run_id.is_none().then(|| {
            request
                .messages
                .split_last()
                .map_or(0, |(_, history)| history.iter().map(estimateTokens).sum())
        });
        *self.audit.lock() = Some(RequestAudit {
            model: c3Model(&request.model)?,
            thinking: request.settings.thinking_level.clone(),
            runId: request.run_id.clone(),
            definitions,
            validators,
            tokensBefore,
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
// 与宿主估计口径一致，按 UTF-16 长度和每图 4800 字符估算，每条消息分别向上取整。
fn estimateTokens(message: &Message) -> u64 {
    let len = |s: &str| s.encode_utf16().count() as u64;
    let chars = match message {
        Message::Custom(crate::embedded::CustomMessage { content, .. })
        | Message::User { content }
        | Message::System { content }
        | Message::Tool {
            result: crate::embedded::ToolResult { content, .. },
            ..
        } => content
            .iter()
            .map(|p| match p {
                Content::Text { text } => len(text),
                Content::Image { .. } => 4800,
            })
            .sum(),
        Message::Assistant { blocks }
        | Message::Aborted {
            partial: blocks, ..
        } => blocks
            .iter()
            .map(|p| match p {
                Block::Text { text } | Block::Thinking { text } => len(text),
                Block::Image { .. } => 4800,
                Block::ToolCall { call } => len(&call.name) + len(&json!(call.args).to_string()),
            })
            .sum(),
        Message::Summary { text } => len(text),
    };
    (chars * 2).div_ceil(7)
}
impl SessionStore for Store {
    fn load<'a>(&'a self, id: &'a str) -> BoxFuture<'a, anyhow::Result<Snapshot>> {
        Box::pin(async move {
            self.checkSession(id)?;
            let record = self.record.clone();
            let compact = matches!(*self.operation.lock(), Operation::Compact);
            let snapshot = tokio::task::spawn_blocking(move || -> Result<Snapshot> {
                let rec = record.lock();
                Ok(Snapshot {
                    revision: rec.revision().to_owned(),
                    messages: history::messages(&rec, compact)?,
                })
            })
            .await?;
            // EmbeddedEngine 的运行流只回 SESSION_LOAD。沿用当轮的错误槽保留这项可操作诊断。
            if let Err(error @ KernelError("UNSUPPORTED_SYSTEM_HISTORY")) = &snapshot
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
            Entry::Usage(u) => rows.push(json!({"type":"usage","category":if audit.tokensBefore.is_some() {"compaction"} else {"model"},"model":audit.model,"usage":usage(*u)?})),
            Entry::Compaction {summary} => rows.push(json!({"type":"compaction","summary":summary,"tokensBefore":audit.tokensBefore.ok_or(KernelError("MISSING_MODEL_AUDIT"))?,"metadata":{"kernel":{"tokensBeforeEstimated":true}}})),
        }
    }
    Ok(rows)
}
