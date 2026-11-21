use crate::{
    history,
    kernel::{Active, Kernel, KernelError, Record, Result, uid},
    schema,
};
use coda_contracts::{
    KernelContent, KernelEvent, KernelEventReason as Reason, KernelEventUsage, KernelJson,
    KernelRecord, KernelToolResult, RunOptions, ToolDescriptor,
};
use coda_core::model::{
    Cancellation, Finish, Message, ModelGateway, ModelRequest, TrustedModelContext,
};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    future::Future,
    io,
    num::NonZeroU16,
    pin::Pin,
    sync::Arc,
};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

pub type ToolFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub struct Invocation {
    pub sessionId: String,
    pub runId: String,
    pub callId: String,
    pub name: String,
    pub args: KernelRecord,
}
/// Implemented by the trusted host, never the plugin. Review must enforce the
/// sender's current permissions and hard denials; no approval channel means deny.
pub trait ToolHost: Send + Sync + 'static {
    fn descriptors(&self) -> Vec<ToolDescriptor>;
    /// Local, trusted upper bound for the selected model's complete rendered prompt,
    /// including image, template and tool overhead. None means it cannot be guaranteed.
    fn promptTokens(
        &self,
        _model: &coda_contracts::KernelModel,
        _messages: &[Message],
        _tools: &[ToolDescriptor],
    ) -> Option<u64> {
        None
    }
    /// Cancel a pending approval and release its subscription before resolving.
    fn review<'a>(&'a self, call: &'a Invocation, stop: Cancellation) -> ToolFuture<'a, bool>;
    /// Resolve only after cancelling/finishing the underlying operation; no detached writes.
    fn execute<'a>(
        &'a self,
        call: &'a Invocation,
        stop: Cancellation,
        update: &'a (dyn Fn(KernelToolResult) + Sync),
    ) -> ToolFuture<'a, std::result::Result<KernelToolResult, KernelError>>;
}

impl Kernel {
    /// The host drains this receiver, independently of any page. A closed receiver
    /// drops just the observer. `maxRequests` is a trusted ceiling, not a model argument.
    pub fn run(
        &self,
        sessionId: &str,
        input: RunOptions,
        context: Arc<TrustedModelContext>,
        tools: Arc<dyn ToolHost>,
        maxRequests: NonZeroU16,
    ) -> Result<UnboundedReceiver<KernelEvent>> {
        let rt = tokio::runtime::Handle::try_current().map_err(|_| KernelError("NO_RUNTIME"))?;
        if input.content.is_empty()
            || input.context_window.is_some_and(|n| n.get() > 10_485_760)
            || input.max_output_tokens.is_some_and(|n| n.get() > 1_048_576)
        {
            return Err(KernelError("INVALID_RUN_OPTIONS"));
        }
        let descriptors = tools.descriptors();
        if descriptors.len() > 256 {
            return Err(KernelError("TOO_MANY_TOOLS"));
        }
        let mut validators = HashMap::new();
        for d in &descriptors {
            let validator = jsonschema::validator_for(&json!(d.parameters))
                .map_err(|_| KernelError("INVALID_TOOL_SCHEMA"))?;
            if validators.insert(d.name.to_string(), validator).is_some() {
                return Err(KernelError("DUPLICATE_TOOL"));
            }
        }
        let sessionId = sessionId.to_owned();
        let runId = input.run_id.to_string();
        let (stop, finished) = (Cancellation::new(), Cancellation::new());
        let record = {
            let mut table = self.state.lock();
            let record = table
                .sessions
                .get(&sessionId)
                .cloned()
                .ok_or(KernelError("UNKNOWN_SESSION"))?;
            if table.active.contains_key(&sessionId) {
                return Err(KernelError("SESSION_BUSY"));
            }
            if !table.used.insert(runId.clone()) {
                return Err(KernelError("DUPLICATE_RUN"));
            }
            table.active.insert(
                sessionId.clone(),
                Active {
                    id: runId.clone(),
                    stop: stop.clone(),
                    finished: finished.clone(),
                },
            );
            record
        };
        // Bound the entire stream, independent of whether its observer reads, waits or leaves.
        let (tx, rx) = mpsc::unbounded_channel();
        let budget = Arc::new(Mutex::new(Budget(64 * 1024 * 1024)));
        let run = Run {
            sessionId: sessionId.clone(),
            input,
            context,
            tools,
            descriptors,
            validators,
            record,
            tx: tx.clone(),
            budget: budget.clone(),
            stop: stop.clone(),
            seen: HashSet::new(),
        };
        let state = self.state.clone();
        let worker = rt.spawn(run.drive(maxRequests));
        rt.spawn(async move {
            let result = worker.await.unwrap_or(Err(KernelError("KERNEL_WORKER")));
            let result = if budget.lock().0 == 0 {
                Err(KernelError("EVENT_LIMIT"))
            } else {
                result
            };
            let mut table = state.lock();
            let reason = match result {
                Err(KernelError("CANCELLED")) => Reason::Aborted,
                Err(e) => {
                    let _ = tx.send(KernelEvent::Error {
                        code: e.0.try_into().unwrap(),
                        message: e.0.to_owned(),
                    });
                    Reason::Failed
                }
                Ok(()) if stop.is_cancelled() => Reason::Aborted,
                Ok(()) => Reason::Completed,
            };
            table.active.remove(&sessionId);
            let _ = tx.send(KernelEvent::Done { reason });
            finished.cancel();
        });
        Ok(rx)
    }
    pub async fn abort(&self, sessionId: &str, runId: &str) {
        let finished = {
            let table = self.state.lock();
            let Some(a) = table.active.get(sessionId).filter(|a| a.id == runId) else {
                return;
            };
            a.stop.cancel();
            a.finished.clone()
        };
        finished.cancelled().await;
    }
}

