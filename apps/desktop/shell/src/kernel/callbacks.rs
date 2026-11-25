use anyhow::{Result, anyhow, bail, ensure};
use coda_contracts::{KernelContent, KernelToolResult, ToolDescriptor};
use coda_kernel::embedded::{self as e, BoxFuture, CancellationToken};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::mpsc;
use uuid::Uuid;

pub type Frames = mpsc::Sender<Value>;

pub(super) enum Answer {
    Approved(bool),
    Decision(e::CompactionDecision),
    ToolResultOverrides(Vec<ToolResultOverride>),
    Partial(e::ToolResult),
    Result(e::ToolResult),
    Error,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ToolResultOverride {
    call_id: String,
    content: Vec<KernelContent>,
}

fn content(item: KernelContent) -> e::Content {
    match item {
        KernelContent::Text { text } => e::Content::Text { text },
        KernelContent::Image { data, mime_type } => e::Content::Image {
            data: data.into(),
            mime_type,
        },
    }
}

pub fn result(input: KernelToolResult) -> e::ToolResult {
    e::ToolResult {
        content: input.content.into_iter().map(content).collect(),
        details: input.details.0,
        is_error: input.is_error.unwrap_or(false),
    }
}

pub struct Action {
    pub id: Option<String>,
    model: Arc<dyn e::ModelTransport>,
    tools: Mutex<Vec<e::ToolDefinition>>,
    frames: Option<Frames>,
    pending: Mutex<Option<(String, mpsc::Sender<Answer>)>>,
    pub stop: CancellationToken,
    pub finished: CancellationToken,
    pub started: CancellationToken,
}

impl Action {
    pub fn new(
        id: Option<String>,
        model: Arc<dyn e::ModelTransport>,
        tools: Vec<ToolDescriptor>,
        frames: Option<Frames>,
    ) -> Result<Self> {
        Ok(Self {
            id,
            model,
            frames,
            tools: Mutex::new(Self::definitions(tools)?),
            pending: Mutex::new(None),
            stop: CancellationToken::new(),
            finished: CancellationToken::new(),
            started: CancellationToken::new(),
        })
    }
    pub(super) fn updateTools(&self, tools: Vec<ToolDescriptor>) -> Result<()> {
        *self.tools.lock() = Self::definitions(tools)?;
        Ok(())
    }
    fn definitions(tools: Vec<ToolDescriptor>) -> Result<Vec<e::ToolDefinition>> {
        ensure!(tools.len() <= 256, "TOO_MANY_TOOLS");
        let mut names = std::collections::HashSet::new();
        tools
            .into_iter()
            .map(|t| {
                let name = t.name.to_string();
                ensure!(names.insert(name.clone()), "DUPLICATE_TOOL");
                Ok(e::ToolDefinition {
                    name,
                    description: t.description,
                    parameters: t.parameters.0.into_iter().map(|(k, v)| (k, v.0)).collect(),
                })
            })
            .collect()
    }

    fn isDisconnected(&self) -> bool {
        self.stop.is_cancelled() || self.frames.as_ref().is_some_and(Frames::is_closed)
    }

    pub(super) async fn disconnected(&self) {
        if let Some(tx) = &self.frames {
            tokio::select! {
                _ = self.stop.cancelled() => (),
                _ = tx.closed() => (),
            }
        } else {
            self.stop.cancelled().await;
        }
    }

    pub(super) async fn reply(&self, request: &str, answer: Answer) -> Result<()> {
        ensure!(!self.isDisconnected(), "STALE_CALLBACK");
        let tx = self
            .pending
            .lock()
            .as_ref()
            .filter(|(id, _)| id == request)
            .map(|(_, tx)| tx.clone())
            .ok_or_else(|| anyhow!("STALE_CALLBACK"))?;
        tx.send(answer).await.map_err(|_| anyhow!("STALE_CALLBACK"))
    }

