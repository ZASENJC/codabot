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
    ModelOverrides(Vec<ModelOverride>),
    Partial(e::ToolResult),
    Result(e::ToolResult),
    Error,
}

#[derive(Deserialize)]
#[serde(untagged, rename_all_fields = "camelCase", deny_unknown_fields)]
pub(super) enum ModelOverride {
    Tool {
        call_id: String,
        content: Vec<KernelContent>,
    },
    UserMedia {
        user_text_hash: String,
        occurrence: usize,
        matches: usize,
        images: Vec<UserImage>,
    },
}

#[derive(Deserialize)]
#[serde(untagged, rename_all_fields = "camelCase", deny_unknown_fields)]
pub(super) enum UserImage {
    Attached {
        image: KernelContent,
        note: Option<String>,
    },
    Offloaded {
        offloaded_path: String,
    },
}

/// 与内核同一映射。工具结果里的媒体路径由内核的 `CheckedTools` 按工作区核对。
fn content(item: KernelContent) -> Result<e::Content> {
    Ok(coda_kernel::media::content(item)?)
}

pub fn result(input: KernelToolResult) -> Result<e::ToolResult> {
    Ok(e::ToolResult {
        content: input
            .content
            .into_iter()
            .map(content)
            .collect::<Result<_>>()?,
        details: input.details.0,
        is_error: input.is_error.unwrap_or(false),
    })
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

pub struct Host {
    pub active: Mutex<Option<Arc<Action>>>,
    /// 与内核同一工作区根，媒体引用路径按它核对。
    workspace: Arc<str>,
}

impl Host {
    pub fn new(workspace: &str) -> Self {
        Self {
            active: Mutex::default(),
            workspace: workspace.into(),
        }
    }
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

// 只接受按模型已有调用 ID 的工具正文，以及原生请求中精确匹配的用户消息追加图片。
// 相同正文用出现次数与序号区分；自定义消息投影为 user 造成歧义时，总数不匹配即拒绝。
fn projectModelRequest(
    request: &e::ModelRequest,
    overrides: Vec<ModelOverride>,
    workspace: &str,
) -> Result<e::ModelRequest> {
    ensure!(
        overrides.len() <= 4000 && overrides.len() <= request.messages.len(),
        "TOO_MANY_MODEL_OVERRIDES"
    );
    let withImages = overrides
        .iter()
        .any(|item| matches!(item, ModelOverride::UserMedia { .. }));
    let mut tools = HashMap::new();
    let mut users = HashMap::<String, Vec<usize>>::new();
    for (index, message) in request.messages.iter().enumerate() {
        match message {
            e::Message::Tool { call_id, .. } => ensure!(
                tools.insert(call_id.as_str(), index).is_none(),
                "AMBIGUOUS_TOOL_RESULT"
            ),
            e::Message::User { content } if withImages => {
                if let [e::Content::Text { text }] = content.as_slice() {
                    let hash = coda_core::lanTls::cert::sha256Hex(text.as_bytes());
                    users.entry(hash).or_default().push(index);
                }
            }
            _ => (),
        }
    }
    let mut projected = request.clone();
    let mut bytes = 0;
    let mut seen = std::collections::HashSet::new();
    for item in overrides {
        match item {
            ModelOverride::Tool {
                call_id,
                content: parts,
            } => {
                let index = tools
                    .remove(call_id.as_str())
                    .ok_or_else(|| anyhow!("UNKNOWN_OR_DUPLICATE_TOOL_RESULT"))?;
                ensure!(parts.len() <= 1024, "TOO_MANY_TOOL_RESULT_BLOCKS");
                let e::Message::Tool { result, .. } = &mut projected.messages[index] else {
                    bail!("INVALID_TOOL_RESULT_TARGET")
                };
                bytes += call_id.len()
                    + parts
                        .iter()
                        .map(|block| match block {
                            KernelContent::Text { text } => text.len(),
                            KernelContent::Image { data, mime_type } => {
                                data.len() + mime_type.len()
                            }
                            // 上游收到的是占位文本。
                            KernelContent::Audio { .. }
                            | KernelContent::Video { .. }
                            | KernelContent::Resource { .. } => {
                                coda_kernel::media::placeholder(block).map_or(0, |t| t.len())
                            }
                        })
                        .sum::<usize>();
                // Bun 的逐请求覆盖替换本次请求的工具结果正文，媒体路径同样按工作区边界核对。
                result.content = parts.into_iter().map(content).collect::<Result<_>>()?;
                coda_kernel::media::checkContent(workspace, &result.content)?;
            }
            ModelOverride::UserMedia {
                user_text_hash,
                occurrence,
                matches,
                images,
            } => {
                let targets = users
                    .get(&user_text_hash)
                    .ok_or_else(|| anyhow!("UNKNOWN_USER_MEDIA_TARGET"))?;
                ensure!(
                    matches == targets.len() && occurrence < matches,
                    "AMBIGUOUS_USER_MEDIA_TARGET"
                );
                let index = targets[occurrence];
                ensure!(
                    seen.insert(index) && !images.is_empty() && images.len() <= 20,
                    "INVALID_USER_MEDIA"
                );
                let e::Message::User { content: parts } = &mut projected.messages[index] else {
                    bail!("INVALID_USER_MEDIA_TARGET")
                };
                for (i, image) in images.into_iter().enumerate() {
                    let marker = format!("{{{{ref {}}}}}", i + 1);
                    bytes += marker.len();
                    parts.push(e::Content::Text { text: marker });
                    match image {
                        UserImage::Attached {
                            image: KernelContent::Image { data, mime_type },
                            note,
                        } => {
                            bytes += data.len() + mime_type.len();
                            parts.push(e::Content::Image {
                                mime_type,
                                data: data.into(),
                            });
                            if let Some(text) = note {
                                ensure!(text.len() <= 2048, "INVALID_IMAGE_NOTE");
                                bytes += text.len();
                                parts.push(e::Content::Text { text });
                            }
                        }
                        UserImage::Offloaded { offloaded_path } => {
                            let file = offloaded_path
                                .strip_prefix(".agent/attachments/")
                                .and_then(|p| p.split_once('.'));
                            ensure!(
                                file.is_some_and(|(hash, ext)| hash.len() == 64
                                    && hash.bytes().all(|b| b.is_ascii_hexdigit())
                                    && !ext.is_empty()
                                    && ext.len() <= 128
                                    && ext
                                        .bytes()
                                        .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))),
                                "INVALID_IMAGE_REFERENCE"
                            );
                            let text = format!(
                                "图片已移出本次模型上下文，附件保留在 {offloaded_path}；需要查看时可用 read 重新读取。"
                            );
                            bytes += text.len();
                            parts.push(e::Content::Text { text });
                        }
                        _ => bail!("INVALID_USER_IMAGE"),
                    }
                }
            }
        }
        ensure!(
            bytes <= coda_core::model::maxModelBodyBytes,
            "MODEL_OVERRIDES_TOO_LARGE"
        );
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
                            e::Content::Audio { .. }
                            | e::Content::Video { .. }
                            | e::Content::Resource { .. } => {
                                coda_kernel::media::estimatedChars(p).unwrap_or_default()
                            }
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
                    Answer::ModelOverrides(overrides) => {
                        let projected = projectModelRequest(request, overrides, &self.workspace)?;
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