struct Run {
    sessionId: String,
    input: RunOptions,
    context: Arc<TrustedModelContext>,
    tools: Arc<dyn ToolHost>,
    descriptors: Vec<ToolDescriptor>,
    validators: HashMap<String, jsonschema::Validator>,
    record: Arc<Mutex<Record>>,
    tx: UnboundedSender<KernelEvent>,
    budget: Arc<Mutex<Budget>>,
    stop: Cancellation,
    seen: HashSet<String>,
}
#[derive(Default)]
struct Parts {
    id: String,
    name: String,
    args: String,
}
struct Round {
    blocks: Vec<Value>,
    calls: Vec<Invocation>,
    usage: Option<KernelEventUsage>,
    failure: Option<KernelError>,
}
struct Budget(usize);
impl io::Write for Budget {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0 = self.0.saturating_sub(data.len());
        if self.0 == 0 {
            return Err(io::Error::other("limit"));
        }
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Run {
    fn emit(&self, e: KernelEvent) {
        let mut budget = self.budget.lock();
        // Account for small queue nodes too. No second copy of an image or tool result.
        budget.0 = budget.0.saturating_sub(128);
        if serde_json::to_writer(&mut *budget, &e).is_err() {
            budget.0 = 0;
            self.stop.cancel();
        } else {
            let _ = self.tx.send(e);
        }
    }
    fn running(&self) -> Result<()> {
        if self.stop.is_cancelled() {
            Err(KernelError("CANCELLED"))
        } else {
            Ok(())
        }
    }
    async fn save(&self, rows: Vec<Value>) -> Result<()> {
        let record = self.record.clone();
        tokio::task::spawn_blocking(move || record.lock().save(rows))
            .await
            .map_err(|_| KernelError("SESSION_WRITE"))?
    }
    async fn history(&self) -> Result<Vec<coda_core::model::Message>> {
        let record = self.record.clone();
        let system = self.input.system_prompt.clone();
        tokio::task::spawn_blocking(move || history::messages(&record.lock(), &system))
            .await
            .map_err(|_| KernelError("SESSION_READ"))?
    }
    async fn drive(mut self, limit: NonZeroU16) -> Result<()> {
        self.emit(KernelEvent::Start {
            model: self.input.model.clone(),
        });
        self.running()?;
        let mut messages = self.history().await?;
        self.running()?;
        let mut inputRows = vec![json!({"type":"model","model":self.input.model})];
        if let Some(level) = self.input.thinking_level {
            inputRows.push(json!({"type":"thinkingLevel","level":level}));
        }
        inputRows.push(json!({"type":"message","role":"user","content":self.input.content}));
        messages.push(coda_core::model::Message::User(self.input.content.clone()));
        let mut request = self.request(messages)?;
        ModelGateway::preflight(&self.context, &self.input.model, &request)
            .map_err(|e| KernelError(e.code()))?;
        self.save(inputRows).await?;
        for n in 0..limit.get() {
            self.running()?;
            let round = self.round(request).await?;
            self.running()?;
            let mut rows =
                vec![json!({"type":"message","role":"assistant","content":round.blocks})];
            if let Some(usage) = &round.usage {
                rows.push(json!({"type":"usage","category":"model","model":self.input.model,"usage":usage}));
            }
            self.save(rows).await?;
            if let Some(usage) = round.usage {
                self.emit(KernelEvent::Usage { usage });
            }
            if let Some(error) = round.failure {
                return Err(error);
            }
            if round.calls.is_empty() {
                return Ok(());
            }
            // No side effects when there is no budget for their continuation.
            let ceiling = (n + 1 == limit.get()).then_some(KernelError("MODEL_REQUEST_LIMIT"));
            self.dispatch(round.calls, ceiling).await?;
            request = self.request(self.history().await?)?;
        }
        unreachable!()
    }
    fn request(&self, messages: Vec<Message>) -> Result<ModelRequest> {
        let mut output = self.input.max_output_tokens.map(|n| n.get() as u32);
        if let Some(window) = self.input.context_window {
            let tokens = self
                .tools
                .promptTokens(&self.input.model, &messages, &self.descriptors)
                .ok_or(KernelError("CONTEXT_UNAVAILABLE"))?;
            let left = window.get().saturating_sub(tokens);
            if left == 0 {
                return Err(KernelError("CONTEXT_FULL"));
            }
            output = Some(u64::from(output.unwrap_or(1_048_576)).min(left) as u32);
        }
        Ok(ModelRequest {
            messages,
            tools: self.descriptors.clone(),
            maxOutputTokens: output,
            thinkingLevel: self.input.thinking_level,
        })
    }
    async fn round(&mut self, request: ModelRequest) -> Result<Round> {
        let mut stream =
            ModelGateway::send(&self.context, &self.input.model, request, self.stop.clone())
                .await
                .map_err(|e| KernelError(e.code()))?;
        let mut partial = BTreeMap::<u16, Parts>::new();
        let (mut blocks, mut finish, mut usage, mut bytes) =
            (Vec::<Value>::new(), None, None, 0usize);
        let mut blockId = String::new();
        while let Some(chunk) = stream.next().await.map_err(|e| KernelError(e.code()))? {
            if let Some(u) = chunk.usage {
                let (read, write) = (u.cacheRead(), u.cacheWrite());
                usage = Some(KernelEventUsage {
                    input: u.input.saturating_sub(read).saturating_sub(write) as i64,
                    output: u.output as i64,
                    cache_read: read as i64,
                    cache_write: write as i64,
                });
            }
            for choice in chunk.choices {
                if let Some(f) = choice.finish {
                    finish = Some(f);
                }
                let Some(d) = choice.delta else { continue };
                for (kind, delta) in [("thinking", d.reasoning), ("text", d.content)] {
                    let Some(delta) = delta.filter(|s| !s.is_empty()) else {
                        continue;
                    };
                    bytes += delta.len();
                    if blocks.last().is_none_or(|b| b["type"] != kind) {
                        blocks.push(json!({"type":kind,"text":""}));
                        blockId = uid();
                    }
                    let Value::String(text) = &mut blocks.last_mut().unwrap()["text"] else {
                        unreachable!()
                    };
                    text.push_str(&delta);
                    let block_id = blockId.as_str().try_into().unwrap();
                    self.emit(if kind == "text" {
                        KernelEvent::Text { block_id, delta }
                    } else {
                        KernelEvent::Thinking { block_id, delta }
                    });
                }
                for d in d.calls {
                    let p = partial.entry(d.index).or_default();
                    if let Some(s) = d.id {
                        bytes += s.len();
                        p.id.push_str(&s);
                    }
                    if let Some(f) = d.function {
                        if let Some(s) = f.name {
                            bytes += s.len();
                            p.name.push_str(&s);
                        }
                        if let Some(s) = f.arguments {
                            bytes += s.len();
                            p.args.push_str(&s);
                        }
                    }
                }
                if bytes > 16 * 1024 * 1024 {
                    return Err(KernelError("MODEL_OUTPUT_LIMIT"));
                }
            }
        }
        let failure = match finish {
            Some(Finish::Stop) if partial.is_empty() => None,
            Some(Finish::ToolCalls) if !partial.is_empty() => None,
            Some(Finish::Length) => Some(KernelError("MODEL_LENGTH")),
            Some(Finish::ContentFilter) => return Err(KernelError("MODEL_FILTERED")),
            _ => return Err(KernelError("MODEL_PROTOCOL")),
        };
        if failure.is_some() {
            // Length can cut a tool call through its id or arguments. Keep only the
            // observable text and usage; never persist or dispatch a partial call.
            return Ok(Round {
                blocks,
                calls: Vec::new(),
                usage,
                failure,
            });
        }
        let mut calls = Vec::new();
        for (i, (index, p)) in partial.into_iter().enumerate() {
            if i != index as usize
                || p.id.is_empty()
                || p.id.encode_utf16().count() > 1024
                || !self.seen.insert(p.id.clone())
            {
                return Err(KernelError("INVALID_TOOL_CALL"));
            }
            let validator = self
                .validators
                .get(&p.name)
                .ok_or(KernelError("UNDECLARED_TOOL"))?;
            let args = schema::args(&p.args).map_err(|_| KernelError("INVALID_TOOL_ARGUMENTS"))?;
            if !validator.is_valid(&args) {
                return Err(KernelError("INVALID_TOOL_ARGUMENTS"));
            }
            let Value::Object(args) = args else {
                return Err(KernelError("INVALID_TOOL_ARGUMENTS"));
            };
            let args = KernelRecord(args.into_iter().map(|(k, v)| (k, KernelJson(v))).collect());
            blocks.push(json!({"type":"toolCall","callId":p.id,"name":p.name,"args":args}));
            calls.push(Invocation {
                sessionId: self.sessionId.clone(),
                runId: self.input.run_id.to_string(),
                callId: p.id,
                name: p.name,
                args,
            });
        }
        Ok(Round {
            blocks,
            calls,
            usage,
            failure,
        })
    }
    async fn dispatch(
        &self,
        calls: Vec<Invocation>,
        mut failure: Option<KernelError>,
    ) -> Result<()> {
        for call in calls {
            let id: coda_contracts::KernelEventCallId = call
                .callId
                .as_str()
                .try_into()
                .map_err(|_| KernelError("INVALID_TOOL_CALL"))?;
            self.emit(KernelEvent::ToolCall {
                call_id: id.clone(),
                name: call
                    .name
                    .as_str()
                    .try_into()
                    .map_err(|_| KernelError("INVALID_TOOL_CALL"))?,
                args: call.args.clone(),
            });
            let operation = async {
                self.running()?;
                if failure.is_some() {
                    return Err(KernelError("TOOL_NOT_EXECUTED"));
                }
                let approved = self.tools.review(&call, self.stop.child_token()).await;
                self.running()?;
                if !approved {
                    return Err(KernelError("TOOL_DENIED"));
                }
                let update = |result| {
                    if !self.stop.is_cancelled() {
                        self.emit(KernelEvent::ToolUpdate {
                            call_id: id.clone(),
                            result,
                        });
                    }
                };
                self.tools
                    .execute(&call, self.stop.child_token(), &update)
                    .await
                    .map_err(|_| KernelError("TOOL_FAILED"))
            }
            .await;
            let result = operation.unwrap_or_else(|err| {
                let err = if self.stop.is_cancelled() {
                    KernelError("CANCELLED")
                } else {
                    err
                };
                failure.get_or_insert(err);
                KernelToolResult {
                    content: vec![KernelContent::Text {
                        text: err.0.to_owned(),
                    }],
                    details: KernelJson(Value::Null),
                    is_error: Some(true),
                }
            });
            if result.is_error == Some(true) {
                failure.get_or_insert(KernelError("TOOL_FAILED"));
            } else if history::toolText(&result.content).is_err() {
                // Preserve the real image result, but do not dispatch another side effect
                // when B4 cannot project it into the next model request.
                failure.get_or_insert(KernelError("UNSUPPORTED_TOOL_IMAGE"));
            }
            // Save every intent's outcome, including unstarted calls on abort/denial.
            // A failed CAS never causes the tool to be dispatched a second time.
            self.save(vec![json!({"type":"toolResult","name":call.name,"callId":call.callId,"content":result.content,
                "isError":result.is_error.unwrap_or(false),"metadata":{"details":result.details}})]).await?;
            self.emit(KernelEvent::ToolResult {
                call_id: id,
                result,
            });
        }
        self.running()?;
        failure.map_or(Ok(()), Err)
    }
}