    async fn callback(
        &self,
        mut frame: Value,
        update: Option<&(dyn Fn(e::ToolResult) -> Result<()> + Send + Sync)>,
        cancel: CancellationToken,
    ) -> Result<Answer> {
        ensure!(!cancel.is_cancelled(), "CANCELLED");
        let tx = self
            .frames
            .as_ref()
            .ok_or_else(|| anyhow!("MISSING_CALLBACK_CHANNEL"))?;
        let request = Uuid::new_v4().to_string();
        let (answer, mut rx) = mpsc::channel(16);
        *self.pending.lock() = Some((request.clone(), answer));
        frame["requestId"] = json!(request);
        let outcome = async {
            tokio::select! {
                _ = self.stop.cancelled() => bail!("HOST_STOPPED"),
                value = tx.send(frame) => value?,
            }
            let mut cancelling = false;
            loop {
                tokio::select! {
                    biased;
                    _ = self.stop.cancelled() => bail!("HOST_STOPPED"),
                    _ = tx.closed() => bail!("CALLBACK_CHANNEL_CLOSED"),
                    _ = cancel.cancelled(), if !cancelling => {
                        // The Bun host acknowledges only after abort listeners and tool work settle.
                        cancelling = true;
                        tokio::select! {
                            _ = self.stop.cancelled() => bail!("HOST_STOPPED"),
                            sent = tx.send(json!({"cancel":request})) => sent?,
                        }
                    }
                    answer = rx.recv() => match answer {
                        Some(Answer::Partial(value)) if !cancelling => update.ok_or_else(|| anyhow!("UNEXPECTED_UPDATE"))?(value)?,
                        Some(Answer::Partial(_)) => (),
                        Some(Answer::Error) | None => bail!("CALLBACK_FAILED"),
                        Some(value) => return Ok(value),
                    },
                }
            }
        }.await;
        // The engine checks its parent token after this future returns. A lost reader
        // must wait for run-scoped cancellation, even if sending the frame failed first.
        if self.isDisconnected() {
            cancel.cancelled().await;
            bail!("HOST_DISCONNECTED");
        }
        self.pending.lock().take();
        outcome
    }
}

#[derive(Default)]
pub struct Host {
    pub active: Mutex<Option<Arc<Action>>>,
}

impl Host {
    pub fn action(&self, id: Option<&str>) -> Result<Arc<Action>> {
        self.active
            .lock()
            .as_ref()
            .filter(|a| a.id.as_deref() == id)
            .cloned()
            .ok_or_else(|| anyhow!("STALE_RUN"))
    }
}

impl e::ToolHost for Host {
    fn definitions(&self, _: &str, id: &str) -> Result<Vec<e::ToolDefinition>> {
        Ok(self.action(Some(id))?.tools.lock().clone())
    }
    fn review<'a>(
        &'a self,
        call: &'a e::Invocation,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            match self
                .action(Some(&call.run_id))?
                .callback(json!({"callback":"review","sessionId":call.session_id,"runId":call.run_id,"call":call.call}), None, cancel)
                .await?
            {
                Answer::Approved(ok) => Ok(ok),
                _ => bail!("INVALID_REVIEW_REPLY"),
            }
        })
    }
    fn execute<'a>(
        &'a self,
        call: &'a e::Invocation,
        update: &'a (dyn Fn(e::ToolResult) -> Result<()> + Send + Sync),
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<e::ToolResult>> {
        Box::pin(async move {
            match self
                .action(Some(&call.run_id))?
                .callback(json!({"callback":"execute","sessionId":call.session_id,"runId":call.run_id,"call":call.call}), Some(update), cancel)
                .await?
            {
                Answer::Result(value) => Ok(value),
                _ => bail!("INVALID_EXECUTE_REPLY"),
            }
        })
    }
}

// 仅修改此次出站的副本。按请求中的工具调用 ID 查找，拒绝缺失或有歧义的目标。
fn projectToolResults(
    request: &e::ModelRequest,
    overrides: Vec<ToolResultOverride>,
) -> Result<e::ModelRequest> {
    ensure!(
        overrides.len() <= 4000 && overrides.len() <= request.messages.len(),
        "TOO_MANY_TOOL_RESULT_OVERRIDES"
    );
    let mut targets = HashMap::new();
    for (index, message) in request.messages.iter().enumerate() {
        if let e::Message::Tool { call_id, .. } = message {
            ensure!(
                targets.insert(call_id.as_str(), index).is_none(),
                "AMBIGUOUS_TOOL_RESULT"
            );
        }
    }
    let mut projected = request.clone();
    let mut bytes = 0;
    for item in overrides {
        let index = targets
            .remove(item.call_id.as_str())
            .ok_or_else(|| anyhow!("UNKNOWN_OR_DUPLICATE_TOOL_RESULT"))?;
        ensure!(item.content.len() <= 1024, "TOO_MANY_TOOL_RESULT_BLOCKS");
        bytes += item.call_id.len()
            + item
                .content
                .iter()
                .map(|block| match block {
                    KernelContent::Text { text } => text.len(),
                    KernelContent::Image { data, mime_type } => data.len() + mime_type.len(),
                })
                .sum::<usize>();
        ensure!(
            bytes <= coda_core::model::maxModelBodyBytes,
            "TOOL_RESULT_OVERRIDES_TOO_LARGE"
        );
        let e::Message::Tool { result, .. } = &mut projected.messages[index] else {
            bail!("INVALID_TOOL_RESULT_TARGET")
        };
        result.content = item.content.into_iter().map(content).collect();
    }
    Ok(projected)
}

impl e::ModelTransport for Host {
    fn before_request<'a>(
        &'a self,
        request: &'a e::ModelRequest,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<e::CompactionDecision>> {
        Box::pin(async move {
            ensure!(
                request.purpose == e::RequestPurpose::Generation,
                "UNEXPECTED_REQUEST_PURPOSE"
            );
            let id = request
                .run_id
                .as_deref()
                .ok_or_else(|| anyhow!("MISSING_RUN"))?;
            // 续轮的最后一个已提交项必为 assistant 或 tool，其后的用户/自定义输入刚选批，还未落盘。
            let pendingTokens: usize = request
                .messages
                .iter()
                .rev()
                .map_while(|m| match m {
                    e::Message::User { content }
                    | e::Message::Custom(e::CustomMessage { content, .. }) => Some(content),
                    _ => None,
                })
                .map(|parts| {
                    parts
                        .iter()
                        .map(|p| match p {
                            e::Content::Text { text } => text.encode_utf16().count(),
                            e::Content::Image { .. } => 4800,
                        })
                        .sum::<usize>()
                        .div_ceil(4)
                })
                .sum();
            let frame = json!({"callback":"beforeRequest","sessionId":request.session_id,"runId":id,"pendingTokens":pendingTokens});
            match self
                .action(Some(id))?
                .callback(frame, None, cancel.clone())
                .await?
            {
                Answer::Decision(decision) if !cancel.is_cancelled() => Ok(decision),
                _ => bail!("INVALID_COMPACTION_DECISION"),
            }
        })
    }
    fn preflight(&self, request: &e::ModelRequest) -> Result<()> {
        self.action(request.run_id.as_deref())?
            .model
            .preflight(request)
    }
    fn complete<'a>(
        &'a self,
        request: &'a e::ModelRequest,
        emit: &'a (dyn Fn(e::ModelDelta) -> Result<()> + Send + Sync),
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<e::ModelReply>> {
        Box::pin(async move {
            let action = self.action(request.run_id.as_deref())?;
            let projected = if request.purpose == e::RequestPurpose::Generation {
                let id = request
                    .run_id
                    .as_ref()
                    .ok_or_else(|| anyhow!("MISSING_RUN"))?;
                let frame =
                    json!({"callback":"beforeModel","sessionId":request.session_id,"runId":id});
                match action.callback(frame, None, cancel.clone()).await? {
                    Answer::Approved(true) => None,
                    Answer::ToolResultOverrides(overrides) => {
                        let projected = projectToolResults(request, overrides)?;
                        action.model.preflight(&projected)?;
                        Some(projected)
                    }
                    _ => bail!("MODEL_NOT_APPROVED"),
                }
            } else {
                None
            };
            let request = projected.as_ref().unwrap_or(request);
            let requestCancel = cancel.child_token();
            let response = action.model.complete(request, emit, requestCancel.clone());
            tokio::pin!(response);
            tokio::select! {
                biased;
                _ = action.disconnected() => {
                    if request.run_id.is_some() {
                        cancel.cancelled().await;
                    }
                    requestCancel.cancel();
                    response.await
                },
                value = &mut response => value,
            }
        })
    }
}
